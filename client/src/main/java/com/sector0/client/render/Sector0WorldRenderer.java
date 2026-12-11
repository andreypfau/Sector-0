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
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.OpticsState.FirstPersonOpticRole;
import com.sector0.client.input.Sector0Keybinds;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.map.ArtilleryWorldOverlayRenderer;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.OrdnanceAssetRegistry;
import com.sector0.client.model.OrdnanceAssetRegistry.OrdnanceAssets;
import com.sector0.client.model.OrdnanceAssetRegistry.OrdnanceMeta;
import com.sector0.client.model.TrackSplineSolver;
import com.sector0.client.model.TrackSplineSolver.TrackLinkPose;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleRigSolver;
import com.sector0.client.model.VehicleRigSolver.RigPose;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ArmorMaterial;
import com.sector0.client.model.VehicleSpec.ArmorPlateDef;
import com.sector0.client.model.VehicleSpec.CabRadioDef;
import com.sector0.client.model.VehicleSpec.CabRadioStyle;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpec.RocketPodGridDef;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.model.VehicleSpec.ShellDef;
import com.sector0.client.model.VehicleSpec.ShellKind;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WeaponRole;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.PlayerWeaponVisualSync;
import com.sector0.client.protocol.Sector0Messages.VehicleHitDecal;
import com.sector0.client.protocol.Sector0Messages.VehicleRadioVisual;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.render.HeadlightProjector.LightQuad;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.ActiveProjectile;
import com.sector0.client.state.ClientWorldState.ActiveWeaponBullet;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.DetachedTurretSim;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.state.VehicleClientEntity;
import com.sector0.client.state.VehicleClientEntity.SnapshotBracket;
import com.sector0.client.state.VehicleClientEntity.TimedHitDecal;
import com.sector0.client.uav.UavAssetRegistry;
import com.sector0.client.uav.UavCameraState;
import com.sector0.client.uav.UavHudOverlay;
import com.sector0.client.uav.UavSignalShaderBridge;
import com.sector0.client.uav.UavWorldRenderer;
import com.sector0.client.vfx.Sector0VfxRenderer;
import com.sector0.client.weapon.FlashlightGlareSolver;
import com.sector0.client.weapon.FlashlightGlareSolver.GlareResult;
import com.sector0.client.weapon.WeaponClientState;
import com.sector0.client.weapon.WeaponOpticReticleRenderer;
import com.sector0.client.weapon.WeaponProceduralPhysics;
import com.sector0.client.weapon.WeaponShaderBridge;
import com.sector0.client.weapon.WeaponSpecLoader.AttachSlotKind;
import com.sector0.client.weapon.WeaponSpecLoader.TacticalMode;
import java.util.ArrayList;
import java.util.EnumMap;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.BooleanSupplier;
import java.util.function.IntFunction;
import java.util.function.IntPredicate;
import net.fabricmc.fabric.api.client.rendering.v1.level.LevelRenderContext;
import net.fabricmc.fabric.api.client.rendering.v1.level.LevelRenderEvents;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.player.AbstractClientPlayer;
import net.minecraft.client.renderer.OrderedSubmitNodeCollector;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.culling.Frustum;
import net.minecraft.client.renderer.oit.OitStage;
import net.minecraft.client.renderer.pipeline.RenderPipelines;
import net.minecraft.client.renderer.rendertype.RenderSetup;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.client.resources.DefaultPlayerSkin;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.LightningBolt;
import net.minecraft.world.entity.player.PlayerModelType;
import net.minecraft.world.entity.player.PlayerSkin;
import net.minecraft.world.level.LightLayer;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.CampfireBlock;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.levelgen.Heightmap;
import net.minecraft.world.phys.AABB;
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
	public static final float MAX_PROJECTILE_RENDER_DIST_M = 1400.0f;
	private static final double MAX_PROJECTILE_RENDER_DIST_SQ =
		(double) MAX_PROJECTILE_RENDER_DIST_M * (double) MAX_PROJECTILE_RENDER_DIST_M;
	private static final float MIN_TRACER_TRAVELED_M = 0.12f;
	private static final int CHARRED_WRECK_TINT = 0xFF625B54;
	private static final int FLIR_WRECK_TINT = 0xFF787878;
	public static final float DRIVER_ARM_UPPER_LEN_M = 0.255f;
	public static final float DRIVER_ARM_FORE_LEN_M = 0.255f;
	public static final float MAX_CAB_ARM_WIDTH_U = 2.65f;
	public static final float MAX_CAB_ARM_DEPTH_U = 2.65f;
	public static final float CAB_UPPER_ARM_TIP_EXT_M = 0.016f;
	public static final float CAB_FOREARM_TIP_EXT_M = 0.025f;
	private static final float SHOULDER_HALF_WIDTH_U = 2.55f;
	private static final float CAB_ARM_WALL_CLEARANCE_M = 0.015f;
	private static final float VISUAL_STEER_WHEEL_MAX_SPEED_DEG_S = 165.0f;
	private static final float VISUAL_STEER_WHEEL_EASE_HZ = 8.5f;
	private static final float STEERING_RIM_RADIUS_U = 3.45f;
	private static final float STEERING_RIM_BASE_Z_U = 1.05f;
	private static final float STEERING_REGRIP_LIFT_Z_U = 2.2f;
	private static final float STEERING_REGRIP_PERIOD_DEG = 122.0f;
	private static final float STEERING_GRIP_FRACTION = 0.68f;
	private static final float STEERING_REST_ANGLE_DEG = 88.0f;
	private static final float STEERING_FIRST_REGRIP_DEG = 42.0f;
	private static final double VEHICLE_CULL_RADIUS_M = 9.5;
	private static final double VEHICLE_CULL_MIN_DIST_SQ = 144.0;
	private static final double ROCKET_POD_LOD_DIST_SQ = 35.0 * 35.0;
	private static final float SKIN_ATLAS_SIZE = 64.0f;
	private static final float ROCKET_PLUME_RAMP_S = 0.10f;
	private static final double ROCKET_PLUME_RAMP_DIST_M = 2.2;
	private static final int TUBE_OCT_SIDES = 8;
	private static final float[] TUBE_OCT_COS = new float[TUBE_OCT_SIDES];
	private static final float[] TUBE_OCT_SIN = new float[TUBE_OCT_SIDES];
	private static final float[] TUBE_OCT_MID_COS = new float[TUBE_OCT_SIDES];
	private static final float[] TUBE_OCT_MID_SIN = new float[TUBE_OCT_SIDES];
	static {
		for (int i = 0; i < TUBE_OCT_SIDES; i++) {
			double a = (Math.PI * 2.0 * i) / TUBE_OCT_SIDES;
			double mid = (Math.PI * 2.0 * (i + 0.5)) / TUBE_OCT_SIDES;
			TUBE_OCT_COS[i] = (float) Math.cos(a);
			TUBE_OCT_SIN[i] = (float) Math.sin(a);
			TUBE_OCT_MID_COS[i] = (float) Math.cos(mid);
			TUBE_OCT_MID_SIN[i] = (float) Math.sin(mid);
		}
	}
	private static final ConcurrentHashMap<String, List<RocketTubeSlot>> ROCKET_TUBE_LAYOUT_CACHE = new ConcurrentHashMap<>();

	public record RocketTubeSlot(int tubeIndex, float cx, float cy, float frontZ, float rearZ, float radiusU) {
	}

	private static final EnumMap<OitStage, RenderPipeline> ADDITIVE_OIT_PIPELINES = new EnumMap<>(OitStage.class);
	private static volatile RenderPipeline additiveClassicPipeline;
	private static volatile RenderType additiveNoDepthQuads;
	private static final EnumMap<OitStage, RenderPipeline> BARREL_HEAT_OIT_PIPELINES = new EnumMap<>(OitStage.class);
	private static volatile RenderPipeline barrelHeatClassicPipeline;
	private static volatile RenderType barrelHeatQuads;
	private static volatile long currentFrameTimeNs;
	private static long lastDoorAnimFrameNs;
	private static long lastWeaponFxFrameNs;
	private static long lastHeatBlockScanMs;
	private static final List<double[]> CACHED_WORLD_HEAT_SOURCES = new ArrayList<>(24);
	private static final ConcurrentHashMap<Integer, Float> VISUAL_STEER_WHEEL_DEG = new ConcurrentHashMap<>();
	private static BooleanSupplier flirActiveSupplier = () -> false;
	private static BooleanSupplier nvgActiveSupplier = () -> false;
	private static IntFunction<FirstPersonOpticRole> firstPersonOpticRoleResolver = vehicleId -> FirstPersonOpticRole.NONE;
	private static Sector0VfxRenderer vfxRenderer;

	public record SteeringHandTarget(float clockAngleDeg, float zLiftU, boolean regripping) {
	}

	public record DriverCabPose(
		Vector3f leftShoulderHullM,
		Vector3f rightShoulderHullM,
		Vector3f leftGripHullM,
		Vector3f rightGripHullM,
		Vector3f leftHipHullM,
		Vector3f rightHipHullM,
		Vector3f leftFootHullM,
		Vector3f rightFootHullM,
		Vector3f torsoCenterHullM,
		Vector3f headCenterHullM
	) {
	}

	public record TracerPalette(int coreTip, int coreTail, int haloTip, int haloTail) {
	}

	public record RupturedPetal(float[][] rootQuad, float[][] tipQuad) {
	}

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

		public Matrix4f toWorldMatrix(String boneName) {
			Matrix4f world = new Matrix4f()
				.translation((float) x, (float) y, (float) z)
				.rotate(chassisRot);
			Matrix4f bone = (boneName == null || boneName.isEmpty()) ? null : hullBones.get(boneName);
			if (bone != null) {
				world.mul(bone);
			}
			return world;
		}

		public Matrix4f toCameraRelativeMatrix(String boneName, double camX, double camY, double camZ) {
			Matrix4f rel = new Matrix4f()
				.translation((float) (x - camX), (float) (y - camY), (float) (z - camZ))
				.rotate(chassisRot);
			Matrix4f bone = (boneName == null || boneName.isEmpty()) ? null : hullBones.get(boneName);
			if (bone != null) {
				rel.mul(bone);
			}
			return rel;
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
		return interpolateBracket(entity, va, bracket, frameTimeNs, Float.NaN);
	}

	private static InterpolatedVehiclePose interpolateBracket(
		VehicleClientEntity entity,
		VehicleAssets va,
		SnapshotBracket bracket,
		long frameTimeNs,
		float visualSteerWheelSpinZRadOverride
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
		float deployProgress = InterpolationMath.lerp(prev.deployProgress(), curr.deployProgress(), alpha);
		float steerAngleRad = InterpolationMath.lerp(prev.steerAngleRad(), curr.steerAngleRad(), alpha);
		// Only animate HIMARS pod-swap crane/lift during active pod-swap reload, not passive trickle reload.
		float prevPodAnim = (prev.extFlags() & Sector0Flags.EXT_FLAG_POD_RELOADING) != 0 ? prev.podReloadProgress() : 0.0f;
		float currPodAnim = (curr.extFlags() & Sector0Flags.EXT_FLAG_POD_RELOADING) != 0 ? curr.podReloadProgress() : 0.0f;
		float podReloadProgress = InterpolationMath.lerp(prevPodAnim, currPodAnim, alpha);
		float barrelRecoilU = entity.barrelRecoilOffsetU(frameTimeNs);
		float rcwsRecoilU = entity.rcwsRecoilOffsetU(frameTimeNs);

		RigPose rigPose = new RigPose(
			turretYaw, turretPitch, rcwsYaw, rcwsPitch,
			leftOffsets, rightOffsets, leftTrackDist, rightTrackDist,
			entity.isTurretDetached(), barrelRecoilU, rcwsRecoilU
		);
		float wheelSpinZRad = Float.isFinite(visualSteerWheelSpinZRadOverride)
			? visualSteerWheelSpinZRadOverride
			: VehicleRigSolver.computeSteeringWheelSpinZRad(va.spec(), steerAngleRad);
		Map<String, Matrix4f> hullBones = VehicleRigSolver.solveHullLocalBones(
			va.geo(), va.spec(), rigPose, deployProgress, steerAngleRad, podReloadProgress,
			entity.leftDoorProgress(), entity.rightDoorProgress(), wheelSpinZRad
		);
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
		worldState.addClearListener(Sector0WorldRenderer::clearVisualSteeringState);
		LevelRenderEvents.COLLECT_SUBMITS.register(ctx -> renderWorld(ctx, worldState, assets));
	}

	public static void clearVisualSteeringState() {
		VISUAL_STEER_WHEEL_DEG.clear();
	}

	/**
	 * Rate-limited exponential smoother for visual steering wheel spin (<= 165 deg/s)
	 * so rapid A/D taps and auto-centering produce calm, natural driver hand turns.
	 */
	public static float stepVisualSteeringWheelDeg(float currentDeg, float targetDeg, float dtS) {
		float cur = Float.isFinite(currentDeg) ? currentDeg : 0.0f;
		float tgt = Float.isFinite(targetDeg) ? targetDeg : 0.0f;
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return cur;
		}
		float diff = tgt - cur;
		if (Math.abs(diff) <= 0.05f) {
			return tgt;
		}
		float maxStep = VISUAL_STEER_WHEEL_MAX_SPEED_DEG_S * dtS;
		float expStep = diff * (1.0f - (float) Math.exp(-VISUAL_STEER_WHEEL_EASE_HZ * dtS));
		return cur + Math.clamp(expStep, -maxStep, maxStep);
	}

	private static float resolveVisualSteeringWheelSpinZRad(
		int vehicleId,
		VehicleSpec spec,
		float rawSteerAngleRad,
		float dtS
	) {
		float targetDeg = (float) Math.toDegrees(VehicleRigSolver.computeSteeringWheelSpinZRad(spec, rawSteerAngleRad));
		Float prevDeg = VISUAL_STEER_WHEEL_DEG.get(vehicleId);
		float nextDeg = prevDeg == null ? targetDeg : stepVisualSteeringWheelDeg(prevDeg, targetDeg, dtS);
		VISUAL_STEER_WHEEL_DEG.put(vehicleId, nextDeg);
		return (float) Math.toRadians(nextDeg);
	}

	private static void renderWorld(
		LevelRenderContext ctx,
		ClientWorldState worldState,
		VehicleAssetRegistry assets
	) {
		var vehicles = worldState.vehicles();
		List<ActiveProjectile> projectiles = worldState.projectiles();
		var camState = ctx.levelState().cameraRenderState;
		Vec3 cam = camState.pos;
		float partialTick = Math.clamp(ctx.levelState().worldPartialTicks, 0.0f, 1.0f);
		long frameNs = frameTimeNs();
		boolean flirActive = flirActiveSupplier.getAsBoolean();
		boolean nvgActive = nvgActiveSupplier.getAsBoolean();
		ClientLevel level = Minecraft.getInstance().level;

		float rainLvl = level != null ? level.getRainLevel(partialTick) : 0.0f;
		var skyState = ctx.levelState().skyRenderState;
		float rawSkyR = (skyState != null && skyState.skyColor != null && Float.isFinite(skyState.skyColor.x()))
			? Math.clamp(skyState.skyColor.x(), 0.0f, 1.0f) : 0.54f;
		float rawSkyG = (skyState != null && skyState.skyColor != null && Float.isFinite(skyState.skyColor.y()))
			? Math.clamp(skyState.skyColor.y(), 0.0f, 1.0f) : 0.68f;
		float rawSkyB = (skyState != null && skyState.skyColor != null && Float.isFinite(skyState.skyColor.z()))
			? Math.clamp(skyState.skyColor.z(), 0.0f, 1.0f) : 0.90f;
		// Step atmosphere FIRST so smoothly-adapted skyExposure01 & sky colors feed Sector0ShaderBridge
		// (prevents instant warm->cold indoor snaps from single-block unsmoothed LightLayer.SKY queries!).
		updateAtmosphereFrameState(
			worldState, assets, skyState, cam, partialTick, frameNs,
			flirActive, nvgActive, rawSkyR, rawSkyG, rawSkyB, rainLvl, level
		);
		Sector0AtmosphereState atmNow = Sector0AtmosphereState.shared();
		float worldNight = level != null ? Math.clamp(level.getSkyDarken() / 11.0f, 0.0f, 1.0f) : 0.0f;
		float smoothIndoorShift = (1.0f - atmNow.skyExposure01()) * 0.20f;
		float camNight = Math.clamp(Math.max(worldNight, smoothIndoorShift), 0.0f, 1.0f);
		boolean firstPersonOnFoot = camState.isFirstPerson
			&& worldState.localSeat().isEmpty()
			&& !UavCameraState.shared().isActive();
		Sector0ShaderBridge.beginFrame(
			camState.projectionMatrix,
			camState.viewRotationMatrix,
			camNight,
			rainLvl,
			atmNow.skyR(), atmNow.skyG(), atmNow.skyB(),
			firstPersonOnFoot,
			cam.x, cam.y, cam.z
		);
		UavSignalShaderBridge.beginFrame();
		submitVfxDynamicLights(worldState, assets, cam, partialTick, flirActive, nvgActive, camNight, level);
		updateWeaponShaderFrameState(worldState, camState.viewRotationMatrix, cam, frameNs, nvgActive, camNight, level);
		Matrix4f viewRotMat = camState.viewRotationMatrix;
		float camFwdX = viewRotMat != null ? -viewRotMat.m02() : 0.0f;
		float camFwdY = viewRotMat != null ? -viewRotMat.m12() : 0.0f;
		float camFwdZ = viewRotMat != null ? -viewRotMat.m22() : -1.0f;
		Sector0ShadowRenderer.beginFrame(
			level, cam.x, cam.y, cam.z,
			camFwdX, camFwdY, camFwdZ,
			Sector0AtmosphereState.shared(),
			Sector0AtmosphereBridge.lastOpticsProfile(),
			Sector0ShaderConfig.tier()
		);

		PoseStack poseStack = ctx.poseStack();
		SubmitNodeCollector collector = ctx.submitNodeCollector();
		OrderedSubmitNodeCollector translucentOrder = collector.order(1);
		if (Sector0ShadowRenderer.isCollecting()) {
			ArticulatedPlayerRenderer.emitPlayerShadows(
				poseStack, level, worldState, cam, partialTick, Sector0ShadowRenderer.collectRangeM() + 8.0f
			);
		}

		if (vfxRenderer != null) {
			vfxRenderer.render(
				poseStack, collector, translucentOrder, worldState, cam, partialTick, flirActive, nvgActive, camNight, level
			);
		}
		Sector0WaterRenderer.render(
			poseStack,
			translucentOrder,
			level,
			cam,
			camNight,
			Sector0AtmosphereState.shared(),
			Sector0AtmosphereBridge.lastOpticsProfile()
		);
		boolean strategicViewActive = ArtilleryStrategicCamera.shared().isActive();
		if (strategicViewActive) {
			var win = Minecraft.getInstance().getWindow();
			ArtilleryWorldOverlayRenderer.render(
				poseStack, collector, camState, level, worldState, assets,
				Sector0ClientMod.satelliteTileCache(), win.getGuiScaledWidth(), win.getGuiScaledHeight()
			);
		} else {
			if (UavCameraState.shared().isActive()) {
				var win = Minecraft.getInstance().getWindow();
				UavHudOverlay.latchCameraMatrices(camState, win.getGuiScaledWidth(), win.getGuiScaledHeight());
			}
			ArtilleryWorldOverlayRenderer.renderSpottedGroundTargets(
				poseStack, collector, camState.pos, level, worldState, Sector0ClientMod.satelliteTileCache()
			);
		}
		if (!strategicViewActive) {
			SubmitNodeCollector ewsCollector = Sector0ShadowCaptureCollector.tee(
				collector, Sector0ShadowRenderer.collector(), 0
			);
			EquipmentWorldRenderer.renderWorldEws(
				poseStack, ewsCollector, translucentOrder, worldState, assets, cam, frameNs, flirActive, level, partialTick
			);
		}
		submitPreVehicleGuardWorldEntities(
			poseStack, collector, translucentOrder, worldState,
			Sector0ClientMod.uavAssetRegistry(), OrdnanceAssetRegistry.shared(),
			cam, partialTick, frameNs, flirActive, level, strategicViewActive
		);
		if (vehicles.isEmpty() && projectiles.isEmpty()) {
			return;
		}
		float doorDtS = (lastDoorAnimFrameNs == 0L || Minecraft.getInstance().isPaused())
			? 0.0f
			: Math.clamp((float) ((frameNs - lastDoorAnimFrameNs) * 1e-9), 0.0f, 0.1f);
		lastDoorAnimFrameNs = frameNs;
		long wallNowMs = System.currentTimeMillis();
		for (VehicleClientEntity entity : vehicles) {
			entity.stepDoorAnimations(doorDtS, wallNowMs);
		}
		if (VISUAL_STEER_WHEEL_DEG.size() > vehicles.size() + 16) {
			VISUAL_STEER_WHEEL_DEG.keySet().removeIf(id -> worldState.vehicle(id).isEmpty());
		}
		SolidBlockQuery solidQuery = level != null ? new LevelSolidBlockQuery(level) : (x, y, z) -> false;
		Frustum cullFrustum = camState.cullFrustum;
		int localVehicleId = worldState.localSeat().map(SeatBinding::vehicleId).orElse(Integer.MIN_VALUE);

		for (VehicleClientEntity entity : vehicles) {
			if (strategicViewActive
				&& !ArtilleryStrategicCamera.isVehicleVisibleInStrategicView(entity.vehicleId(), worldState)) {
				continue;
			}
			SnapshotBracket bracket = entity.sampleAtFrameNs(frameNs);
			VehicleState prev = bracket.prev();
			VehicleState curr = bracket.next();
			float alpha = bracket.alpha();
			double roughX = InterpolationMath.lerp(prev.pos()[0], curr.pos()[0], alpha);
			double roughY = InterpolationMath.lerp(prev.pos()[1], curr.pos()[1], alpha);
			double roughZ = InterpolationMath.lerp(prev.pos()[2], curr.pos()[2], alpha);
			double cdx = roughX - cam.x;
			double cdy = (roughY + 1.5) - cam.y;
			double cdz = roughZ - cam.z;
			double distSq = cdx * cdx + cdy * cdy + cdz * cdz;
			if (entity.vehicleId() != localVehicleId
				&& distSq >= VEHICLE_CULL_MIN_DIST_SQ
				&& cullFrustum != null
				&& !cullFrustum.isVisible(new AABB(
					roughX - VEHICLE_CULL_RADIUS_M, roughY + 1.5 - VEHICLE_CULL_RADIUS_M, roughZ - VEHICLE_CULL_RADIUS_M,
					roughX + VEHICLE_CULL_RADIUS_M, roughY + 1.5 + VEHICLE_CULL_RADIUS_M, roughZ + VEHICLE_CULL_RADIUS_M
				))) {
				float shadowMaxR = Sector0ShadowRenderer.collectRangeM() + 14.0f;
				boolean needsOffFrustumShadow = Sector0ShadowRenderer.isCollecting()
					&& distSq <= (double) shadowMaxR * (double) shadowMaxR;
				boolean needsOffFrustumHeadlights = (curr.flags() & Sector0Flags.FLAG_HEADLIGHTS) != 0
					&& distSq <= 56.0 * 56.0
					&& Sector0ShaderBridge.hasActiveDynamicHeadlights()
					&& !flirActive && !nvgActive;
				if (needsOffFrustumShadow || needsOffFrustumHeadlights) {
					VehicleAssets vaOff = assets.get(entity.specId());
					float rawSteerOff = InterpolationMath.lerp(prev.steerAngleRad(), curr.steerAngleRad(), alpha);
					float steerSpinOff = resolveVisualSteeringWheelSpinZRad(entity.vehicleId(), vaOff.spec(), rawSteerOff, doorDtS);
					InterpolatedVehiclePose interpOff = interpolateBracket(entity, vaOff, bracket, frameNs, steerSpinOff);
					if (needsOffFrustumShadow) {
						List<TrackLinkPose> leftOff = vaOff.spec().tracksLeft() == null ? List.of()
							: (entity.isTrackDestroyed(false)
								? TrackSplineSolver.solveBroken(vaOff.spec().tracksLeft(), interpOff.leftOffsets())
								: TrackSplineSolver.solve(vaOff.spec().tracksLeft(), interpOff.leftOffsets(), interpOff.leftTrackDist()));
						List<TrackLinkPose> rightOff = vaOff.spec().tracksRight() == null ? List.of()
							: (entity.isTrackDestroyed(true)
								? TrackSplineSolver.solveBroken(vaOff.spec().tracksRight(), interpOff.rightOffsets())
								: TrackSplineSolver.solve(vaOff.spec().tracksRight(), interpOff.rightOffsets(), interpOff.rightTrackDist()));
						emitVehicleShadowGeometry(
							vaOff, interpOff.hullBones(), leftOff, rightOff,
							interpOff.x() - cam.x, interpOff.y() - cam.y, interpOff.z() - cam.z,
							interpOff.chassisRot(), curr.destroyedDecoMask(), entity.vehicleId()
						);
					}
					if (needsOffFrustumHeadlights && !vaOff.spec().headlights().isEmpty()) {
						float nightFactor = computeHeadlightNightFactor(level, interpOff.x(), interpOff.y(), interpOff.z(), partialTick);
						HeadlightProjector.submitDynamicLights(
							vaOff.spec().headlights(), interpOff.hullBones(),
							interpOff.x(), interpOff.y(), interpOff.z(), interpOff.chassisRot(),
							cam.x, cam.y, cam.z, nightFactor, entity.vehicleId()
						);
					}
				}
				entity.detachedTurretSim().ifPresent(turret -> {
					double tx = InterpolationMath.lerp(turret.prevX(), turret.x(), partialTick);
					double ty = InterpolationMath.lerp(turret.prevY(), turret.y(), partialTick);
					double tz = InterpolationMath.lerp(turret.prevZ(), turret.z(), partialTick);
					VehicleAssets vaTurret = assets.get(entity.specId());
					if (Sector0ShadowRenderer.isCollecting()) {
						double tdx = tx - cam.x, tdy = ty - cam.y, tdz = tz - cam.z;
						if (tdx * tdx + tdy * tdy + tdz * tdz <= (double) shadowMaxR * (double) shadowMaxR) {
							emitDetachedTurretShadowGeometry(vaTurret, turret, partialTick, cam, curr.destroyedDecoMask());
						}
					}
					if (cullFrustum.isVisible(new AABB(tx - 4.5, ty - 4.5, tz - 4.5, tx + 4.5, ty + 4.5, tz + 4.5))) {
						submitDetachedTurret(
							poseStack, collector, translucentOrder, vaTurret, turret,
							prev.barrelHeat(), curr.barrelHeat(), alpha,
							partialTick, cam, flirActive, level, curr.destroyedDecoMask()
						);
					}
				});
				continue;
			}
			VehicleAssets va = assets.get(entity.specId());
			float rawSteerRad = InterpolationMath.lerp(prev.steerAngleRad(), curr.steerAngleRad(), alpha);
			float visualSteerWheelSpinZRad = resolveVisualSteeringWheelSpinZRad(
				entity.vehicleId(), va.spec(), rawSteerRad, doorDtS
			);
			InterpolatedVehiclePose interp = interpolateBracket(entity, va, bracket, frameNs, visualSteerWheelSpinZRad);
			double vx = interp.x();
			double vy = interp.y();
			double vz = interp.z();
			Quaternionf chassisRot = interp.chassisRot();
			Map<String, Matrix4f> hullBones = interp.hullBones();

			List<TrackLinkPose> leftLinks = va.spec().tracksLeft() == null
				? List.of()
				: (entity.isTrackDestroyed(false)
					? TrackSplineSolver.solveBroken(va.spec().tracksLeft(), interp.leftOffsets())
					: TrackSplineSolver.solve(va.spec().tracksLeft(), interp.leftOffsets(), interp.leftTrackDist()));
			List<TrackLinkPose> rightLinks = va.spec().tracksRight() == null
				? List.of()
				: (entity.isTrackDestroyed(true)
					? TrackSplineSolver.solveBroken(va.spec().tracksRight(), interp.rightOffsets())
					: TrackSplineSolver.solve(va.spec().tracksRight(), interp.rightOffsets(), interp.rightTrackDist()));
			int vehicleLight = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleWorldLight(level, vx, vy + 1.0, vz);
			int vehicleTint = entity.isKnockedOut()
				? (flirActive ? FLIR_WRECK_TINT : CHARRED_WRECK_TINT)
				: 0xFFFFFFFF;
			float dirtLevel = (!flirActive && !entity.isKnockedOut()) ? entity.dirtLevel() : 0.0f;
			int dirtTintRgb = entity.dirtTintRgb();
			int dirtSeed = entity.vehicleId() * 0x45D9F3B;
			FirstPersonOpticRole activeOpticRole = strategicViewActive
				? FirstPersonOpticRole.NONE
				: firstPersonOpticRoleResolver.apply(entity.vehicleId());
			if (activeOpticRole == null) {
				activeOpticRole = FirstPersonOpticRole.NONE;
			}
			final FirstPersonOpticRole cullRole = activeOpticRole;
			float unitsPerMeter = va.spec().unitsPerMeter();
			List<ArmorPlateDef> depletedEra = collectDepletedEraPlates(va.spec(), curr.eraDepletedMask());
			boolean barrelRuptured = (curr.flags() & Sector0Flags.FLAG_BARREL_RUPTURED) != 0;
			WeaponDef mainCannon = findMainCannon(va.spec());
			final String rupturedBone;
			final float rupturedSplitGeoZ;
			if (barrelRuptured && mainCannon != null
				&& !shouldCullBoneForFirstPersonOptic(va.geo(), mainCannon.parentBone(), cullRole)) {
				rupturedBone = mainCannon.parentBone();
				float pivotZ = va.geo().findBone(rupturedBone).map(b -> b.pivot()[2]).orElse(-28.0f);
				float muzzleZ = mainCannon.muzzlePos()[2];
				rupturedSplitGeoZ = muzzleZ + (pivotZ - muzzleZ) * 0.22f;
			} else {
				rupturedBone = null;
				rupturedSplitGeoZ = Float.NEGATIVE_INFINITY;
			}

			poseStack.pushPose();
			poseStack.translate(vx - cam.x, vy - cam.y, vz - cam.z);
			poseStack.rotate(chassisRot);

			Map<String, Matrix4f> renderHullBones = applyLiveRcwsFirePose(
				va,
				applyLiveCabRadioPose(
					va, hullBones, Sector0ClientMod.radioClientState().vehicleRadio(entity.vehicleId()).orElse(null)
				),
				entity,
				frameNs
			);
			final long destroyedDecoMask = curr.destroyedDecoMask();
			if (Sector0ShadowRenderer.isCollecting()) {
				float shadowMaxR = Sector0ShadowRenderer.collectRangeM() + 14.0f;
				if (distSq <= (double) shadowMaxR * (double) shadowMaxR) {
					emitVehicleShadowGeometry(
						va, renderHullBones, leftLinks, rightLinks,
						vx - cam.x, vy - cam.y, vz - cam.z,
						chassisRot, destroyedDecoMask, entity.vehicleId()
					);
				}
			}
			collector.submitCustomGeometry(
				poseStack,
				RenderTypes.entityCutoutCull(va.textureId()),
				(pose, vc) -> {
					emitBones(
						pose, vc, va.geo(), renderHullBones, unitsPerMeter, vehicleLight, vehicleTint,
						dirtLevel, dirtTintRgb, dirtSeed, va.spec().turret().yawBone(), cullRole,
						depletedEra, rupturedBone, rupturedSplitGeoZ, destroyedDecoMask
					);
					emitTrackLinks(pose, vc, va.leftLinkQuads(), leftLinks, unitsPerMeter, vehicleLight, vehicleTint, dirtLevel, dirtTintRgb, dirtSeed ^ 0x1A2B3C4D);
					emitTrackLinks(pose, vc, va.rightLinkQuads(), rightLinks, unitsPerMeter, vehicleLight, vehicleTint, dirtLevel, dirtTintRgb, dirtSeed ^ 0x5E6F7A8B);
				}
			);
			submitCabRadioLed(
				poseStack, collector, va, renderHullBones,
				Sector0ClientMod.radioClientState().vehicleRadio(entity.vehicleId()).orElse(null),
				vehicleLight, flirActive, cullRole, wallNowMs
			);
			if (cullRole == FirstPersonOpticRole.NONE
				&& va.spec().cabRadio() != null
				&& Sector0ClientMod.opticsState().isLocalFirstPersonCab(entity.vehicleId())
				&& Sector0Keybinds.isAimingCabRadio(entity.vehicleId())) {
				EquipmentWorldRenderer.submitCabRadioHighlight(
					poseStack, translucentOrder, renderHullBones, va.spec().cabRadio(), wallNowMs
				);
			}

			submitSeatedCabOccupants(
				poseStack, collector, worldState, entity, va, interp, hullBones,
				visualSteerWheelSpinZRad, vehicleLight, flirActive, cullRole, partialTick, level
			);

			submitRocketPodTubes(
				poseStack, collector, entity, va, curr, hullBones, unitsPerMeter,
				vehicleLight, flirActive, cullRole, distSq
			);

			if (rupturedBone != null) {
				Matrix4f barrelHullMat = hullBones.get(rupturedBone);
				if (barrelHullMat != null) {
					Sector0ClientMod.decalAtlas().ensureUploaded();
					List<RupturedPetal> petals = computeRupturedBarrelPetals(
						mainCannon.muzzlePos()[0], mainCannon.muzzlePos()[1], rupturedSplitGeoZ, mainCannon.muzzlePos()[2]
					);
					int outerPetalCol = flirActive ? 0xFFE6E6E6 : 0xFF282523;
					int innerPetalCol = flirActive ? 0xFFFFFFFF : 0xFF4A3C34;
					collector.submitCustomGeometry(
						poseStack,
						RenderTypes.entityCutoutCull(Sector0ClientMod.decalAtlas().solidWhiteTextureId()),
						(pose, vc) -> emitRupturedBarrelPetals(
							pose, vc, barrelHullMat, petals, vehicleLight, outerPetalCol, innerPetalCol
						)
					);
				}
			}

			List<TimedHitDecal> vehicleDecals = entity.hitDecals();
			if (!vehicleDecals.isEmpty()) {
				submitVehicleHitDecals(
					poseStack, collector, translucentOrder, va.geo(), va.spec(), hullBones, vehicleDecals,
					frameNs, vehicleLight, flirActive, cullRole
				);
			}

			submitHeatOverlays(
				poseStack, translucentOrder, va, renderHullBones, prev.barrelHeat(), curr.barrelHeat(), alpha, cullRole,
				rupturedBone, rupturedSplitGeoZ
			);

			if (nvgActive && (curr.flags() & Sector0Flags.FLAG_IR_SPOTLIGHT) != 0) {
				submitIrSpotlightNvgGlare(poseStack, translucentOrder, va.spec(), hullBones, cullRole);
			}
			poseStack.popPose();

			entity.detachedTurretSim().ifPresent(turret -> submitDetachedTurret(
				poseStack, collector, translucentOrder, va, turret, prev.barrelHeat(), curr.barrelHeat(), alpha,
				partialTick, cam, flirActive, level, destroyedDecoMask
			));

			if ((curr.flags() & Sector0Flags.FLAG_HEADLIGHTS) != 0 && !va.spec().headlights().isEmpty()) {
				float nightFactor = computeHeadlightNightFactor(level, vx, vy, vz, partialTick);
				boolean dynamicHeadlights = Sector0ShaderBridge.hasActiveDynamicHeadlights() && !flirActive && !nvgActive;
				if (dynamicHeadlights) {
					HeadlightProjector.submitDynamicLights(
						va.spec().headlights(), hullBones, vx, vy, vz, chassisRot,
						cam.x, cam.y, cam.z, nightFactor, entity.vehicleId()
					);
				}
				List<LightQuad> lightQuads = HeadlightProjector.project(
					va.spec().headlights(), hullBones, vx, vy, vz, chassisRot,
					cam.x, cam.y, cam.z, solidQuery, nightFactor, dynamicHeadlights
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
			// Glowing hot barrels and burning wrecks cast localized warm dynamic light.
			if (!flirActive && !nvgActive && Sector0ShaderBridge.hasActiveDynamicHeadlights()) {
				if ((curr.flags() & Sector0Flags.FLAG_FIRE_ACTIVE) != 0) {
					Sector0ShaderBridge.addPointLight(
						vx, vy + 2.2, vz, cam.x, cam.y, cam.z,
						16.0f, 1.0f, 0.45f, 0.12f, 1.35f
					);
				}
				if (mainCannon != null && curr.barrelHeat().length > 0 && curr.barrelHeat()[0] > 0.55f) {
					double[] muzzlePt = interp.toWorldPoint(mainCannon.parentBone(), mainCannon.muzzlePos(), 2.0f);
					float heatGlow = (curr.barrelHeat()[0] - 0.55f) / 0.45f;
					Sector0ShaderBridge.addPointLight(
						muzzlePt[0], muzzlePt[1], muzzlePt[2], cam.x, cam.y, cam.z,
						5.0f, 1.0f, 0.38f, 0.08f, 0.45f * heatGlow
					);
				}
			}
		}

		if (!projectiles.isEmpty()) {
			submitProjectiles(
				poseStack, collector, translucentOrder, projectiles, worldState, assets, partialTick, cam, flirActive, level
			);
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
		ClientLevel level,
		long destroyedDecoMask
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

		if (Sector0ShadowRenderer.isCollecting()) {
			float shadowMaxR = Sector0ShadowRenderer.collectRangeM() + 14.0f;
			double tdx = tx - cam.x, tdy = ty - cam.y, tdz = tz - cam.z;
			if (tdx * tdx + tdy * tdy + tdz * tdz <= (double) shadowMaxR * (double) shadowMaxR) {
				Sector0ShadowRenderer.collector().emitGeoModel(
					va.geo(), turretBones, poseStack.last().pose(), name -> "radio_led".equals(name), destroyedDecoMask, 0
				);
			}
		}

		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(va.textureId()),
			(pose, vc) -> emitBones(
				pose, vc, va.geo(), turretBones, unitsPerMeter, light, tint,
				0.0f, 0, 0, null, FirstPersonOpticRole.NONE, List.of(), null, Float.NEGATIVE_INFINITY, destroyedDecoMask
			)
		);
		submitHeatOverlays(
			poseStack, translucentOrder, va, turretBones, prevHeat, currHeat, stateAlpha,
			FirstPersonOpticRole.NONE, null, Float.NEGATIVE_INFINITY
		);
		poseStack.popPose();
	}

	/**
	 * Evaluates a calm hand-over-hand steering-wheel rim target (122 deg cycle, 68% locked grip / 32% lifted
	 * regrip, left and right hands staggered 180 deg out of phase). Both hands rest symmetrically at 9-and-3 (+/-88 deg)
	 * up to +/-42 deg spin and maintain ~54 deg separation while both gripping across +/-185 deg full lock.
	 */
	public static SteeringHandTarget evaluateHandOverHandTarget(float steeringSpinDeg, boolean leftHand) {
		float spin = Float.isFinite(steeringSpinDeg) ? steeringSpinDeg : 0.0f;
		if (spin < 0.0f) {
			SteeringHandTarget mirrored = evaluateHandOverHandTarget(-spin, !leftHand);
			return new SteeringHandTarget(-mirrored.clockAngleDeg(), mirrored.zLiftU(), mirrored.regripping());
		}
		float gripArcDeg = STEERING_REGRIP_PERIOD_DEG * STEERING_GRIP_FRACTION;
		float regripFrac = 1.0f - STEERING_GRIP_FRACTION;
		float baseAngle = leftHand ? -STEERING_REST_ANGLE_DEG : STEERING_REST_ANGLE_DEG;
		// Right hand reaches outer grip stop first on a right turn; left hand regrips half a cycle later.
		float startSpin = leftHand
			? (STEERING_FIRST_REGRIP_DEG + STEERING_REGRIP_PERIOD_DEG * 0.5f)
			: STEERING_FIRST_REGRIP_DEG;
		if (spin <= startSpin) {
			return new SteeringHandTarget(baseAngle + spin, 0.0f, false);
		}
		float releaseAngle = baseAngle + startSpin;
		float catchAngle = releaseAngle - gripArcDeg;
		float phase = ((spin - startSpin) / STEERING_REGRIP_PERIOD_DEG) % 1.0f;
		if (phase < regripFrac) {
			float t = phase / regripFrac;
			float smooth = t * t * (3.0f - 2.0f * t);
			float clockDeg = releaseAngle + (catchAngle - releaseAngle) * smooth;
			float zLift = STEERING_REGRIP_LIFT_Z_U * (float) Math.sin(Math.PI * t);
			return new SteeringHandTarget(clockDeg, zLift, true);
		}
		float gripT = (phase - regripFrac) / STEERING_GRIP_FRACTION;
		float clockDeg = catchAngle + gripArcDeg * gripT;
		return new SteeringHandTarget(clockDeg, 0.0f, false);
	}

	/**
	 * Analytical 2-bone IK elbow solver (law of cosines) bending naturally toward {@code elbowPoleHintHullM}.
	 */
	public static Vector3f solveTwoBoneElbow(
		Vector3f shoulderHullM,
		Vector3f targetHullM,
		Vector3f elbowPoleHintHullM,
		float upperLenM,
		float foreLenM
	) {
		Vector3f toTarget = new Vector3f(targetHullM).sub(shoulderHullM);
		float dist = toTarget.length();
		if (!Float.isFinite(dist) || dist < 1e-4f) {
			return new Vector3f(shoulderHullM).add(0.0f, -upperLenM, 0.0f);
		}
		Vector3f axis = new Vector3f(toTarget).div(dist);
		float minReach = Math.abs(upperLenM - foreLenM) + 0.03f;
		float maxReach = (upperLenM + foreLenM) * 0.992f;
		float d = Math.clamp(dist, minReach, maxReach);
		float along = (upperLenM * upperLenM + d * d - foreLenM * foreLenM) / (2.0f * d);
		float perp = (float) Math.sqrt(Math.max(0.0f, upperLenM * upperLenM - along * along));

		Vector3f pole = new Vector3f(elbowPoleHintHullM);
		pole.fma(-pole.dot(axis), axis);
		if (!pole.isFinite() || pole.lengthSquared() < 1e-6f) {
			pole.set(0.0f, -1.0f, 0.0f);
			pole.fma(-pole.dot(axis), axis);
			if (pole.lengthSquared() < 1e-6f) {
				pole.set(1.0f, 0.0f, 0.0f);
				pole.fma(-pole.dot(axis), axis);
			}
		}
		pole.normalize();
		return new Vector3f(shoulderHullM).fma(along, axis).fma(perp, pole);
	}

	/**
	 * Computes hull-local meter anchor points for any seated cab occupant (driver gripping the rotating
	 * steering wheel with hand-over-hand regrip, or cab passenger with relaxed lap/grab-bar arm pose).
	 */
	public static DriverCabPose computeDriverCabPose(
		GeoModel geo,
		VehicleSpec spec,
		Map<String, Matrix4f> hullBones,
		SeatDef cabSeat
	) {
		float inferredSpinRad = inferWrappedSteeringWheelSpinZRad(geo, hullBones);
		return computeDriverCabPose(geo, spec, hullBones, cabSeat, inferredSpinRad);
	}

	public static Vector3f defaultCabElbowPole(boolean leftArm) {
		return new Vector3f(leftArm ? -0.08f : 0.08f, -0.94f, 0.33f);
	}

	/**
	 * Computes hull-local lateral centerline bounds {@code [minSafeHullX, maxSafeHullX]} strictly inside the
	 * closed cab door walls (from {@code cab} / {@code door_left} / {@code door_right} geometry minus worst-case
	 * arm cuboid cross-section half-diagonal and tip clearance) so no arm cuboid corner can clip outside.
	 */
	public static float[] computeCabSafeArmCenterlineBoundsHullX(
		GeoModel geo,
		VehicleSpec spec,
		float armWidthM,
		float armDepthM,
		float tipExtensionM
	) {
		if (geo == null || spec == null) {
			return null;
		}
		float invU = 1.0f / Math.max(spec.unitsPerMeter(), 1.0f);
		float minGeoX = Float.POSITIVE_INFINITY;
		float maxGeoX = Float.NEGATIVE_INFINITY;
		GeoBone cabBone = geo.findBone("cab").orElse(null);
		if (cabBone != null) {
			for (BakedQuad q : cabBone.quads()) {
				for (BakedVertex v : q.vertices()) {
					if (Float.isFinite(v.x())) {
						minGeoX = Math.min(minGeoX, v.x());
						maxGeoX = Math.max(maxGeoX, v.x());
					}
				}
			}
		}
		if (!Float.isFinite(minGeoX) || !Float.isFinite(maxGeoX) || maxGeoX <= minGeoX) {
			GeoBone doorL = geo.findBone("door_left").orElse(null);
			GeoBone doorR = geo.findBone("door_right").orElse(null);
			if (doorL != null && doorR != null) {
				float leftInner = Float.POSITIVE_INFINITY;
				for (BakedQuad q : doorL.quads()) {
					for (BakedVertex v : q.vertices()) {
						if (Float.isFinite(v.x())) leftInner = Math.min(leftInner, v.x());
					}
				}
				float rightInner = Float.NEGATIVE_INFINITY;
				for (BakedQuad q : doorR.quads()) {
					for (BakedVertex v : q.vertices()) {
						if (Float.isFinite(v.x())) rightInner = Math.max(rightInner, v.x());
					}
				}
				if (Float.isFinite(leftInner) && Float.isFinite(rightInner) && leftInner > rightInner) {
					maxGeoX = leftInner + 1.6f;
					minGeoX = rightInner - 1.6f;
				}
			}
		}
		if (!Float.isFinite(minGeoX) || !Float.isFinite(maxGeoX) || maxGeoX <= minGeoX) {
			return null;
		}
		// Bedrock +X maps to hull -X after X-mirror; reserve full diagonal + tip extension + safety clearance.
		float leftOuterHullX = -maxGeoX * invU;
		float rightOuterHullX = -minGeoX * invU;
		float halfDiagM = (float) Math.hypot(armWidthM * 0.5f, armDepthM * 0.5f);
		float marginM = halfDiagM + Math.max(0.0f, tipExtensionM) + CAB_ARM_WALL_CLEARANCE_M;
		float safeMin = leftOuterHullX + marginM;
		float safeMax = rightOuterHullX - marginM;
		if (safeMin > safeMax) {
			float mid = 0.5f * (leftOuterHullX + rightOuterHullX);
			return new float[] {mid, mid};
		}
		return new float[] {safeMin, safeMax};
	}

	public static Vector3f clampPointInsideCabX(Vector3f hullPt, float[] safeHullXBounds) {
		if (hullPt == null || safeHullXBounds == null || safeHullXBounds.length != 2) {
			return hullPt;
		}
		if (safeHullXBounds[0] <= safeHullXBounds[1]) {
			hullPt.x = Math.clamp(hullPt.x, safeHullXBounds[0], safeHullXBounds[1]);
		}
		return hullPt;
	}

	public static Vector3f solveClampedTwoBoneElbow(
		Vector3f shoulderHullM,
		Vector3f targetHullM,
		Vector3f elbowPoleHintHullM,
		float upperLenM,
		float foreLenM,
		float[] safeHullXBounds
	) {
		return clampPointInsideCabX(
			solveTwoBoneElbow(shoulderHullM, targetHullM, elbowPoleHintHullM, upperLenM, foreLenM),
			safeHullXBounds
		);
	}

	/**
	 * Computes hull-local meter anchor points for a seated cab occupant using the exact unwrapped
	 * steering-wheel local Z spin angle (supports full +/-185 deg calm hand-over-hand regrip cycles)
	 * with lateral clamping inside the closed cab walls.
	 */
	public static DriverCabPose computeDriverCabPose(
		GeoModel geo,
		VehicleSpec spec,
		Map<String, Matrix4f> hullBones,
		SeatDef cabSeat,
		float steeringWheelSpinZRad
	) {
		if (geo == null || spec == null || hullBones == null || cabSeat == null) {
			return null;
		}
		Matrix4f cabMat = hullBones.get(cabSeat.parentBone());
		if (cabMat == null) {
			return null;
		}
		float invU = 1.0f / Math.max(spec.unitsPerMeter(), 1.0f);
		float[] safeArmHullX = computeCabSafeArmCenterlineBoundsHullX(
			geo, spec, MAX_CAB_ARM_WIDTH_U * invU, MAX_CAB_ARM_DEPTH_U * invU, CAB_FOREARM_TIP_EXT_M
		);
		float[] sp = cabSeat.seatPos();
		float[] ep = cabSeat.eyePos();
		GeoBone wheelBone = geo.findBone("steering_wheel").orElse(null);
		boolean isSteeringDriver = "driver_main".equals(cabSeat.id())
			&& wheelBone != null
			&& hullBones.containsKey("steering_wheel");

		// Anchor shoulders & torso comfortably below eye_pos (> 0.24 m clear of the 0.05 m 1P near plane),
		// leaning slightly forward when gripping a cab steering wheel so both hands stay in natural 2-bone reach.
		// Keep hips, neck, and head vertically aligned over the torso spine (no recessed/sunken head behind chest).
		float shoulderY = ep[1] - 5.2f;
		float torsoY = ep[1] - 8.2f;
		float hipY = ep[1] - 11.8f;
		float headY = ep[1] - 0.48f;
		float shoulderZ = isSteeringDriver
			? Math.min(sp[2] - 1.0f, wheelBone.pivot()[2] + 5.6f)
			: (sp[2] + 0.9f);
		float torsoZ = isSteeringDriver ? (shoulderZ + 1.1f) : (sp[2] + 1.6f);
		float hipZ = torsoZ + 0.35f;
		float headZ = torsoZ - 0.15f;

		Vector3f leftShoulder = clampPointInsideCabX(
			cabMat.transformPosition(new Vector3f(sp[0] + SHOULDER_HALF_WIDTH_U, shoulderY, shoulderZ)),
			safeArmHullX
		);
		Vector3f rightShoulder = clampPointInsideCabX(
			cabMat.transformPosition(new Vector3f(sp[0] - SHOULDER_HALF_WIDTH_U, shoulderY, shoulderZ)),
			safeArmHullX
		);
		Vector3f leftHip = cabMat.transformPosition(new Vector3f(sp[0] + 1.55f, hipY, hipZ));
		Vector3f rightHip = cabMat.transformPosition(new Vector3f(sp[0] - 1.55f, hipY, hipZ));
		Vector3f leftFoot = cabMat.transformPosition(new Vector3f(sp[0] + 1.85f, sp[1] - 5.0f, sp[2] - 6.0f));
		Vector3f rightFoot = cabMat.transformPosition(new Vector3f(sp[0] - 1.85f, sp[1] - 5.0f, sp[2] - 6.0f));
		Vector3f torsoCenter = cabMat.transformPosition(new Vector3f(sp[0], torsoY, torsoZ));
		Vector3f headCenter = cabMat.transformPosition(new Vector3f(sp[0], headY, headZ));

		Vector3f leftGrip;
		Vector3f rightGrip;
		if (isSteeringDriver) {
			float spinDeg = Float.isFinite(steeringWheelSpinZRad)
				? (float) Math.toDegrees(steeringWheelSpinZRad)
				: 0.0f;
			SteeringHandTarget leftHand = evaluateHandOverHandTarget(spinDeg, true);
			SteeringHandTarget rightHand = evaluateHandOverHandTarget(spinDeg, false);
			leftGrip = steeringRimHandToHullM(cabMat, wheelBone, leftHand);
			rightGrip = steeringRimHandToHullM(cabMat, wheelBone, rightHand);
		} else {
			boolean rightSidePassenger = sp[0] < -1.0f;
			leftGrip = cabMat.transformPosition(new Vector3f(sp[0] + 2.0f, sp[1] - 0.8f, sp[2] - 4.6f));
			rightGrip = rightSidePassenger
				? cabMat.transformPosition(new Vector3f(sp[0] - 2.0f, sp[1] + 1.2f, sp[2] - 5.5f))
				: cabMat.transformPosition(new Vector3f(sp[0] - 2.0f, sp[1] - 0.8f, sp[2] - 4.6f));
		}
		clampPointInsideCabX(leftGrip, safeArmHullX);
		clampPointInsideCabX(rightGrip, safeArmHullX);
		return new DriverCabPose(
			leftShoulder, rightShoulder, leftGrip, rightGrip,
			leftHip, rightHip, leftFoot, rightFoot,
			torsoCenter, headCenter
		);
	}

	private static Vector3f steeringRimHandToHullM(
		Matrix4f cabMat,
		GeoBone wheelBone,
		SteeringHandTarget hand
	) {
		float[] wp = wheelBone.pivot();
		float clockRad = (float) Math.toRadians(hand.clockAngleDeg());
		Vector3f localOff = new Vector3f(
			-STEERING_RIM_RADIUS_U * (float) Math.sin(clockRad),
			STEERING_RIM_RADIUS_U * (float) Math.cos(clockRad),
			STEERING_RIM_BASE_Z_U + hand.zLiftU()
		);
		wheelBone.restRotationQuat().transform(localOff);
		return cabMat.transformPosition(new Vector3f(wp[0] + localOff.x, wp[1] + localOff.y, wp[2] + localOff.z));
	}

	private static float inferWrappedSteeringWheelSpinZRad(GeoModel geo, Map<String, Matrix4f> hullBones) {
		if (geo == null || hullBones == null) {
			return 0.0f;
		}
		GeoBone wheelBone = geo.findBone("steering_wheel").orElse(null);
		if (wheelBone == null) {
			return 0.0f;
		}
		Matrix4f wheelMat = hullBones.get("steering_wheel");
		Matrix4f cabMat = wheelBone.parent() != null ? hullBones.get(wheelBone.parent()) : null;
		if (wheelMat == null || cabMat == null) {
			return 0.0f;
		}
		float[] wp = wheelBone.pivot();
		Quaternionf restRot = wheelBone.restRotationQuat();
		Vector3f upLocal = restRot.transform(new Vector3f(0.0f, 1.0f, 0.0f));
		Vector3f rightLocal = restRot.transform(new Vector3f(-1.0f, 0.0f, 0.0f));
		Vector3f pivotHull = cabMat.transformPosition(new Vector3f(wp));
		Vector3f upAxis = cabMat.transformPosition(new Vector3f(wp[0] + upLocal.x, wp[1] + upLocal.y, wp[2] + upLocal.z))
			.sub(pivotHull);
		Vector3f rightAxis = cabMat.transformPosition(new Vector3f(wp[0] + rightLocal.x, wp[1] + rightLocal.y, wp[2] + rightLocal.z))
			.sub(pivotHull);
		Vector3f spunTop = wheelMat.transformPosition(new Vector3f(wp[0], wp[1] + 1.0f, wp[2]))
			.sub(pivotHull);
		if (upAxis.lengthSquared() < 1e-8f || rightAxis.lengthSquared() < 1e-8f || spunTop.lengthSquared() < 1e-8f) {
			return 0.0f;
		}
		upAxis.normalize();
		rightAxis.normalize();
		spunTop.normalize();
		return (float) Math.atan2(spunTop.dot(rightAxis), spunTop.dot(upAxis));
	}

	private static void submitSeatedCabOccupants(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		ClientWorldState worldState,
		VehicleClientEntity entity,
		VehicleAssets va,
		InterpolatedVehiclePose interp,
		Map<String, Matrix4f> hullBones,
		float steeringWheelSpinZRad,
		int vehicleLight,
		boolean flirActive,
		FirstPersonOpticRole cullRole,
		float partialTick,
		ClientLevel level
	) {
		if (entity.isKnockedOut() || cullRole != FirstPersonOpticRole.NONE) {
			return;
		}
		Map<String, Integer> occupants = worldState.seatOccupants(entity.vehicleId());
		SeatBinding localSeat = worldState.localSeat().orElse(null);
		Minecraft mc = Minecraft.getInstance();
		float invU = 1.0f / Math.max(va.spec().unitsPerMeter(), 1.0f);
		float[] hullFwd = interp.toWorldDirection(null, new float[] {0.0f, 0.0f, -1.0f});
		float hullYawDeg = (float) Math.toDegrees(Math.atan2(-hullFwd[0], hullFwd[2]));

		for (SeatDef seatDef : va.spec().seats()) {
			if (!"cab".equals(seatDef.parentBone())) {
				continue;
			}
			boolean isLocalInSeat = localSeat != null
				&& localSeat.vehicleId() == entity.vehicleId()
				&& seatDef.id().equals(localSeat.seatId());
			Integer occEntityId = occupants.get(seatDef.id());
			if (occEntityId == null && isLocalInSeat) {
				occEntityId = worldState.localPlayerEntityId();
			}
			if (occEntityId == null) {
				continue;
			}
			DriverCabPose cabPose = computeDriverCabPose(
				va.geo(), va.spec(), hullBones, seatDef, steeringWheelSpinZRad
			);
			if (cabPose == null) {
				continue;
			}

			AbstractClientPlayer occPlayer = null;
			if (isLocalInSeat && mc != null && mc.player != null) {
				occPlayer = mc.player;
			} else if (level != null && occEntityId != Integer.MIN_VALUE) {
				Entity ent = level.getEntity(occEntityId);
				if (ent instanceof AbstractClientPlayer acp) {
					occPlayer = acp;
				}
			}
			Identifier skinTex = DefaultPlayerSkin.getDefaultTexture();
			boolean slimArms = false;
			if (occPlayer != null) {
				PlayerSkin skin = occPlayer.getSkin();
				if (skin != null) {
					if (skin.body() != null && skin.body().texturePath() != null) {
						skinTex = skin.body().texturePath();
					}
					slimArms = skin.model() == PlayerModelType.SLIM;
				}
			}

			boolean hideLocalHead = isLocalInSeat
				&& Sector0ClientMod.opticsState().isLocalFirstPersonCab(entity.vehicleId())
				&& !ArtilleryStrategicCamera.shared().isActive();
			Identifier renderTex;
			int renderTint;
			int renderLight;
			if (flirActive) {
				Sector0ClientMod.decalAtlas().ensureUploaded();
				renderTex = Sector0ClientMod.decalAtlas().solidWhiteTextureId();
				renderTint = 0xFFF4F4F4;
				renderLight = LightCoordsUtil.FULL_BRIGHT;
			} else {
				renderTex = skinTex;
				renderTint = 0xFFFFFFFF;
				renderLight = vehicleLight;
			}

			float headYawRad = 0.0f;
			float headPitchRad = 0.0f;
			if (occPlayer != null && !hideLocalHead) {
				float relYawCcwDeg = -InterpolationMath.wrapDegrees(occPlayer.getViewYRot(partialTick) - hullYawDeg);
				headYawRad = (float) Math.toRadians(Math.clamp(relYawCcwDeg, -70.0f, 70.0f));
				headPitchRad = (float) Math.toRadians(Math.clamp(-occPlayer.getViewXRot(partialTick), -35.0f, 30.0f));
			}
			final float finalHeadYawRad = headYawRad;
			final float finalHeadPitchRad = headPitchRad;
			final int armPxW = slimArms ? 3 : 4;
			final float armW = (slimArms ? 2.15f : MAX_CAB_ARM_WIDTH_U) * invU;
			final float armD = MAX_CAB_ARM_DEPTH_U * invU;
			final float legSize = 2.9f * invU;
			final float[] safeArmHullX = computeCabSafeArmCenterlineBoundsHullX(
				va.geo(), va.spec(), armW, armD, CAB_FOREARM_TIP_EXT_M
			);

			collector.submitCustomGeometry(
				poseStack,
				RenderTypes.entityCutoutCull(renderTex),
				(pose, vc) -> {
					Matrix4f worldMat = new Matrix4f();
					Matrix3f normalMat = new Matrix3f();
					Matrix3f partRot = new Matrix3f();
					Vector3f pos = new Vector3f();
					Vector3f norm = new Vector3f();
					Vector3f leftElbowPole = defaultCabElbowPole(true);
					Vector3f rightElbowPole = defaultCabElbowPole(false);

					// 2-segment bent-elbow arms with split 64x64 skin UV (left arm 32,48; right arm 40,16).
					emitTwoSegmentArm(
						pose, vc, cabPose.leftShoulderHullM(), cabPose.leftGripHullM(), leftElbowPole,
						DRIVER_ARM_UPPER_LEN_M, DRIVER_ARM_FORE_LEN_M, armW, armD, CAB_FOREARM_TIP_EXT_M,
						safeArmHullX, 32, 48, armPxW, renderLight, renderTint, worldMat, normalMat, partRot, pos, norm
					);
					emitTwoSegmentArm(
						pose, vc, cabPose.rightShoulderHullM(), cabPose.rightGripHullM(), rightElbowPole,
						DRIVER_ARM_UPPER_LEN_M, DRIVER_ARM_FORE_LEN_M, armW, armD, CAB_FOREARM_TIP_EXT_M,
						safeArmHullX, 40, 16, armPxW, renderLight, renderTint, worldMat, normalMat, partRot, pos, norm
					);

					// Seated legs bent forward on seat cushion (left leg UV 16,48; right leg UV 0,16).
					emitLimbSegmentCuboid(
						pose, vc, cabPose.leftHipHullM(), cabPose.leftFootHullM(),
						legSize, legSize, 0.0f, 16, 48, 4, 0, 12, true, true,
						renderLight, renderTint, worldMat, normalMat, partRot, pos, norm
					);
					emitLimbSegmentCuboid(
						pose, vc, cabPose.rightHipHullM(), cabPose.rightFootHullM(),
						legSize, legSize, 0.0f, 0, 16, 4, 0, 12, true, true,
						renderLight, renderTint, worldMat, normalMat, partRot, pos, norm
					);

					// Always render torso (chest + shoulders) so 1P cab head turns show shoulders/sleeves instead of empty void.
					Matrix4f torsoHull = new Matrix4f().translation(cabPose.torsoCenterHullM());
					worldMat.set(pose.pose()).mul(torsoHull);
					normalMat.set(pose.normal());
					emitMinecraftSkinBox(
						vc, worldMat, normalMat,
						6.2f * invU, 8.0f * invU, 3.0f * invU, 0.0f,
						16, 16, 8, 12, 4, renderLight, renderTint, pos, norm
					);

					if (!hideLocalHead) {
						// Short neck bridging torso top to head base so the head sits cleanly on the neck.
						float headSizeM = 5.44f * invU;
						float neckHalfHeadM = headSizeM * 0.5f;
						Matrix4f neckHull = new Matrix4f().translation(
							cabPose.headCenterHullM().x,
							cabPose.torsoCenterHullM().y + 4.55f * invU,
							cabPose.headCenterHullM().z
						);
						worldMat.set(pose.pose()).mul(neckHull);
						normalMat.set(pose.normal());
						emitMinecraftSkinBox(
							vc, worldMat, normalMat,
							2.3f * invU, 1.35f * invU, 2.3f * invU, 0.0f,
							8, 8, 4, 4, 4, renderLight, renderTint, pos, norm
						);

						// Pivot head around its neck base (bottom of head cube) so pitch/nod never sinks the chin into the chest.
						Matrix4f headHull = new Matrix4f()
							.translation(
								cabPose.headCenterHullM().x,
								cabPose.headCenterHullM().y - neckHalfHeadM,
								cabPose.headCenterHullM().z
							)
							.rotateY(finalHeadYawRad)
							.rotateX(finalHeadPitchRad);
						worldMat.set(pose.pose()).mul(headHull);
						partRot.set(headHull);
						normalMat.set(pose.normal()).mul(partRot);
						emitMinecraftSkinBox(
							vc, worldMat, normalMat,
							headSizeM, headSizeM, headSizeM, neckHalfHeadM,
							0, 0, 8, 8, 8, renderLight, renderTint, pos, norm
						);
					}
				}
			);
		}
	}

	private static void emitTwoSegmentArm(
		PoseStack.Pose pose,
		VertexConsumer vc,
		Vector3f shoulderHullM,
		Vector3f handTargetHullM,
		Vector3f elbowPoleHintHullM,
		float upperLenM,
		float foreLenM,
		float armW,
		float armD,
		float handTipExtensionM,
		float[] safeHullXBounds,
		int texU,
		int texV,
		int armPxW,
		int packedLight,
		int tintArgb,
		Matrix4f worldMat,
		Matrix3f normalMat,
		Matrix3f partRot,
		Vector3f pos,
		Vector3f norm
	) {
		Vector3f elbowHullM = solveClampedTwoBoneElbow(
			shoulderHullM, handTargetHullM, elbowPoleHintHullM, upperLenM, foreLenM, safeHullXBounds
		);
		// Upper arm: top half of 64x64 arm texture (texV + 4 .. +6 px).
		emitLimbSegmentCuboid(
			pose, vc, shoulderHullM, elbowHullM,
			armW, armD, CAB_UPPER_ARM_TIP_EXT_M, texU, texV, armPxW, 0, 6, true, false,
			packedLight, tintArgb, worldMat, normalMat, partRot, pos, norm
		);
		// Forearm: bottom half of 64x64 arm texture (+6 .. +12 px, showing sleeve cuff & bare hand).
		emitLimbSegmentCuboid(
			pose, vc, elbowHullM, handTargetHullM,
			armW, armD, handTipExtensionM, texU, texV, armPxW, 6, 6, false, true,
			packedLight, tintArgb, worldMat, normalMat, partRot, pos, norm
		);
	}

	/**
	 * Returns all 8 hull-local meter corners of a rendered limb cuboid from {@code originHullM} to {@code targetHullM}.
	 */
	public static Vector3f[] computeLimbCuboidCornersHullM(
		Vector3f originHullM,
		Vector3f targetHullM,
		float limbW,
		float limbD,
		float tipExtensionM
	) {
		Matrix4f partHull = buildLimbSegmentMatrix(originHullM, targetHullM);
		if (partHull == null) {
			return new Vector3f[0];
		}
		float totalLen = originHullM.distance(targetHullM) + tipExtensionM;
		float hx = limbW * 0.5f;
		float hy = totalLen * 0.5f;
		float hz = limbD * 0.5f;
		float y0 = -totalLen * 0.5f - hy;
		float y1 = -totalLen * 0.5f + hy;
		return new Vector3f[] {
			partHull.transformPosition(new Vector3f(-hx, y0, -hz)),
			partHull.transformPosition(new Vector3f(+hx, y0, -hz)),
			partHull.transformPosition(new Vector3f(-hx, y0, +hz)),
			partHull.transformPosition(new Vector3f(+hx, y0, +hz)),
			partHull.transformPosition(new Vector3f(-hx, y1, -hz)),
			partHull.transformPosition(new Vector3f(+hx, y1, -hz)),
			partHull.transformPosition(new Vector3f(-hx, y1, +hz)),
			partHull.transformPosition(new Vector3f(+hx, y1, +hz))
		};
	}

	private static Matrix4f buildLimbSegmentMatrix(Vector3f originHullM, Vector3f targetHullM) {
		Vector3f toTarget = new Vector3f(targetHullM).sub(originHullM);
		float len = toTarget.length();
		if (!Float.isFinite(len) || len < 1e-4f) {
			return null;
		}
		Vector3f ay = new Vector3f(toTarget).div(-len); // Points from tip back to joint (+Y_local)
		Vector3f refUp = Math.abs(ay.y) > 0.92f ? new Vector3f(0.0f, 0.0f, 1.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f ax = refUp.cross(ay, new Vector3f()).normalize();
		Vector3f az = ax.cross(ay, new Vector3f()).normalize();

		Matrix4f partHull = new Matrix4f();
		partHull.m00(ax.x).m01(ax.y).m02(ax.z).m03(0.0f);
		partHull.m10(ay.x).m11(ay.y).m12(ay.z).m13(0.0f);
		partHull.m20(az.x).m21(az.y).m22(az.z).m23(0.0f);
		partHull.m30(originHullM.x).m31(originHullM.y).m32(originHullM.z).m33(1.0f);
		return partHull;
	}

	private static void emitLimbSegmentCuboid(
		PoseStack.Pose pose,
		VertexConsumer vc,
		Vector3f originHullM,
		Vector3f targetHullM,
		float limbW,
		float limbD,
		float tipExtensionM,
		int texU,
		int texV,
		int limbPxW,
		int sideVOffset,
		int sidePxH,
		boolean useTopCapUv,
		boolean useBottomCapUv,
		int packedLight,
		int tintArgb,
		Matrix4f worldMat,
		Matrix3f normalMat,
		Matrix3f partRot,
		Vector3f pos,
		Vector3f norm
	) {
		Matrix4f partHull = buildLimbSegmentMatrix(originHullM, targetHullM);
		if (partHull == null) {
			return;
		}
		float len = originHullM.distance(targetHullM);

		float totalLen = len + tipExtensionM;
		worldMat.set(pose.pose()).mul(partHull);
		partRot.set(partHull);
		normalMat.set(pose.normal()).mul(partRot);
		// Shift box by -totalLen/2 along local Y so y=0 anchors at joint and y=-totalLen reaches target.
		emitMinecraftSkinSubBox(
			vc, worldMat, normalMat,
			limbW, totalLen, limbD, -totalLen * 0.5f,
			texU, texV, limbPxW, 4, sideVOffset, sidePxH, useTopCapUv, useBottomCapUv,
			packedLight, tintArgb, pos, norm
		);
	}

	private static void emitMinecraftSkinBox(
		VertexConsumer vc,
		Matrix4f worldMat,
		Matrix3f normalMat,
		float sizeX,
		float sizeY,
		float sizeZ,
		float centerY,
		int texU,
		int texV,
		int pxW,
		int pxH,
		int pxD,
		int packedLight,
		int tintArgb,
		Vector3f pos,
		Vector3f norm
	) {
		emitMinecraftSkinSubBox(
			vc, worldMat, normalMat, sizeX, sizeY, sizeZ, centerY,
			texU, texV, pxW, pxD, 0, pxH, true, true, packedLight, tintArgb, pos, norm
		);
	}

	private static void emitMinecraftSkinSubBox(
		VertexConsumer vc,
		Matrix4f worldMat,
		Matrix3f normalMat,
		float sizeX,
		float sizeY,
		float sizeZ,
		float centerY,
		int texU,
		int texV,
		int pxW,
		int pxD,
		int sideVOffset,
		int sidePxH,
		boolean useTopCapUv,
		boolean useBottomCapUv,
		int packedLight,
		int tintArgb,
		Vector3f pos,
		Vector3f norm
	) {
		float x0 = -sizeX * 0.5f;
		float x1 = sizeX * 0.5f;
		float y0 = centerY - sizeY * 0.5f;
		float y1 = centerY + sizeY * 0.5f;
		float z0 = -sizeZ * 0.5f;
		float z1 = sizeZ * 0.5f;
		float inv = 1.0f / SKIN_ATLAS_SIZE;
		float sideV0 = (texV + pxD + sideVOffset) * inv;
		float sideV1 = (texV + pxD + sideVOffset + sidePxH) * inv;

		// Front (-Z)
		emitSkinQuad(vc, worldMat, normalMat,
			x1, y1, z0, x1, y0, z0, x0, y0, z0, x0, y1, z0,
			0.0f, 0.0f, -1.0f,
			(texU + pxD) * inv, sideV0, (texU + pxD + pxW) * inv, sideV1,
			packedLight, tintArgb, pos, norm);
		// Back (+Z)
		emitSkinQuad(vc, worldMat, normalMat,
			x0, y1, z1, x0, y0, z1, x1, y0, z1, x1, y1, z1,
			0.0f, 0.0f, 1.0f,
			(texU + 2 * pxD + pxW) * inv, sideV0, (texU + 2 * pxD + 2 * pxW) * inv, sideV1,
			packedLight, tintArgb, pos, norm);
		// Right (+X)
		emitSkinQuad(vc, worldMat, normalMat,
			x1, y1, z1, x1, y0, z1, x1, y0, z0, x1, y1, z0,
			1.0f, 0.0f, 0.0f,
			texU * inv, sideV0, (texU + pxD) * inv, sideV1,
			packedLight, tintArgb, pos, norm);
		// Left (-X)
		emitSkinQuad(vc, worldMat, normalMat,
			x0, y1, z0, x0, y0, z0, x0, y0, z1, x0, y1, z1,
			-1.0f, 0.0f, 0.0f,
			(texU + pxD + pxW) * inv, sideV0, (texU + 2 * pxD + pxW) * inv, sideV1,
			packedLight, tintArgb, pos, norm);
		// Top (+Y)
		float topV0 = useTopCapUv ? (texV * inv) : sideV0;
		float topV1 = useTopCapUv ? ((texV + pxD) * inv) : ((texV + pxD + sideVOffset + 1) * inv);
		emitSkinQuad(vc, worldMat, normalMat,
			x1, y1, z1, x1, y1, z0, x0, y1, z0, x0, y1, z1,
			0.0f, 1.0f, 0.0f,
			(texU + pxD) * inv, topV0, (texU + pxD + pxW) * inv, topV1,
			packedLight, tintArgb, pos, norm);
		// Bottom (-Y)
		float botU0 = useBottomCapUv ? ((texU + pxD + pxW) * inv) : ((texU + pxD) * inv);
		float botU1 = useBottomCapUv ? ((texU + pxD + 2 * pxW) * inv) : ((texU + pxD + pxW) * inv);
		float botV0 = useBottomCapUv ? (texV * inv) : ((texV + pxD + sideVOffset + sidePxH - 1) * inv);
		float botV1 = useBottomCapUv ? ((texV + pxD) * inv) : sideV1;
		emitSkinQuad(vc, worldMat, normalMat,
			x1, y0, z0, x1, y0, z1, x0, y0, z1, x0, y0, z0,
			0.0f, -1.0f, 0.0f,
			botU0, botV0, botU1, botV1,
			packedLight, tintArgb, pos, norm);
	}

	private static void emitSkinQuad(
		VertexConsumer vc,
		Matrix4f worldMat,
		Matrix3f normalMat,
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		float x2, float y2, float z2,
		float x3, float y3, float z3,
		float nx, float ny, float nz,
		float u0, float v0, float u1, float v1,
		int packedLight,
		int tintArgb,
		Vector3f pos,
		Vector3f norm
	) {
		normalMat.transform(norm.set(nx, ny, nz));
		if (norm.lengthSquared() > 1e-8f) {
			norm.normalize();
		} else {
			norm.set(0.0f, 1.0f, 0.0f);
		}
		worldMat.transformPosition(pos.set(x0, y0, z0));
		vc.addVertex(pos.x, pos.y, pos.z, tintArgb, u0, v0, OverlayTexture.NO_OVERLAY, packedLight, norm.x, norm.y, norm.z);
		worldMat.transformPosition(pos.set(x1, y1, z1));
		vc.addVertex(pos.x, pos.y, pos.z, tintArgb, u0, v1, OverlayTexture.NO_OVERLAY, packedLight, norm.x, norm.y, norm.z);
		worldMat.transformPosition(pos.set(x2, y2, z2));
		vc.addVertex(pos.x, pos.y, pos.z, tintArgb, u1, v1, OverlayTexture.NO_OVERLAY, packedLight, norm.x, norm.y, norm.z);
		worldMat.transformPosition(pos.set(x3, y3, z3));
		vc.addVertex(pos.x, pos.y, pos.z, tintArgb, u1, v0, OverlayTexture.NO_OVERLAY, packedLight, norm.x, norm.y, norm.z);
	}

	/**
	 * Resolves live MLRS loaded-tube bitmask, falling back to synthesizing remaining loaded tubes in
	 * {@code fire_order} when a legacy snapshot sends {@code rocketTubeMask == 0L} while {@code primaryAmmo > 0}.
	 */
	public static long resolveEffectiveRocketTubeMask(
		RocketPodGridDef grid,
		long liveMask,
		int[] perSlotAmmo,
		int bustleAmmo,
		int hullAmmo
	) {
		if (grid == null) {
			return 0L;
		}
		int totalTubes = Math.min(Math.max(grid.rows(), 0) * Math.max(grid.cols(), 0), 64);
		if (totalTubes <= 0) {
			return 0L;
		}
		long validMask = totalTubes == 64 ? -1L : ((1L << totalTubes) - 1L);
		long maskedLive = liveMask & validMask;
		if (maskedLive != 0L) {
			return maskedLive;
		}
		int primaryAmmo = 0;
		if (perSlotAmmo != null && perSlotAmmo.length > 0) {
			for (int c : perSlotAmmo) {
				if (c > 0) {
					primaryAmmo += c;
				}
			}
		} else {
			primaryAmmo = Math.max(0, bustleAmmo) + Math.max(0, hullAmmo);
		}
		if (primaryAmmo <= 0) {
			return 0L;
		}
		int remaining = Math.min(primaryAmmo, totalTubes);
		int[] order = new int[totalTubes];
		boolean[] seen = new boolean[totalTubes];
		int write = 0;
		for (int idx : grid.fireOrder()) {
			if (idx >= 0 && idx < totalTubes && !seen[idx]) {
				seen[idx] = true;
				order[write++] = idx;
			}
		}
		for (int idx = 0; idx < totalTubes && write < totalTubes; idx++) {
			if (!seen[idx]) {
				order[write++] = idx;
			}
		}
		long synthesized = 0L;
		int firstLoadedPos = totalTubes - remaining;
		for (int pos = firstLoadedPos; pos < totalTubes; pos++) {
			synthesized |= (1L << order[pos]);
		}
		return synthesized;
	}

	private record AxialPodQuad(float minX, float maxX, float minY, float maxY, float z, float cx, float cy, float w, float h) {
		boolean covers(float x, float y) {
			return x >= minX - 0.1f && x <= maxX + 0.1f && y >= minY - 0.1f && y <= maxY + 0.1f;
		}
	}

	/**
	 * Computes data-driven front/rear tube centers and radii in {@code parentBone} geo space.
	 * Automatically snaps to dedicated per-tube bore quads when modeled (e.g. HIMARS 6-cell collars)
	 * and falls back cleanly to exact {@code rocket_pod_grid} spacing on faceplate pods (e.g. BM-21 Grad).
	 */
	public static List<RocketTubeSlot> computeRocketTubeSlots(GeoBone parentBone, RocketPodGridDef grid) {
		if (parentBone == null || grid == null) {
			return List.of();
		}
		int rows = grid.rows();
		int cols = grid.cols();
		int totalTubes = Math.min(Math.max(rows, 0) * Math.max(cols, 0), 64);
		if (totalTubes <= 0) {
			return List.of();
		}
		float[] origin = grid.originU();
		float[] colStep = grid.colStepU();
		float[] rowStep = grid.rowStepU();
		float colPitch = Math.max(0.5f, (float) Math.hypot(colStep[0], colStep[1]));
		float rowPitch = Math.max(0.5f, (float) Math.hypot(rowStep[0], rowStep[1]));
		float minPitch = Math.min(colPitch, rowPitch);
		float maxPitch = Math.max(colPitch, rowPitch);

		List<AxialPodQuad> frontQuads = new ArrayList<>();
		List<AxialPodQuad> rearQuads = new ArrayList<>();
		List<AxialPodQuad> frontBores = new ArrayList<>();
		List<AxialPodQuad> rearBores = new ArrayList<>();
		for (BakedQuad q : parentBone.quads()) {
			if (Math.abs(q.nz()) < 0.5f) {
				continue;
			}
			float minX = Math.min(Math.min(q.v0().x(), q.v1().x()), Math.min(q.v2().x(), q.v3().x()));
			float maxX = Math.max(Math.max(q.v0().x(), q.v1().x()), Math.max(q.v2().x(), q.v3().x()));
			float minY = Math.min(Math.min(q.v0().y(), q.v1().y()), Math.min(q.v2().y(), q.v3().y()));
			float maxY = Math.max(Math.max(q.v0().y(), q.v1().y()), Math.max(q.v2().y(), q.v3().y()));
			float z = 0.25f * (q.v0().z() + q.v1().z() + q.v2().z() + q.v3().z());
			float w = maxX - minX;
			float h = maxY - minY;
			AxialPodQuad aq = new AxialPodQuad(minX, maxX, minY, maxY, z, 0.5f * (minX + maxX), 0.5f * (minY + maxY), w, h);
			boolean isSmallBore = w < colPitch * 0.90f && h < rowPitch * 0.90f
				&& Math.min(w, h) >= 1.2f && (Math.min(w, h) / Math.max(w, h)) >= 0.70f;
			if (q.nz() < -0.5f) {
				frontQuads.add(aq);
				if (isSmallBore) {
					frontBores.add(aq);
				}
			} else {
				rearQuads.add(aq);
				if (isSmallBore) {
					rearBores.add(aq);
				}
			}
		}

		// Try all-or-nothing snap to modeled individual bore collars (e.g. 6-cell HIMARS pod).
		AxialPodQuad[] snappedFront = new AxialPodQuad[totalTubes];
		boolean allSnapped = frontBores.size() >= totalTubes;
		if (allSnapped) {
			boolean[] used = new boolean[frontBores.size()];
			float snapDistSqMax = (maxPitch * 0.65f) * (maxPitch * 0.65f);
			for (int idx = 0; idx < totalTubes; idx++) {
				int r = idx / cols;
				int c = idx % cols;
				float gx = origin[0] + c * colStep[0] + r * rowStep[0];
				float gy = origin[1] + c * colStep[1] + r * rowStep[1];
				int bestIdx = -1;
				float bestScore = Float.POSITIVE_INFINITY;
				for (int j = 0; j < frontBores.size(); j++) {
					if (used[j]) {
						continue;
					}
					AxialPodQuad b = frontBores.get(j);
					float dx = b.cx() - gx;
					float dy = b.cy() - gy;
					float dSq = dx * dx + dy * dy;
					if (dSq > snapDistSqMax) {
						continue;
					}
					// Favor frontmost bore quad if multiple coaxial inner caps exist.
					float score = dSq + Math.max(0.0f, b.z()) * 0.02f;
					if (score < bestScore) {
						bestScore = score;
						bestIdx = j;
					}
				}
				if (bestIdx < 0) {
					allSnapped = false;
					break;
				}
				used[bestIdx] = true;
				snappedFront[idx] = frontBores.get(bestIdx);
			}
		}

		List<RocketTubeSlot> slots = new ArrayList<>(totalTubes);
		for (int idx = 0; idx < totalTubes; idx++) {
			int r = idx / cols;
			int c = idx % cols;
			float gx = origin[0] + c * colStep[0] + r * rowStep[0];
			float gy = origin[1] + c * colStep[1] + r * rowStep[1];
			float gz = origin[2] + c * colStep[2] + r * rowStep[2];
			if (allSnapped) {
				AxialPodQuad fb = snappedFront[idx];
				float cx = fb.cx();
				float cy = fb.cy();
				float frontZ = fb.z();
				float rearZ = Float.NEGATIVE_INFINITY;
				float rearMatchDistSq = (minPitch * 0.35f) * (minPitch * 0.35f);
				for (AxialPodQuad rb : rearBores) {
					float dx = rb.cx() - cx;
					float dy = rb.cy() - cy;
					if (dx * dx + dy * dy <= rearMatchDistSq && rb.z() > rearZ) {
						rearZ = rb.z();
					}
				}
				if (!Float.isFinite(rearZ)) {
					rearZ = findOutermostRearZ(rearQuads, cx, cy, frontZ + 44.0f);
				}
				float radiusU = Math.min(fb.w(), fb.h()) * 0.44f;
				slots.add(new RocketTubeSlot(idx, cx, cy, frontZ, rearZ, radiusU));
			} else {
				float frontZ = findOutermostFrontZ(frontQuads, gx, gy, gz);
				float rearZ = findOutermostRearZ(rearQuads, gx, gy, frontZ + 44.0f);
				float radiusU = minPitch * 0.42f;
				slots.add(new RocketTubeSlot(idx, gx, gy, frontZ, rearZ, radiusU));
			}
		}
		return List.copyOf(slots);
	}

	private static float findOutermostFrontZ(List<AxialPodQuad> frontQuads, float x, float y, float fallbackZ) {
		float best = Float.POSITIVE_INFINITY;
		for (AxialPodQuad q : frontQuads) {
			if (q.covers(x, y) && q.z() < best) {
				best = q.z();
			}
		}
		return Float.isFinite(best) ? best : fallbackZ;
	}

	private static float findOutermostRearZ(List<AxialPodQuad> rearQuads, float x, float y, float fallbackZ) {
		float best = Float.NEGATIVE_INFINITY;
		for (AxialPodQuad q : rearQuads) {
			if (q.covers(x, y) && q.z() > best) {
				best = q.z();
			}
		}
		return Float.isFinite(best) ? best : fallbackZ;
	}

	private static void submitRocketPodTubes(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		VehicleClientEntity entity,
		VehicleAssets va,
		VehicleState curr,
		Map<String, Matrix4f> hullBones,
		float unitsPerMeter,
		int vehicleLight,
		boolean flirActive,
		FirstPersonOpticRole cullRole,
		double distSq
	) {
		List<WeaponDef> weapons = va.spec().weapons();
		boolean anyPod = false;
		for (WeaponDef w : weapons) {
			if (w.rocketPodGrid() != null) {
				anyPod = true;
				break;
			}
		}
		if (!anyPod) {
			return;
		}
		Sector0ClientMod.decalAtlas().ensureUploaded();
		Identifier whiteTex = Sector0ClientMod.decalAtlas().solidWhiteTextureId();
		boolean knockedOut = entity.isKnockedOut();

		for (WeaponDef weapon : weapons) {
			RocketPodGridDef grid = weapon.rocketPodGrid();
			if (grid == null || shouldCullBoneForFirstPersonOptic(va.geo(), weapon.parentBone(), cullRole)) {
				continue;
			}
			Matrix4f boneHullMat = hullBones.get(weapon.parentBone());
			GeoBone parentBone = va.geo().findBone(weapon.parentBone()).orElse(null);
			if (boneHullMat == null || parentBone == null) {
				continue;
			}
			String cacheKey = va.spec().id() + ":" + weapon.id();
			List<RocketTubeSlot> slots = ROCKET_TUBE_LAYOUT_CACHE.computeIfAbsent(
				cacheKey, k -> computeRocketTubeSlots(parentBone, grid)
			);
			if (slots.isEmpty()) {
				continue;
			}
			long tubeMask = resolveEffectiveRocketTubeMask(
				grid, curr.rocketTubeMask(), curr.perSlotAmmo(), curr.bustleAmmoCount(), curr.hullAmmoCount()
			);
			collector.submitCustomGeometry(
				poseStack,
				RenderTypes.entityCutoutCull(whiteTex),
				(pose, vc) -> emitRocketPodTubes(
					pose, vc, boneHullMat, unitsPerMeter, slots, tubeMask, vehicleLight, flirActive, knockedOut, distSq
				)
			);
		}
	}

	private static void emitRocketPodTubes(
		PoseStack.Pose pose,
		VertexConsumer vc,
		Matrix4f boneHullMat,
		float unitsPerMeter,
		List<RocketTubeSlot> slots,
		long tubeMask,
		int packedLight,
		boolean flirActive,
		boolean knockedOut,
		double distSq
	) {
		Matrix4f worldMat = new Matrix4f(pose.pose()).mul(boneHullMat);
		Matrix3f boneRot = new Matrix3f().set(boneHullMat);
		Matrix3f normalMat = new Matrix3f(pose.normal()).mul(boneRot).scale(unitsPerMeter);
		Vector3f pos = new Vector3f();
		Vector3f norm = new Vector3f();

		int boreBlack = flirActive ? 0xFF3C3C3C : 0xFF101215;
		int emptyLip = flirActive ? 0xFF8C8C8C : 0xFF282C30;
		int shadowBack = flirActive ? 0xFF6A6A6A : 0xFF15181C;
		int oliveBody = flirActive ? 0xFFD4D4D4 : (knockedOut ? multiplyRgb(0xFF4F5A42, 0.45f) : 0xFF4F5A42);
		int yellowBand = flirActive ? 0xFFE4E4E4 : (knockedOut ? multiplyRgb(0xFFDDB028, 0.45f) : 0xFFDDB028);
		int ogiveCone = flirActive ? 0xFFD0D0D0 : (knockedOut ? multiplyRgb(0xFF3E4838, 0.45f) : 0xFF3E4838);
		int copperTip = flirActive ? 0xFFE8E8E8 : (knockedOut ? multiplyRgb(0xFFC47B3A, 0.45f) : 0xFFC47B3A);
		int nozzleBell = flirActive ? 0xFFDADADA : (knockedOut ? multiplyRgb(0xFF70767E, 0.45f) : 0xFF70767E);
		int nozzleCap = flirActive ? 0xFFE4E4E4 : (knockedOut ? multiplyRgb(0xFF889098, 0.45f) : 0xFF889098);
		int nozzleThroat = flirActive ? 0xFF989898 : 0xFF282B30;
		boolean farLod = distSq > ROCKET_POD_LOD_DIST_SQ;

		for (RocketTubeSlot slot : slots) {
			float cx = slot.cx();
			float cy = slot.cy();
			float fz = slot.frontZ();
			float rz = slot.rearZ();
			float r = slot.radiusU();
			boolean loaded = ((tubeMask >>> slot.tubeIndex()) & 1L) != 0L;

			if (farLod) {
				// Medium/far LOD (>35 m): 2 crisp quads per tube (30x fewer verts than full 8-sided warheads).
				if (loaded) {
					emitTubeSimpleQuad(vc, worldMat, normalMat, cx, cy, fz - 0.10f, r * 0.80f, true, oliveBody, packedLight, pos, norm);
					emitTubeSimpleQuad(vc, worldMat, normalMat, cx, cy, rz + 0.10f, r * 0.78f, false, nozzleCap, packedLight, pos, norm);
				} else {
					emitTubeSimpleQuad(vc, worldMat, normalMat, cx, cy, fz - 0.10f, r * 0.88f, true, boreBlack, packedLight, pos, norm);
					emitTubeSimpleQuad(vc, worldMat, normalMat, cx, cy, rz + 0.10f, r * 0.88f, false, boreBlack, packedLight, pos, norm);
				}
				continue;
			}

			if (loaded) {
				// Front: dark bore backing + olive warhead body + yellow HE band + tapered ogive + copper impact fuze.
				float z0 = fz - 0.06f;
				float z1 = fz - r * 0.55f;
				float z2 = fz - r * 0.82f;
				float z3 = fz - r * 1.32f;
				float z4 = fz - r * 1.50f;
				emitTubeOctDisc(vc, worldMat, normalMat, cx, cy, z0, r * 0.96f, true, shadowBack, packedLight, pos, norm);
				emitTubeOctFrustum(vc, worldMat, normalMat, cx, cy, z0, r * 0.80f, z1, r * 0.68f, true, oliveBody, packedLight, pos, norm);
				emitTubeOctFrustum(vc, worldMat, normalMat, cx, cy, z1, r * 0.68f, z2, r * 0.54f, true, yellowBand, packedLight, pos, norm);
				emitTubeOctFrustum(vc, worldMat, normalMat, cx, cy, z2, r * 0.54f, z3, r * 0.22f, true, ogiveCone, packedLight, pos, norm);
				emitTubeOctFrustum(vc, worldMat, normalMat, cx, cy, z3, r * 0.22f, z4, r * 0.09f, true, copperTip, packedLight, pos, norm);
				emitTubeOctDisc(vc, worldMat, normalMat, cx, cy, z4, r * 0.09f, true, copperTip, packedLight, pos, norm);

				// Rear: metallic steel rocket nozzle bell + flat rim + recessed nozzle throat.
				float rz0 = rz + 0.06f;
				float rz1 = rz + r * 0.32f;
				float rz2 = rz + r * 0.36f;
				emitTubeOctDisc(vc, worldMat, normalMat, cx, cy, rz0, r * 0.96f, false, shadowBack, packedLight, pos, norm);
				emitTubeOctFrustum(vc, worldMat, normalMat, cx, cy, rz0, r * 0.78f, rz1, r * 0.60f, false, nozzleBell, packedLight, pos, norm);
				emitTubeOctDisc(vc, worldMat, normalMat, cx, cy, rz1, r * 0.60f, false, nozzleCap, packedLight, pos, norm);
				emitTubeOctDisc(vc, worldMat, normalMat, cx, cy, rz2, r * 0.28f, false, nozzleThroat, packedLight, pos, norm);
			} else {
				// Empty tube: gunmetal rim + unmistakable matte-black hollow bore opening at both front & rear.
				emitTubeOctDisc(vc, worldMat, normalMat, cx, cy, fz - 0.06f, r * 1.00f, true, emptyLip, packedLight, pos, norm);
				emitTubeOctDisc(vc, worldMat, normalMat, cx, cy, fz - 0.12f, r * 0.84f, true, boreBlack, packedLight, pos, norm);
				emitTubeOctDisc(vc, worldMat, normalMat, cx, cy, rz + 0.06f, r * 1.00f, false, emptyLip, packedLight, pos, norm);
				emitTubeOctDisc(vc, worldMat, normalMat, cx, cy, rz + 0.12f, r * 0.84f, false, boreBlack, packedLight, pos, norm);
			}
		}
	}

	private static void emitTubeSimpleQuad(
		VertexConsumer vc,
		Matrix4f worldMat,
		Matrix3f normalMat,
		float cx,
		float cy,
		float z,
		float hs,
		boolean faceFrontNegZ,
		int argb,
		int packedLight,
		Vector3f pos,
		Vector3f norm
	) {
		normalMat.transform(norm.set(0.0f, 0.0f, faceFrontNegZ ? -1.0f : 1.0f));
		if (norm.lengthSquared() > 1e-8f) {
			norm.normalize();
		} else {
			norm.set(0.0f, 1.0f, 0.0f);
		}
		// boneHullMat mirrors X (det < 0): (+x,-y)->(+x,+y)->(-x,+y)->(-x,-y) yields CCW outward -Z normal.
		if (faceFrontNegZ) {
			emitSolidGeoVertex(vc, worldMat, cx + hs, cy - hs, z, argb, packedLight, norm, pos);
			emitSolidGeoVertex(vc, worldMat, cx + hs, cy + hs, z, argb, packedLight, norm, pos);
			emitSolidGeoVertex(vc, worldMat, cx - hs, cy + hs, z, argb, packedLight, norm, pos);
			emitSolidGeoVertex(vc, worldMat, cx - hs, cy - hs, z, argb, packedLight, norm, pos);
		} else {
			emitSolidGeoVertex(vc, worldMat, cx + hs, cy - hs, z, argb, packedLight, norm, pos);
			emitSolidGeoVertex(vc, worldMat, cx - hs, cy - hs, z, argb, packedLight, norm, pos);
			emitSolidGeoVertex(vc, worldMat, cx - hs, cy + hs, z, argb, packedLight, norm, pos);
			emitSolidGeoVertex(vc, worldMat, cx + hs, cy + hs, z, argb, packedLight, norm, pos);
		}
	}

	private static void emitTubeOctDisc(
		VertexConsumer vc,
		Matrix4f worldMat,
		Matrix3f normalMat,
		float cx,
		float cy,
		float z,
		float r,
		boolean faceFrontNegZ,
		int argb,
		int packedLight,
		Vector3f pos,
		Vector3f norm
	) {
		normalMat.transform(norm.set(0.0f, 0.0f, faceFrontNegZ ? -1.0f : 1.0f));
		if (norm.lengthSquared() > 1e-8f) {
			norm.normalize();
		} else {
			norm.set(0.0f, 1.0f, 0.0f);
		}
		// boneHullMat mirrors X (det < 0): increasing angle yields CCW outward normal along -Z (front).
		for (int k = 0; k < TUBE_OCT_SIDES; k += 2) {
			int k1 = (k + 1) & (TUBE_OCT_SIDES - 1);
			int k2 = (k + 2) & (TUBE_OCT_SIDES - 1);
			float x0 = cx + r * TUBE_OCT_COS[k];
			float y0 = cy + r * TUBE_OCT_SIN[k];
			float x1 = cx + r * TUBE_OCT_COS[k1];
			float y1 = cy + r * TUBE_OCT_SIN[k1];
			float x2 = cx + r * TUBE_OCT_COS[k2];
			float y2 = cy + r * TUBE_OCT_SIN[k2];
			if (faceFrontNegZ) {
				emitSolidGeoVertex(vc, worldMat, cx, cy, z, argb, packedLight, norm, pos);
				emitSolidGeoVertex(vc, worldMat, x0, y0, z, argb, packedLight, norm, pos);
				emitSolidGeoVertex(vc, worldMat, x1, y1, z, argb, packedLight, norm, pos);
				emitSolidGeoVertex(vc, worldMat, x2, y2, z, argb, packedLight, norm, pos);
			} else {
				emitSolidGeoVertex(vc, worldMat, cx, cy, z, argb, packedLight, norm, pos);
				emitSolidGeoVertex(vc, worldMat, x2, y2, z, argb, packedLight, norm, pos);
				emitSolidGeoVertex(vc, worldMat, x1, y1, z, argb, packedLight, norm, pos);
				emitSolidGeoVertex(vc, worldMat, x0, y0, z, argb, packedLight, norm, pos);
			}
		}
	}

	private static void emitTubeOctFrustum(
		VertexConsumer vc,
		Matrix4f worldMat,
		Matrix3f normalMat,
		float cx,
		float cy,
		float zA,
		float rA,
		float zB,
		float rB,
		boolean extendsFrontNegZ,
		int argb,
		int packedLight,
		Vector3f pos,
		Vector3f norm
	) {
		float dz = Math.max(Math.abs(zB - zA), 1e-4f);
		float slopeZ = ((rA - rB) / dz) * (extendsFrontNegZ ? -1.0f : 1.0f);
		for (int i = 0; i < TUBE_OCT_SIDES; i++) {
			int next = (i + 1) & (TUBE_OCT_SIDES - 1);
			normalMat.transform(norm.set(TUBE_OCT_MID_COS[i], TUBE_OCT_MID_SIN[i], slopeZ));
			if (norm.lengthSquared() > 1e-8f) {
				norm.normalize();
			} else {
				norm.set(0.0f, 1.0f, 0.0f);
			}
			float ax0 = cx + rA * TUBE_OCT_COS[i];
			float ay0 = cy + rA * TUBE_OCT_SIN[i];
			float ax1 = cx + rA * TUBE_OCT_COS[next];
			float ay1 = cy + rA * TUBE_OCT_SIN[next];
			float bx0 = cx + rB * TUBE_OCT_COS[i];
			float by0 = cy + rB * TUBE_OCT_SIN[i];
			float bx1 = cx + rB * TUBE_OCT_COS[next];
			float by1 = cy + rB * TUBE_OCT_SIN[next];
			if (extendsFrontNegZ) {
				emitSolidGeoVertex(vc, worldMat, ax0, ay0, zA, argb, packedLight, norm, pos);
				emitSolidGeoVertex(vc, worldMat, ax1, ay1, zA, argb, packedLight, norm, pos);
				emitSolidGeoVertex(vc, worldMat, bx1, by1, zB, argb, packedLight, norm, pos);
				emitSolidGeoVertex(vc, worldMat, bx0, by0, zB, argb, packedLight, norm, pos);
			} else {
				emitSolidGeoVertex(vc, worldMat, ax0, ay0, zA, argb, packedLight, norm, pos);
				emitSolidGeoVertex(vc, worldMat, bx0, by0, zB, argb, packedLight, norm, pos);
				emitSolidGeoVertex(vc, worldMat, bx1, by1, zB, argb, packedLight, norm, pos);
				emitSolidGeoVertex(vc, worldMat, ax1, ay1, zA, argb, packedLight, norm, pos);
			}
		}
	}

	private static void emitSolidGeoVertex(
		VertexConsumer vc,
		Matrix4f worldMat,
		float gx,
		float gy,
		float gz,
		int argb,
		int packedLight,
		Vector3f norm,
		Vector3f pos
	) {
		worldMat.transformPosition(pos.set(gx, gy, gz));
		vc.addVertex(pos.x, pos.y, pos.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, packedLight, norm.x, norm.y, norm.z);
	}

	private static void submitHeatOverlays(
		PoseStack poseStack,
		OrderedSubmitNodeCollector translucentOrder,
		VehicleAssets va,
		Map<String, Matrix4f> bones,
		float[] prevHeat,
		float[] currHeat,
		float alpha,
		FirstPersonOpticRole opticRole,
		String rupturedBone,
		float rupturedSplitGeoZ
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
			float clampMinZ = (rupturedBone != null && rupturedBone.equals(heatBoneName))
				? rupturedSplitGeoZ
				: Float.NEGATIVE_INFINITY;
			translucentOrder.submitCustomGeometry(
				poseStack,
				barrelHeatQuads(),
				(pose, vc) -> emitExactSurfaceHeatBone(pose, vc, bone, boneHullMat, heat, clampMinZ)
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
			|| "turret_top".equals(boneName)
			|| "launcher_cradle".equals(boneName)
			|| "launcher_boom".equals(boneName)) {
			return true;
		}
		return hasAncestor(geo, boneName, "turret_shell")
			|| hasAncestor(geo, boneName, "gun_mantlet")
			|| hasAncestor(geo, boneName, "barrel")
			|| hasAncestor(geo, boneName, "launcher_cradle")
			|| hasAncestor(geo, boneName, "launcher_boom");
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
		float hLinear = Math.clamp((24.0f - geoMidY) / 22.0f, 0.0f, 1.0f);
		if (hLinear <= 0.001f) {
			return baseTintArgb;
		}
		float hFactor = (float) Math.sqrt(hLinear);
		int qx = (int) Math.floor(geoMidX * 0.22f);
		int qy = (int) Math.floor(geoMidY * 0.35f);
		int qz = (int) Math.floor(geoMidZ * 0.22f);
		int h = seedHash ^ (qx * 374761393) ^ (qy * 668265263) ^ (qz * 1442695041);
		h = (h ^ (h >>> 13)) * 1274126177;
		h = h ^ (h >>> 16);
		float hash01 = (h & 0xFFFF) / 65535.0f;
		float hashWeight = 0.42f + 0.58f * hash01;
		float dirtCurve = (float) Math.pow(Math.clamp(dirtLevel, 0.0f, 1.0f), 0.68);
		float patchBlend = Math.clamp(dirtCurve * hFactor * hashWeight * 0.90f, 0.0f, 0.90f);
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

	public static void setNvgActiveSupplier(BooleanSupplier supplier) {
		nvgActiveSupplier = Objects.requireNonNull(supplier, "supplier");
	}

	public static List<ArmorPlateDef> collectDepletedEraPlates(VehicleSpec spec, int eraDepletedMask) {
		if (spec == null || eraDepletedMask == 0) {
			return List.of();
		}
		List<ArmorPlateDef> depleted = new ArrayList<>(6);
		int eraIdx = 0;
		for (ArmorPlateDef plate : spec.armorPlates()) {
			if (plate.material() == ArmorMaterial.ERA && plate.eraCharges() > 0) {
				if (eraIdx < 32 && (eraDepletedMask & (1 << eraIdx)) != 0) {
					depleted.add(plate);
				}
				eraIdx++;
			}
		}
		return depleted;
	}

	public static boolean isQuadOnDepletedEra(
		String boneName,
		float midX,
		float midY,
		float midZ,
		List<ArmorPlateDef> depletedEraPlates
	) {
		if (boneName == null || depletedEraPlates == null || depletedEraPlates.isEmpty()) {
			return false;
		}
		for (ArmorPlateDef plate : depletedEraPlates) {
			if (!boneName.equals(plate.parentBone())) {
				continue;
			}
			float[] c = plate.center();
			float[] he = plate.halfExtents();
			if (Math.abs(midX - c[0]) <= he[0] + 0.8f
				&& Math.abs(midY - c[1]) <= he[1] + 0.9f
				&& Math.abs(midZ - c[2]) <= he[2] + 0.8f) {
				return true;
			}
		}
		return false;
	}

	/**
	 * Computes cooling 3D armor hit-decal core ARGB: incandescent orange (0..4s) -> dark ember red (4..10s)
	 * -> charred soot crater (>=10s), or bright scratched bare steel for ricochet gouges.
	 */
	public static int computeHitDecalColorArgb(ImpactKind kind, float ageSeconds, boolean flirActive) {
		float age = Float.isFinite(ageSeconds) && ageSeconds >= 0.0f ? ageSeconds : 0.0f;
		if (kind == ImpactKind.RICOCHET) {
			if (flirActive) {
				float cool = Math.clamp(age / 8.0f, 0.0f, 1.0f);
				return lerpArgb(0xFFE8E8E8, 0xFF8C8C8C, cool);
			}
			float cool = Math.clamp(age / 2.2f, 0.0f, 1.0f);
			return lerpArgb(0xFFFFD88A, 0xFFB8C4D0, cool);
		}
		if (flirActive) {
			float cool = Math.clamp(age / 15.0f, 0.0f, 1.0f);
			return lerpArgb(0xFFFAFAFA, 0xFF727272, cool);
		}
		if (age < 4.0f) {
			return lerpArgb(0xFFFFC038, 0xFFE84210, age / 4.0f);
		}
		if (age < 10.0f) {
			return lerpArgb(0xFFE84210, 0xFF28100C, (age - 4.0f) / 6.0f);
		}
		return 0xFF141212;
	}

	/**
	 * Builds 4 jagged splayed War Thunder "banana-peel" ruptured steel strips in barrel bone geo units.
	 */
	public static List<RupturedPetal> computeRupturedBarrelPetals(
		float muzzleX,
		float muzzleY,
		float splitZ,
		float muzzleZ
	) {
		float len = Math.max(8.0f, Math.abs(muzzleZ - splitZ));
		float baseR = 2.0f;
		float midR = 5.4f;
		float tipR = 8.4f;
		float midZ = splitZ - len * 0.48f;
		float tipZ = splitZ - len * 0.72f;
		float rootHalfW = 1.35f;
		float midHalfW = 1.15f;
		float tipHalfW = 0.55f;

		List<RupturedPetal> petals = new ArrayList<>(4);
		for (int i = 0; i < 4; i++) {
			double ang = Math.toRadians(45.0 + i * 90.0);
			float rx = (float) Math.cos(ang);
			float ry = (float) Math.sin(ang);
			float tx = -ry;
			float ty = rx;

			float rCx = muzzleX + rx * baseR;
			float rCy = muzzleY + ry * baseR;
			float mCx = muzzleX + rx * midR;
			float mCy = muzzleY + ry * midR;
			float tCx = muzzleX + rx * tipR;
			float tCy = muzzleY + ry * tipR;

			float[][] rootQuad = {
				{rCx - tx * rootHalfW, rCy - ty * rootHalfW, splitZ},
				{rCx + tx * rootHalfW, rCy + ty * rootHalfW, splitZ},
				{mCx + tx * midHalfW, mCy + ty * midHalfW, midZ},
				{mCx - tx * midHalfW, mCy - ty * midHalfW, midZ}
			};
			float[][] tipQuad = {
				{mCx - tx * midHalfW, mCy - ty * midHalfW, midZ},
				{mCx + tx * midHalfW, mCy + ty * midHalfW, midZ},
				{tCx + tx * tipHalfW, tCy + ty * tipHalfW, tipZ},
				{tCx - tx * tipHalfW, tCy - ty * tipHalfW, tipZ}
			};
			petals.add(new RupturedPetal(rootQuad, tipQuad));
		}
		return List.copyOf(petals);
	}

	public static TracerPalette resolveTracerPalette(ShellKind kind, float caliberMm) {
		if (caliberMm < 40.0f || kind == ShellKind.BULLET) {
			return new TracerPalette(0xFFFFFFFF, 0x58FFE89C, 0xEAFFC94A, 0x00FF7414);
		}
		if (kind == null) {
			return new TracerPalette(0xFFFFFFFF, 0x62FFE890, 0xEEFFC446, 0x00FF7014);
		}
		return switch (kind) {
			case APFSDS -> new TracerPalette(0xFFFFFFFF, 0x94FFE890, 0xF8FFC446, 0x00FF7014);
			case APHE -> new TracerPalette(0xFFFFF4D0, 0x8CFF9E32, 0xF8FF7828, 0x00D83008);
			case HEAT -> new TracerPalette(0xFFFFF2CC, 0x88FF8820, 0xF8FF5C18, 0x00D82408);
			case HE, GUIDED_ARTILLERY -> new TracerPalette(0xFFFFE8A8, 0x86FF7018, 0xF8FF4610, 0x00B81C06);
			case ROCKET, GUIDED_ROCKET -> new TracerPalette(0xFFFFF8D6, 0xAAFF9C30, 0xFCFF6A10, 0x00D83206);
			case SMOKE_SHELL -> new TracerPalette(0xFFF2F6FA, 0x64DCE4EC, 0xC8B8C4CE, 0x00788490);
			case BULLET -> new TracerPalette(0xFFFFFFFF, 0x58FFE89C, 0xEAFFC94A, 0x00FF7414);
		};
	}

	private static WeaponDef findMainCannon(VehicleSpec spec) {
		for (WeaponDef w : spec.weapons()) {
			if (w.role().hasBarrelRecoil()) {
				return w;
			}
		}
		return null;
	}

	private static Map<String, Matrix4f> applyLiveCabRadioPose(
		VehicleAssets va,
		Map<String, Matrix4f> hullBones,
		VehicleRadioVisual vr
	) {
		if (va == null || hullBones == null || vr == null) {
			return hullBones;
		}
		Matrix4f volMat = hullBones.get("radio_knob_vol");
		Matrix4f tuneMat = hullBones.get("radio_knob_tune");
		if (volMat == null && tuneMat == null) {
			return hullBones;
		}
		Map<String, Matrix4f> out = new HashMap<>(hullBones);
		if (volMat != null) {
			GeoBone b = va.geo().findBone("radio_knob_vol").orElse(null);
			if (b != null) {
				float[] p = b.pivot();
				float spinZ = (-135.0f + Math.clamp(vr.vol01(), 0.0f, 1.0f) * 270.0f) * (float) Math.PI / 180.0f;
				out.put("radio_knob_vol", new Matrix4f(volMat)
					.translate(p[0], p[1], p[2])
					.rotateZ(spinZ)
					.translate(-p[0], -p[1], -p[2]));
			}
		}
		if (tuneMat != null) {
			GeoBone b = va.geo().findBone("radio_knob_tune").orElse(null);
			if (b != null) {
				float[] p = b.pivot();
				float freqNorm = Math.clamp((vr.freqKhz() - 30_000) / 78_000.0f, 0.0f, 1.0f);
				float spinZ = freqNorm * (float) (Math.PI * 8.0);
				out.put("radio_knob_tune", new Matrix4f(tuneMat)
					.translate(p[0], p[1], p[2])
					.rotateZ(spinZ)
					.translate(-p[0], -p[1], -p[2]));
			}
		}
		return out;
	}

	private static Map<String, Matrix4f> applyLiveRcwsFirePose(
		VehicleAssets va,
		Map<String, Matrix4f> hullBones,
		VehicleClientEntity entity,
		long frameNs
	) {
		if (va == null || hullBones == null || entity == null || entity.isTurretDetached()) {
			return hullBones;
		}
		VehicleClientEntity.RcwsFireAnimPose anim = entity.sampleRcwsFireAnim(frameNs);
		if (!anim.isActive()) {
			return hullBones;
		}
		String mountBoneName = va.spec().turret().rcwsYawBone();
		String gunBoneName = va.spec().turret().rcwsPitchBone();
		if ((mountBoneName == null || !hullBones.containsKey(mountBoneName))
			&& (gunBoneName == null || !hullBones.containsKey(gunBoneName))) {
			return hullBones;
		}
		Map<String, Matrix4f> out = new HashMap<>(hullBones);
		Matrix4f oldMount = mountBoneName != null ? hullBones.get(mountBoneName) : null;
		Matrix4f newMount = null;
		Matrix4f invOldMount = null;
		if (oldMount != null) {
			GeoBone mountBone = va.geo().findBone(mountBoneName).orElse(null);
			if (mountBone != null) {
				float[] mp = mountBone.pivot();
				newMount = new Matrix4f(oldMount)
					.translate(mp[0], mp[1], mp[2])
					.rotateY(anim.mountYawTremorRad())
					.rotateX(anim.mountPitchTremorRad())
					.translate(-mp[0], -mp[1], -mp[2]);
				out.put(mountBoneName, newMount);
				if (Math.abs(oldMount.determinant()) > 1e-8f) {
					invOldMount = new Matrix4f(oldMount).invert();
				}
			}
		}
		Matrix4f oldGun = gunBoneName != null ? hullBones.get(gunBoneName) : null;
		if (oldGun != null) {
			GeoBone gunBone = va.geo().findBone(gunBoneName).orElse(null);
			if (gunBone != null) {
				float[] gp = gunBone.pivot();
				Matrix4f gunBase;
				if (newMount != null && invOldMount != null && hasAncestor(va.geo(), gunBoneName, mountBoneName)) {
					// Preserve exact rigid parent-child coupling so rcws_gun rides rcws_mount tremor with zero seam.
					gunBase = new Matrix4f(newMount).mul(new Matrix4f(invOldMount).mul(oldGun));
				} else {
					gunBase = new Matrix4f(oldGun);
				}
				gunBase.translate(gp[0], gp[1], gp[2])
					.rotateY(anim.yawShakeRad())
					.rotateX(anim.pitchKickRad())
					.rotateZ(anim.rollShakeRad())
					.translate(-gp[0], -gp[1], -gp[2] + anim.extraRecoilZU());
				out.put(gunBoneName, gunBase);
			}
		}
		return out;
	}

	private static void submitCabRadioLed(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		VehicleAssets va,
		Map<String, Matrix4f> hullBones,
		VehicleRadioVisual vr,
		int vehicleLight,
		boolean flirActive,
		FirstPersonOpticRole cullRole,
		long nowMs
	) {
		if (va == null || hullBones == null || shouldCullBoneForFirstPersonOptic(va.geo(), "radio_led", cullRole)) {
			return;
		}
		GeoBone ledBone = va.geo().findBone("radio_led").orElse(null);
		Matrix4f ledMat = hullBones.get("radio_led");
		if (ledBone == null || ledMat == null || ledBone.quads().isEmpty()) {
			return;
		}
		boolean powerOn = vr != null && vr.powerOn();
		CabRadioStyle style = va.spec().cabRadio() != null
			? va.spec().cabRadio().style()
			: CabRadioStyle.RU_ANALOG_AMBER;
		final Identifier tex;
		final int light;
		final int tint;
		if (powerOn && !flirActive) {
			Sector0ClientMod.decalAtlas().ensureUploaded();
			tex = Sector0ClientMod.decalAtlas().solidWhiteTextureId();
			light = LightCoordsUtil.FULL_BRIGHT;
			tint = EquipmentWorldRenderer.cabRadioLedArgb(true, style, vr.scanning(), nowMs);
		} else {
			tex = va.textureId();
			light = flirActive ? LightCoordsUtil.FULL_BRIGHT : vehicleLight;
			tint = flirActive ? 0xFFC0C0C0 : 0xFFFFFFFF;
		}
		final float unitsPerMeter = va.spec().unitsPerMeter();
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(tex),
			(pose, vc) -> {
				Matrix4f worldMat = new Matrix4f(pose.pose()).mul(ledMat);
				Matrix3f normalMat = new Matrix3f(pose.normal()).mul(new Matrix3f(ledMat)).scale(unitsPerMeter);
				emitQuads(vc, ledBone.quads(), worldMat, normalMat, light, tint, new Vector3f(), new Vector3f());
			}
		);
	}

	private static void emitRupturedBarrelPetals(
		PoseStack.Pose pose,
		VertexConsumer vc,
		Matrix4f barrelHullMat,
		List<RupturedPetal> petals,
		int packedLight,
		int outerArgb,
		int innerArgb
	) {
		Matrix4f worldMat = new Matrix4f(pose.pose()).mul(barrelHullMat);
		Vector3f p0 = new Vector3f();
		Vector3f p1 = new Vector3f();
		Vector3f p2 = new Vector3f();
		Vector3f p3 = new Vector3f();
		Vector3f e1 = new Vector3f();
		Vector3f e2 = new Vector3f();
		Vector3f n = new Vector3f();
		for (RupturedPetal petal : petals) {
			emitDoubleSidedGeoQuad(vc, worldMat, petal.rootQuad(), outerArgb, innerArgb, packedLight, p0, p1, p2, p3, e1, e2, n);
			emitDoubleSidedGeoQuad(vc, worldMat, petal.tipQuad(), outerArgb, innerArgb, packedLight, p0, p1, p2, p3, e1, e2, n);
		}
	}

	private static void emitDoubleSidedGeoQuad(
		VertexConsumer vc,
		Matrix4f worldMat,
		float[][] q,
		int frontArgb,
		int backArgb,
		int light,
		Vector3f p0, Vector3f p1, Vector3f p2, Vector3f p3,
		Vector3f e1, Vector3f e2, Vector3f n
	) {
		worldMat.transformPosition(p0.set(q[0][0], q[0][1], q[0][2]));
		worldMat.transformPosition(p1.set(q[1][0], q[1][1], q[1][2]));
		worldMat.transformPosition(p2.set(q[2][0], q[2][1], q[2][2]));
		worldMat.transformPosition(p3.set(q[3][0], q[3][1], q[3][2]));
		e1.set(p1).sub(p0);
		e2.set(p2).sub(p0);
		n.set(e1).cross(e2);
		if (n.lengthSquared() > 1e-8f) {
			n.normalize();
		} else {
			n.set(0.0f, 1.0f, 0.0f);
		}
		vc.addVertex(p0.x, p0.y, p0.z, frontArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, n.x, n.y, n.z);
		vc.addVertex(p1.x, p1.y, p1.z, frontArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, n.x, n.y, n.z);
		vc.addVertex(p2.x, p2.y, p2.z, frontArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, n.x, n.y, n.z);
		vc.addVertex(p3.x, p3.y, p3.z, frontArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, n.x, n.y, n.z);
		// Opposite face for crisp double-sided bent steel strips.
		vc.addVertex(p3.x, p3.y, p3.z, backArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, -n.x, -n.y, -n.z);
		vc.addVertex(p2.x, p2.y, p2.z, backArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, -n.x, -n.y, -n.z);
		vc.addVertex(p1.x, p1.y, p1.z, backArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, -n.x, -n.y, -n.z);
		vc.addVertex(p0.x, p0.y, p0.z, backArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, -n.x, -n.y, -n.z);
	}

	/**
	 * Projects a hull-local armor hit position outward along {@code hitNormalHullM} onto the outermost
	 * matching visible {@code .geo.json} face within the same rigid assembly (turret subtree or hull subtree),
	 * preventing hit decals from being buried behind sibling stowage boxes (e.g. bustle side sponsons) or thicker skirt slabs.
	 */
	public static float computeOutwardHullSurfaceSnapM(
		GeoModel geo,
		VehicleSpec spec,
		Map<String, Matrix4f> hullBones,
		String parentBone,
		Vector3f hitHullM,
		Vector3f hitNormalHullM
	) {
		if (geo == null || spec == null || hullBones == null || parentBone == null
			|| hitHullM == null || hitNormalHullM == null) {
			return 0.0f;
		}
		float nLen = hitNormalHullM.length();
		if (!Float.isFinite(nLen) || nLen < 1e-6f) {
			return 0.0f;
		}
		float nx = hitNormalHullM.x / nLen;
		float ny = hitNormalHullM.y / nLen;
		float nz = hitNormalHullM.z / nLen;
		String turretRoot = spec.turret().yawBone();
		boolean hitInTurret = isBoneInSubtree(geo, parentBone, turretRoot);

		Vector3f v0 = new Vector3f();
		Vector3f v1 = new Vector3f();
		Vector3f v2 = new Vector3f();
		Vector3f v3 = new Vector3f();
		Vector3f e1 = new Vector3f();
		Vector3f e2 = new Vector3f();
		Vector3f qn = new Vector3f();

		float bestPushM = 0.0f;
		for (GeoBone bone : geo.bones()) {
			String bn = bone.name();
			if (bn.contains("wheel") || bn.contains("idler") || bn.contains("sprocket") || bn.contains("track")) {
				continue;
			}
			if (isBoneInSubtree(geo, bn, turretRoot) != hitInTurret) {
				continue;
			}
			Matrix4f bm = hullBones.get(bn);
			if (bm == null) {
				continue;
			}
			for (BakedQuad q : bone.quads()) {
				// Never snap armor craters onto breakable decorative bars, antennas, smoke tubes, or louvers.
				if (q.decoBit() >= 0) {
					continue;
				}
				bm.transformPosition(v0.set(q.v0().x(), q.v0().y(), q.v0().z()));
				bm.transformPosition(v1.set(q.v1().x(), q.v1().y(), q.v1().z()));
				bm.transformPosition(v2.set(q.v2().x(), q.v2().y(), q.v2().z()));
				bm.transformPosition(v3.set(q.v3().x(), q.v3().y(), q.v3().z()));
				// Geometric face normal from transformed vertices (safe under negative-determinant X-mirror).
				e1.set(v1).sub(v0);
				e2.set(v2).sub(v0);
				qn.set(e1).cross(e2);
				float qnLen = qn.length();
				if (qnLen < 1e-7f) {
					continue;
				}
				// Check both signs of cross-product since X-mirror flips winding relative to q.normal.
				float align = Math.abs((qn.x * nx + qn.y * ny + qn.z * nz) / qnLen);
				if (align < 0.45f) {
					continue;
				}
				float minX = Math.min(Math.min(v0.x, v1.x), Math.min(v2.x, v3.x));
				float maxX = Math.max(Math.max(v0.x, v1.x), Math.max(v2.x, v3.x));
				float minY = Math.min(Math.min(v0.y, v1.y), Math.min(v2.y, v3.y));
				float maxY = Math.max(Math.max(v0.y, v1.y), Math.max(v2.y, v3.y));
				float minZ = Math.min(Math.min(v0.z, v1.z), Math.min(v2.z, v3.z));
				float maxZ = Math.max(Math.max(v0.z, v1.z), Math.max(v2.z, v3.z));
				float midX = 0.5f * (minX + maxX);
				float midY = 0.5f * (minY + maxY);
				float midZ = 0.5f * (minZ + maxZ);
				float pushM = (midX - hitHullM.x) * nx + (midY - hitHullM.y) * ny + (midZ - hitHullM.z) * nz;
				if (pushM <= bestPushM || pushM > 0.35f) {
					continue;
				}
				float projX = hitHullM.x + nx * pushM;
				float projY = hitHullM.y + ny * pushM;
				float projZ = hitHullM.z + nz * pushM;
				float margin = 0.06f;
				if (projX >= minX - margin && projX <= maxX + margin
					&& projY >= minY - margin && projY <= maxY + margin
					&& projZ >= minZ - margin && projZ <= maxZ + margin) {
					bestPushM = pushM;
				}
			}
		}
		return bestPushM;
	}

	/**
	 * Result of projecting a vehicle hit decal strictly onto a real visible {@code .geo.json} armor quad.
	 * Prevents holes/craters from hovering in empty air outside tapered visual cheeks or overhangs.
	 */
	public record ProjectedDecalSurface(
		Vector3f center,
		Vector3f normal,
		Vector3f faceU,
		Vector3f faceV,
		float maxHalfU,
		float maxHalfV,
		boolean allowRotate,
		float plateHalfU,
		float plateHalfV
	) {
	}

	public static ProjectedDecalSurface projectDecalOntoVisualFace(
		GeoModel geo,
		VehicleSpec spec,
		Map<String, Matrix4f> hullBones,
		String parentBone,
		Vector3f hitHullM,
		Vector3f hitNormalHullM,
		float desiredHalfU,
		float desiredHalfV
	) {
		if (geo == null || spec == null || hullBones == null || parentBone == null
			|| hitHullM == null || hitNormalHullM == null) {
			return null;
		}
		float nLen = hitNormalHullM.length();
		if (!Float.isFinite(nLen) || nLen < 1e-6f) {
			return null;
		}
		float nx = hitNormalHullM.x / nLen;
		float ny = hitNormalHullM.y / nLen;
		float nz = hitNormalHullM.z / nLen;
		String turretRoot = spec.turret().yawBone();
		boolean hitInTurret = isBoneInSubtree(geo, parentBone, turretRoot);

		Vector3f v0 = new Vector3f();
		Vector3f v1 = new Vector3f();
		Vector3f v2 = new Vector3f();
		Vector3f v3 = new Vector3f();
		Vector3f e1 = new Vector3f();
		Vector3f e2 = new Vector3f();
		Vector3f qn = new Vector3f();
		Vector3f uAxis = new Vector3f();
		Vector3f vAxis = new Vector3f();

		ProjectedDecalSurface best = null;
		float bestScore = Float.NEGATIVE_INFINITY;

		for (GeoBone bone : geo.bones()) {
			String bn = bone.name();
			String lower = bn.toLowerCase(Locale.ROOT);
			if (lower.contains("wheel") || lower.contains("idler") || lower.contains("sprocket")
				|| lower.contains("track") || lower.contains("rack") || lower.contains("smoke_")) {
				continue;
			}
			if (isBoneInSubtree(geo, bn, turretRoot) != hitInTurret) {
				continue;
			}
			Matrix4f bm = hullBones.get(bn);
			if (bm == null) {
				continue;
			}
			for (BakedQuad q : bone.quads()) {
				// Never snap armor craters onto breakable decorative bars, antennas, smoke tubes, or louvers.
				if (q.decoBit() >= 0) {
					continue;
				}
				bm.transformPosition(v0.set(q.v0().x(), q.v0().y(), q.v0().z()));
				bm.transformPosition(v1.set(q.v1().x(), q.v1().y(), q.v1().z()));
				bm.transformPosition(v2.set(q.v2().x(), q.v2().y(), q.v2().z()));
				bm.transformPosition(v3.set(q.v3().x(), q.v3().y(), q.v3().z()));

				e1.set(v1).sub(v0);
				e2.set(v2).sub(v0);
				qn.set(e1).cross(e2);
				float qnLen = qn.length();
				if (qnLen < 1e-7f) {
					continue;
				}
				qn.div(qnLen);
				float dotN = qn.x * nx + qn.y * ny + qn.z * nz;
				if (dotN < 0.0f) {
					qn.negate();
					dotN = -dotN;
				}
				if (dotN < 0.40f) {
					continue;
				}

				float e1Len = e1.length();
				if (e1Len < 1e-5f) {
					continue;
				}
				uAxis.set(e1).div(e1Len);
				vAxis.set(qn).cross(uAxis).normalize();

				float u0 = 0.0f;
				float u1 = (v1.x - v0.x) * uAxis.x + (v1.y - v0.y) * uAxis.y + (v1.z - v0.z) * uAxis.z;
				float u2 = (v2.x - v0.x) * uAxis.x + (v2.y - v0.y) * uAxis.y + (v2.z - v0.z) * uAxis.z;
				float u3 = (v3.x - v0.x) * uAxis.x + (v3.y - v0.y) * uAxis.y + (v3.z - v0.z) * uAxis.z;
				float v0c = 0.0f;
				float v1c = (v1.x - v0.x) * vAxis.x + (v1.y - v0.y) * vAxis.y + (v1.z - v0.z) * vAxis.z;
				float v2c = (v2.x - v0.x) * vAxis.x + (v2.y - v0.y) * vAxis.y + (v2.z - v0.z) * vAxis.z;
				float v3c = (v3.x - v0.x) * vAxis.x + (v3.y - v0.y) * vAxis.y + (v3.z - v0.z) * vAxis.z;

				float minU = Math.min(Math.min(u0, u1), Math.min(u2, u3));
				float maxU = Math.max(Math.max(u0, u1), Math.max(u2, u3));
				float minV = Math.min(Math.min(v0c, v1c), Math.min(v2c, v3c));
				float maxV = Math.max(Math.max(v0c, v1c), Math.max(v2c, v3c));
				float spanU = maxU - minU;
				float spanV = maxV - minV;
				// Reject tiny trim strips / bolts / railings so large penetration holes never float off thin bars.
				if (spanU < 0.14f || spanV < 0.14f) {
					continue;
				}

				float dx = hitHullM.x - v0.x;
				float dy = hitHullM.y - v0.y;
				float dz = hitHullM.z - v0.z;
				// Positive pushM means the visual face sits outward (in front of armor plate) along hitNormal.
				float pushM = -(dx * qn.x + dy * qn.y + dz * qn.z);
				if (pushM < -0.38f || pushM > 0.38f) {
					continue;
				}

				float pu = dx * uAxis.x + dy * uAxis.y + dz * uAxis.z;
				float pv = dx * vAxis.x + dy * vAxis.y + dz * vAxis.z;
				float outU = pu < minU ? (minU - pu) : (pu > maxU ? (pu - maxU) : 0.0f);
				float outV = pv < minV ? (minV - pv) : (pv > maxV ? (pv - maxV) : 0.0f);
				float outDist = (float) Math.hypot(outU, outV);
				if (outDist > 0.16f) {
					continue;
				}

				// Prefer strictly-covering outermost real steel faces; lightly penalize out-of-bounds snap distance.
				float score = (outDist <= 0.02f ? 2.0f : 0.0f)
					+ pushM * 2.5f
					+ dotN * 0.8f
					- outDist * 9.0f
					- Math.abs(pushM) * 0.5f;
				if (score > bestScore) {
					bestScore = score;
					float fitHalfU = Math.min(desiredHalfU, spanU * 0.49f);
					float fitHalfV = Math.min(desiredHalfV, spanV * 0.49f);
					boolean allowRot = spanU >= fitHalfU * 2.85f && spanV >= fitHalfV * 2.85f;
					float padU = allowRot ? fitHalfU * 1.42f : fitHalfU;
					float padV = allowRot ? fitHalfV * 1.42f : fitHalfV;
					float clampedU = Math.clamp(pu, minU + padU, maxU - padU);
					float clampedV = Math.clamp(pv, minV + padV, maxV - padV);
					float availHalfU = Math.max(0.0f, Math.min(clampedU - minU, maxU - clampedU));
					float availHalfV = Math.max(0.0f, Math.min(clampedV - minV, maxV - clampedV));
					Vector3f projCenter = new Vector3f(v0)
						.fma(clampedU, uAxis)
						.fma(clampedV, vAxis);
					best = new ProjectedDecalSurface(
						projCenter,
						new Vector3f(qn),
						new Vector3f(uAxis),
						new Vector3f(vAxis),
						fitHalfU,
						fitHalfV,
						allowRot,
						availHalfU,
						availHalfV
					);
				}
			}
		}
		return best;
	}

	private static boolean isBoneInSubtree(GeoModel geo, String boneName, String ancestorName) {
		if (boneName == null || ancestorName == null) {
			return false;
		}
		String cur = boneName;
		int maxDepth = geo.bones().size();
		for (int depth = 0; cur != null && depth < maxDepth; depth++) {
			if (ancestorName.equals(cur)) {
				return true;
			}
			cur = geo.findBone(cur).map(GeoBone::parent).orElse(null);
		}
		return false;
	}

	public static float computeProjectedDecalAngleRad(
		Vector3f hullLocalDir,
		Vector3f faceU,
		Vector3f faceV,
		float fallbackAngleRad
	) {
		float safeFallback = Float.isFinite(fallbackAngleRad) ? fallbackAngleRad : 0.0f;
		if (hullLocalDir == null || faceU == null || faceV == null) {
			return safeFallback;
		}
		if (!Float.isFinite(hullLocalDir.x) || !Float.isFinite(hullLocalDir.y) || !Float.isFinite(hullLocalDir.z)
			|| !Float.isFinite(faceU.x) || !Float.isFinite(faceU.y) || !Float.isFinite(faceU.z)
			|| !Float.isFinite(faceV.x) || !Float.isFinite(faceV.y) || !Float.isFinite(faceV.z)) {
			return safeFallback;
		}
		float du = hullLocalDir.dot(faceU);
		float dv = hullLocalDir.dot(faceV);
		float lenSq = du * du + dv * dv;
		if (!Float.isFinite(lenSq) || lenSq < 1e-6f) {
			return safeFallback;
		}
		float ang = (float) Math.atan2(dv, du);
		return Float.isFinite(ang) ? ang : safeFallback;
	}

	public static float[] clampRotatedDecalHalfExtents(
		float halfU,
		float halfV,
		float angleRad,
		float maxHalfU,
		float maxHalfV
	) {
		float hu = (Float.isFinite(halfU) && halfU > 0.0f) ? halfU : 0.0f;
		float hv = (Float.isFinite(halfV) && halfV > 0.0f) ? halfV : 0.0f;
		float maxU = (Float.isFinite(maxHalfU) && maxHalfU > 0.0f) ? maxHalfU : hu;
		float maxV = (Float.isFinite(maxHalfV) && maxHalfV > 0.0f) ? maxHalfV : hv;
		float ang = Float.isFinite(angleRad) ? angleRad : 0.0f;
		float c = Math.abs((float) Math.cos(ang));
		float s = Math.abs((float) Math.sin(ang));
		float boxU = c * hu + s * hv;
		float boxV = s * hu + c * hv;
		float scale = 1.0f;
		if (boxU > maxU && boxU > 1e-6f) {
			scale = Math.min(scale, maxU / boxU);
		}
		if (boxV > maxV && boxV > 1e-6f) {
			scale = Math.min(scale, maxV / boxV);
		}
		return new float[] {hu * scale, hv * scale};
	}

	/**
	 * Clamps a forward scrape nudge along rotated {@code +U} so the shifted quad stays strictly inside plate clearance.
	 */
	public static float computeSafeForwardNudge(
		float halfU,
		float halfV,
		float angleRad,
		float maxHalfU,
		float maxHalfV,
		float fraction
	) {
		if (!Float.isFinite(halfU) || halfU <= 0.0f || !Float.isFinite(fraction) || fraction <= 0.0f) {
			return 0.0f;
		}
		float desired = halfU * fraction;
		float ang = Float.isFinite(angleRad) ? angleRad : 0.0f;
		float c = Math.abs((float) Math.cos(ang));
		float s = Math.abs((float) Math.sin(ang));
		float hv = (Float.isFinite(halfV) && halfV > 0.0f) ? halfV : 0.0f;
		float boxU = c * halfU + s * hv;
		float boxV = s * halfU + c * hv;
		float slackU = (Float.isFinite(maxHalfU) ? maxHalfU : boxU) - boxU;
		float slackV = (Float.isFinite(maxHalfV) ? maxHalfV : boxV) - boxV;
		if (slackU <= 0.0f || slackV <= 0.0f) {
			return 0.0f;
		}
		float limit = desired;
		if (c > 1e-4f) {
			limit = Math.min(limit, slackU / c);
		}
		if (s > 1e-4f) {
			limit = Math.min(limit, slackV / s);
		}
		return Math.max(0.0f, limit);
	}

	public static int computeArmorDecalVariant(float[] localPos) {
		if (localPos == null || localPos.length < 3) {
			return 0;
		}
		int ix = Float.isFinite(localPos[0]) ? Math.round(localPos[0] * 100.0f) : 0;
		int iy = Float.isFinite(localPos[1]) ? Math.round(localPos[1] * 100.0f) : 0;
		int iz = Float.isFinite(localPos[2]) ? Math.round(localPos[2] * 100.0f) : 0;
		int h = ix * 374761393 + iy * 668265263 + iz * 1442695041;
		h = (h ^ (h >>> 13)) * 1274126177;
		return Math.floorMod(h ^ (h >>> 16), 3);
	}

	private static void submitVehicleHitDecals(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		OrderedSubmitNodeCollector translucentOrder,
		GeoModel geo,
		VehicleSpec spec,
		Map<String, Matrix4f> hullBones,
		List<TimedHitDecal> decals,
		long frameNs,
		int vehicleLight,
		boolean flirActive,
		FirstPersonOpticRole cullRole
	) {
		var decalAtlas = Sector0ClientMod.decalAtlas();
		decalAtlas.ensureUploaded();

		// 1) Pixel-art textured armor breach holes, blast craters, and ricochet gouges (feathered soot + pitch-black core).
		translucentOrder.submitCustomGeometry(
			poseStack,
			RenderTypes.entityTranslucent(decalAtlas.armorDamageAtlasTextureId()),
			(pose, vc) -> {
				Matrix4f basePose = pose.pose();
				Matrix3f baseNorm = pose.normal();
				Vector3f center = new Vector3f();
				Vector3f normal = new Vector3f();
				Vector3f hullDir = new Vector3f();
				Vector3f worldNorm = new Vector3f();
				Vector3f t1 = new Vector3f();
				Vector3f t2 = new Vector3f();
				Vector3f rt1 = new Vector3f();
				Vector3f rt2 = new Vector3f();
				Vector3f v = new Vector3f();
				for (TimedHitDecal td : decals) {
					VehicleHitDecal d = td.decal();
					if (shouldCullBoneForFirstPersonOptic(geo, d.parentBone(), cullRole)) {
						continue;
					}
					Matrix4f bm = hullBones.get(d.parentBone());
					if (bm == null) {
						continue;
					}
					float[] lp = d.localPos();
					float[] ln = d.localNormal();
					bm.transformPosition(center.set(lp));
					bm.transformDirection(normal.set(ln));
					if (normal.lengthSquared() < 1e-8f) {
						normal.set(0.0f, 1.0f, 0.0f);
					} else {
						normal.normalize();
					}
					float baseR = Math.clamp(d.caliberMm() * 0.0036f, 0.14f, 0.48f);
					boolean ricochet = d.kind() == ImpactKind.RICOCHET;
					boolean nonPen = d.kind() == ImpactKind.NON_PENETRATION;
					float desiredHalfU = ricochet ? baseR * 1.40f : (nonPen ? baseR * 1.08f : baseR);
					float desiredHalfV = ricochet ? baseR * 0.56f : (nonPen ? baseR * 1.08f : baseR);
					ProjectedDecalSurface proj = projectDecalOntoVisualFace(
						geo, spec, hullBones, d.parentBone(), center, normal, desiredHalfU, desiredHalfV
					);
					if (proj == null) {
						continue;
					}
					center.set(proj.center());
					normal.set(proj.normal());
					baseNorm.transform(worldNorm.set(normal)).normalize();
					t1.set(proj.faceU());
					t2.set(proj.faceV());
					int variant = computeArmorDecalVariant(lp);
					float[] uv = com.sector0.client.vfx.DecalTextureAtlas.armorDecalUvBounds(
						d.shellStyle(), d.kind(), variant
					);
					float rotAng;
					if (ricochet) {
						bm.transformDirection(hullDir.set(d.localDir()));
						if (hullDir.lengthSquared() > 1e-12f) {
							hullDir.normalize();
						}
						rotAng = computeProjectedDecalAngleRad(hullDir, t1, t2, decalAngleRad(lp, true));
					} else {
						rotAng = decalAngleRad(lp, false);
					}
					float[] clamped = clampRotatedDecalHalfExtents(
						desiredHalfU, desiredHalfV, rotAng, proj.plateHalfU(), proj.plateHalfV()
					);
					float halfU = clamped[0];
					float halfV = clamped[1];
					rotateDecalBasis(t1, t2, rotAng, rt1, rt2);
					if (ricochet && proj.allowRotate()) {
						float nudge = computeSafeForwardNudge(halfU, halfV, rotAng, proj.plateHalfU(), proj.plateHalfV(), 0.15f);
						if (nudge > 1e-4f) {
							center.fma(nudge, rt1);
						}
					}
					int tint = flirActive ? 0xFFEAEAEA : 0xFFFFFFFF;
					int light = flirActive ? LightCoordsUtil.FULL_BRIGHT : vehicleLight;
					emitTexturedDecalPatch(vc, basePose, center, normal, worldNorm, rt1, rt2, 0.016f, halfU, halfV, uv, tint, light, v);
				}
			}
		);

		// 2) Raised 3D torn-steel rim shards around heavy (>=40 mm) penetration holes for oblique depth.
		boolean anyHeavyPen = false;
		for (TimedHitDecal td : decals) {
			VehicleHitDecal d = td.decal();
			if (d.caliberMm() >= 40.0f && d.kind() != ImpactKind.RICOCHET && d.kind() != ImpactKind.NON_PENETRATION
				&& d.shellStyle() != VehicleHitDecal.SHELL_STYLE_HE_BLAST) {
				anyHeavyPen = true;
				break;
			}
		}
		if (anyHeavyPen) {
			collector.submitCustomGeometry(
				poseStack,
				RenderTypes.entityCutoutCull(decalAtlas.solidWhiteTextureId()),
				(pose, vc) -> {
					Matrix4f basePose = pose.pose();
					Vector3f center = new Vector3f();
					Vector3f normal = new Vector3f();
					Vector3f t1 = new Vector3f();
					Vector3f t2 = new Vector3f();
					Vector3f p0 = new Vector3f();
					Vector3f p1 = new Vector3f();
					Vector3f p2 = new Vector3f();
					Vector3f p3 = new Vector3f();
					Vector3f en = new Vector3f();
					for (TimedHitDecal td : decals) {
						VehicleHitDecal d = td.decal();
						if (d.caliberMm() < 40.0f || d.kind() == ImpactKind.RICOCHET || d.kind() == ImpactKind.NON_PENETRATION
							|| d.shellStyle() == VehicleHitDecal.SHELL_STYLE_HE_BLAST
							|| shouldCullBoneForFirstPersonOptic(geo, d.parentBone(), cullRole)) {
							continue;
						}
						Matrix4f bm = hullBones.get(d.parentBone());
						if (bm == null) {
							continue;
						}
						float[] lp = d.localPos();
						float[] ln = d.localNormal();
						bm.transformPosition(center.set(lp));
						bm.transformDirection(normal.set(ln));
						if (normal.lengthSquared() < 1e-8f) {
							normal.set(0.0f, 1.0f, 0.0f);
						} else {
							normal.normalize();
						}
						float baseR = Math.clamp(d.caliberMm() * 0.0036f, 0.14f, 0.48f);
						ProjectedDecalSurface proj = projectDecalOntoVisualFace(
							geo, spec, hullBones, d.parentBone(), center, normal, baseR, baseR
						);
						if (proj == null) {
							continue;
						}
						center.set(proj.center());
						normal.set(proj.normal());
						t1.set(proj.faceU());
						t2.set(proj.faceV());
						float age = td.ageSeconds(frameNs);
						float holeR = Math.min(Math.clamp(d.caliberMm() * 0.00115f, 0.055f, 0.145f), Math.min(proj.maxHalfU(), proj.maxHalfV()) * 0.55f);
						float baseAng = decalAngleRad(lp, false);
						int outerCol = flirActive ? 0xFFD8D8D8 : (age < 6.0f ? 0xFF4A2A1E : 0xFF2A2826);
						int innerCol = flirActive ? 0xFFFFFFFF : (age < 4.0f ? 0xFFC85420 : 0xFF70767E);
						int light = (age < 6.0f || flirActive) ? LightCoordsUtil.FULL_BRIGHT : vehicleLight;
						emitPenHoleRimShards(vc, basePose, pose.normal(), center, normal, t1, t2, holeR, baseAng, outerCol, innerCol, light, p0, p1, p2, p3, en);
					}
				}
			);
		}

		// 3) Depth-tested additive incandescent molten rim (0..10 s) and heavy (>=40 mm) ricochet friction scrape (0..3 s).
		boolean anyHot = false;
		for (TimedHitDecal td : decals) {
			VehicleHitDecal d = td.decal();
			float age = td.ageSeconds(frameNs);
			boolean hotRicochet = d.kind() == ImpactKind.RICOCHET && d.caliberMm() >= 40.0f && age < 3.0f;
			boolean hotRim = d.kind() != ImpactKind.RICOCHET && age < 10.0f;
			if (hotRicochet || hotRim) {
				anyHot = true;
				break;
			}
		}
		if (anyHot) {
			translucentOrder.submitCustomGeometry(poseStack, RenderTypes.eyes(decalAtlas.armorDamageAtlasTextureId()), (pose, vc) -> {
				Matrix4f basePose = pose.pose();
				Matrix3f baseNorm = pose.normal();
				Vector3f center = new Vector3f();
				Vector3f normal = new Vector3f();
				Vector3f hullDir = new Vector3f();
				Vector3f worldNorm = new Vector3f();
				Vector3f t1 = new Vector3f();
				Vector3f t2 = new Vector3f();
				Vector3f rt1 = new Vector3f();
				Vector3f rt2 = new Vector3f();
				Vector3f v = new Vector3f();
				for (TimedHitDecal td : decals) {
					VehicleHitDecal d = td.decal();
					if (shouldCullBoneForFirstPersonOptic(geo, d.parentBone(), cullRole)) {
						continue;
					}
					boolean ricochet = d.kind() == ImpactKind.RICOCHET;
					float age = td.ageSeconds(frameNs);
					if (ricochet) {
						if (d.caliberMm() < 40.0f || age >= 3.0f) {
							continue;
						}
					} else if (age >= 10.0f) {
						continue;
					}
					Matrix4f bm = hullBones.get(d.parentBone());
					if (bm == null) {
						continue;
					}
					float[] lp = d.localPos();
					float[] ln = d.localNormal();
					bm.transformPosition(center.set(lp));
					bm.transformDirection(normal.set(ln));
					if (normal.lengthSquared() < 1e-8f) {
						normal.set(0.0f, 1.0f, 0.0f);
					} else {
						normal.normalize();
					}
					float baseR = Math.clamp(d.caliberMm() * 0.0036f, 0.14f, 0.48f);
					boolean nonPen = d.kind() == ImpactKind.NON_PENETRATION;
					float desiredHalfU = ricochet ? baseR * 1.40f : (nonPen ? baseR * 1.08f : baseR);
					float desiredHalfV = ricochet ? baseR * 0.56f : (nonPen ? baseR * 1.08f : baseR);
					ProjectedDecalSurface proj = projectDecalOntoVisualFace(
						geo, spec, hullBones, d.parentBone(), center, normal, desiredHalfU, desiredHalfV
					);
					if (proj == null) {
						continue;
					}
					center.set(proj.center());
					normal.set(proj.normal());
					baseNorm.transform(worldNorm.set(normal)).normalize();
					t1.set(proj.faceU());
					t2.set(proj.faceV());
					float rotAng;
					if (ricochet) {
						bm.transformDirection(hullDir.set(d.localDir()));
						if (hullDir.lengthSquared() > 1e-12f) {
							hullDir.normalize();
						}
						rotAng = computeProjectedDecalAngleRad(hullDir, t1, t2, decalAngleRad(lp, true));
					} else {
						rotAng = decalAngleRad(lp, false);
					}
					float[] clamped = clampRotatedDecalHalfExtents(
						desiredHalfU, desiredHalfV, rotAng, proj.plateHalfU(), proj.plateHalfV()
					);
					rotateDecalBasis(t1, t2, rotAng, rt1, rt2);
					if (ricochet && proj.allowRotate()) {
						float nudge = computeSafeForwardNudge(clamped[0], clamped[1], rotAng, proj.plateHalfU(), proj.plateHalfV(), 0.15f);
						if (nudge > 1e-4f) {
							center.fma(nudge, rt1);
						}
					}
					float[] hotUv = com.sector0.client.vfx.DecalTextureAtlas.armorHotRimUvBounds(
						d.shellStyle(), d.kind()
					);
					int glowCol;
					if (ricochet) {
						float u = Math.clamp(1.0f - age / 3.0f, 0.0f, 1.0f);
						float heat = u * u;
						glowCol = scaleRgbAndAlpha(flirActive ? 0xFFFFFFFF : 0xFFFF9832, heat * 0.90f);
					} else {
						float heat = Math.clamp(1.0f - age / 10.0f, 0.0f, 1.0f);
						glowCol = scaleRgbAndAlpha(computeHitDecalColorArgb(d.kind(), age, flirActive), heat * 0.95f);
					}
					emitTexturedDecalPatch(vc, basePose, center, normal, worldNorm, rt1, rt2, 0.020f, clamped[0], clamped[1], hotUv, glowCol, LightCoordsUtil.FULL_BRIGHT, v);
				}
			});
		}
	}

	private static void submitIrSpotlightNvgGlare(
		PoseStack poseStack,
		OrderedSubmitNodeCollector translucentOrder,
		VehicleSpec spec,
		Map<String, Matrix4f> hullBones,
		FirstPersonOpticRole cullRole
	) {
		String boneName = spec.turret().pitchBone();
		float[] geoPos = {10.0f, 36.0f, -26.0f};
		for (OpticDef o : spec.optics()) {
			if (o.hasIrSpotlight()) {
				boneName = o.parentBone();
				geoPos = o.pos();
				break;
			}
		}
		if (cullRole != FirstPersonOpticRole.NONE) {
			return;
		}
		Matrix4f bm = hullBones.get(boneName);
		if (bm == null) {
			return;
		}
		Vector3f origin = bm.transformPosition(new Vector3f(geoPos[0], geoPos[1], geoPos[2]));
		Vector3f fwd = bm.transformDirection(new Vector3f(0.0f, 0.0f, -1.0f)).normalize();
		Vector3f right = new Vector3f();
		Vector3f up = new Vector3f();
		buildTangentBasis(fwd, right, up);
		translucentOrder.submitCustomGeometry(poseStack, additiveNoDepthQuads(), (pose, vc) -> {
			Matrix4f mat = pose.pose();
			emitFlareDiamond(mat, vc, origin.x, origin.y, origin.z, right, up, 0.65f, 0.65f, 0xFFCCFFE0, 0x0024FF68);
			emitTaperedTube(
				mat, vc,
				origin.x, origin.y, origin.z,
				origin.x + fwd.x * 16.0f, origin.y + fwd.y * 16.0f, origin.z + fwd.z * 16.0f,
				right, up, 1.8f, 0.16f, 0x0018FF50, 0x5570FF98
			);
		});
	}

	private static void buildTangentBasis(Vector3f normal, Vector3f t1, Vector3f t2) {
		Vector3f ref = Math.abs(normal.y) > 0.9f ? new Vector3f(1.0f, 0.0f, 0.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		t1.set(normal).cross(ref).normalize();
		t2.set(normal).cross(t1).normalize();
	}

	private static void rotateDecalBasis(Vector3f t1, Vector3f t2, float angleRad, Vector3f out1, Vector3f out2) {
		float c = (float) Math.cos(angleRad);
		float s = (float) Math.sin(angleRad);
		out1.set(t1.x * c + t2.x * s, t1.y * c + t2.y * s, t1.z * c + t2.z * s);
		out2.set(-t1.x * s + t2.x * c, -t1.y * s + t2.y * c, -t1.z * s + t2.z * c);
	}

	private static float decalAngleRad(float[] localPos, boolean ricochet) {
		int h = Float.floatToIntBits(localPos[0]) * 31
			+ Float.floatToIntBits(localPos[1]) * 131
			+ Float.floatToIntBits(localPos[2]) * 977;
		float u = ((h >>> 16) & 0xFF) / 255.0f;
		return ricochet ? (u - 0.5f) * 0.45f : u * (float) (Math.PI * 2.0);
	}

	private static void emitTexturedDecalPatch(
		VertexConsumer vc,
		Matrix4f mat,
		Vector3f center,
		Vector3f normal,
		Vector3f worldNorm,
		Vector3f t1,
		Vector3f t2,
		float offsetM,
		float hu,
		float hv,
		float[] uv,
		int argb,
		int light,
		Vector3f tmp
	) {
		float cx = center.x + normal.x * offsetM;
		float cy = center.y + normal.y * offsetM;
		float cz = center.z + normal.z * offsetM;
		float[] sx = {-1f, 1f, 1f, -1f};
		float[] sy = {-1f, -1f, 1f, 1f};
		float[] us = {uv[0], uv[2], uv[2], uv[0]};
		float[] vs = {uv[3], uv[3], uv[1], uv[1]};
		for (int i = 0; i < 4; i++) {
			tmp.set(
				cx + t1.x * sx[i] * hu + t2.x * sy[i] * hv,
				cy + t1.y * sx[i] * hu + t2.y * sy[i] * hv,
				cz + t1.z * sx[i] * hu + t2.z * sy[i] * hv
			);
			mat.transformPosition(tmp);
			vc.addVertex(tmp.x, tmp.y, tmp.z, argb, us[i], vs[i], OverlayTexture.NO_OVERLAY, light, worldNorm.x, worldNorm.y, worldNorm.z);
		}
		for (int i = 3; i >= 0; i--) {
			tmp.set(
				cx + t1.x * sx[i] * hu + t2.x * sy[i] * hv,
				cy + t1.y * sx[i] * hu + t2.y * sy[i] * hv,
				cz + t1.z * sx[i] * hu + t2.z * sy[i] * hv
			);
			mat.transformPosition(tmp);
			vc.addVertex(tmp.x, tmp.y, tmp.z, argb, us[i], vs[i], OverlayTexture.NO_OVERLAY, light, -worldNorm.x, -worldNorm.y, -worldNorm.z);
		}
	}

	private static void emitPenHoleRimShards(
		VertexConsumer vc,
		Matrix4f mat,
		Matrix3f normMat,
		Vector3f center,
		Vector3f normal,
		Vector3f t1,
		Vector3f t2,
		float holeR,
		float baseAng,
		int outerCol,
		int innerCol,
		int light,
		Vector3f p0,
		Vector3f p1,
		Vector3f p2,
		Vector3f p3,
		Vector3f en
	) {
		float baseOff = 0.015f;
		float tipOff = 0.044f;
		for (int i = 0; i < 4; i++) {
			float a = baseAng + i * (float) (Math.PI * 0.5) + 0.35f;
			float halfSpan = 0.42f;
			float c0 = (float) Math.cos(a - halfSpan);
			float s0 = (float) Math.sin(a - halfSpan);
			float c1 = (float) Math.cos(a + halfSpan);
			float s1 = (float) Math.sin(a + halfSpan);
			float cm = (float) Math.cos(a);
			float sm = (float) Math.sin(a);
			float rTip = holeR * 1.48f;
			p0.set(center.x + (t1.x * c0 + t2.x * s0) * holeR + normal.x * baseOff,
				center.y + (t1.y * c0 + t2.y * s0) * holeR + normal.y * baseOff,
				center.z + (t1.z * c0 + t2.z * s0) * holeR + normal.z * baseOff);
			p1.set(center.x + (t1.x * c1 + t2.x * s1) * holeR + normal.x * baseOff,
				center.y + (t1.y * c1 + t2.y * s1) * holeR + normal.y * baseOff,
				center.z + (t1.z * c1 + t2.z * s1) * holeR + normal.z * baseOff);
			p2.set(center.x + (t1.x * (cm * rTip + (c1 - cm) * holeR * 0.35f) + t2.x * (sm * rTip + (s1 - sm) * holeR * 0.35f)) + normal.x * tipOff,
				center.y + (t1.y * (cm * rTip + (c1 - cm) * holeR * 0.35f) + t2.y * (sm * rTip + (s1 - sm) * holeR * 0.35f)) + normal.y * tipOff,
				center.z + (t1.z * (cm * rTip + (c1 - cm) * holeR * 0.35f) + t2.z * (sm * rTip + (s1 - sm) * holeR * 0.35f)) + normal.z * tipOff);
			p3.set(center.x + (t1.x * (cm * rTip + (c0 - cm) * holeR * 0.35f) + t2.x * (sm * rTip + (s0 - sm) * holeR * 0.35f)) + normal.x * tipOff,
				center.y + (t1.y * (cm * rTip + (c0 - cm) * holeR * 0.35f) + t2.y * (sm * rTip + (s0 - sm) * holeR * 0.35f)) + normal.y * tipOff,
				center.z + (t1.z * (cm * rTip + (c0 - cm) * holeR * 0.35f) + t2.z * (sm * rTip + (s0 - sm) * holeR * 0.35f)) + normal.z * tipOff);
			mat.transformPosition(p0);
			mat.transformPosition(p1);
			mat.transformPosition(p2);
			mat.transformPosition(p3);
			normMat.transform(en.set(normal)).normalize();
			emitDoubleSidedQuad(vc, p0, p1, p2, p3, en, light, outerCol, innerCol);
		}
	}

	private static void emitDoubleSidedQuad(
		VertexConsumer vc,
		Vector3f p0,
		Vector3f p1,
		Vector3f p2,
		Vector3f p3,
		Vector3f n,
		int light,
		int frontArgb,
		int backArgb
	) {
		vc.addVertex(p0.x, p0.y, p0.z, frontArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, n.x, n.y, n.z);
		vc.addVertex(p1.x, p1.y, p1.z, frontArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, n.x, n.y, n.z);
		vc.addVertex(p2.x, p2.y, p2.z, frontArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, n.x, n.y, n.z);
		vc.addVertex(p3.x, p3.y, p3.z, frontArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, n.x, n.y, n.z);
		vc.addVertex(p3.x, p3.y, p3.z, backArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, -n.x, -n.y, -n.z);
		vc.addVertex(p2.x, p2.y, p2.z, backArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, -n.x, -n.y, -n.z);
		vc.addVertex(p1.x, p1.y, p1.z, backArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, -n.x, -n.y, -n.z);
		vc.addVertex(p0.x, p0.y, p0.z, backArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, -n.x, -n.y, -n.z);
	}

	private static int multiplyRgb(int argb, float factor) {
		float f = Math.clamp(factor, 0.0f, 1.0f);
		int a = (argb >>> 24) & 0xFF;
		int r = Math.clamp(Math.round(((argb >>> 16) & 0xFF) * f), 0, 255);
		int g = Math.clamp(Math.round(((argb >>> 8) & 0xFF) * f), 0, 255);
		int b = Math.clamp(Math.round((argb & 0xFF) * f), 0, 255);
		return (a << 24) | (r << 16) | (g << 8) | b;
	}

	private static int scaleRgbAndAlpha(int argb, float factor) {
		float f = Math.clamp(factor, 0.0f, 1.0f);
		int a = Math.clamp(Math.round(((argb >>> 24) & 0xFF) * f), 0, 255);
		int r = Math.clamp(Math.round(((argb >>> 16) & 0xFF) * f), 0, 255);
		int g = Math.clamp(Math.round(((argb >>> 8) & 0xFF) * f), 0, 255);
		int b = Math.clamp(Math.round((argb & 0xFF) * f), 0, 255);
		return (a << 24) | (r << 16) | (g << 8) | b;
	}

	private static int lerpArgb(int c0, int c1, float t) {
		float ct = Math.clamp(t, 0.0f, 1.0f);
		int a = Math.round(((c0 >>> 24) & 0xFF) + (((c1 >>> 24) & 0xFF) - ((c0 >>> 24) & 0xFF)) * ct);
		int r = Math.round(((c0 >>> 16) & 0xFF) + (((c1 >>> 16) & 0xFF) - ((c0 >>> 16) & 0xFF)) * ct);
		int g = Math.round(((c0 >>> 8) & 0xFF) + (((c1 >>> 8) & 0xFF) - ((c0 >>> 8) & 0xFF)) * ct);
		int b = Math.round((c0 & 0xFF) + ((c1 & 0xFF) - (c0 & 0xFF)) * ct);
		return (Math.clamp(a, 0, 255) << 24) | (Math.clamp(r, 0, 255) << 16)
			| (Math.clamp(g, 0, 255) << 8) | Math.clamp(b, 0, 255);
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
		String turretYawBone,
		FirstPersonOpticRole opticRole,
		List<ArmorPlateDef> depletedEraPlates,
		String rupturedBarrelBone,
		float rupturedSplitGeoZ,
		long destroyedDecoMask
	) {
		Matrix4f basePose = pose.pose();
		Matrix3f baseNormal = pose.normal();
		Matrix4f worldMat = new Matrix4f();
		Matrix3f normalMat = new Matrix3f();
		Matrix3f boneRot = new Matrix3f();
		Vector3f pos = new Vector3f();
		Vector3f norm = new Vector3f();
		boolean applyDirt = dirtLevel > 0.02f;
		boolean hasDepletedEra = depletedEraPlates != null && !depletedEraPlates.isEmpty();

		for (GeoBone bone : geo.bones()) {
			if (shouldCullBoneForFirstPersonOptic(geo, bone.name(), opticRole) || "radio_led".equals(bone.name())) {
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
			boolean isRupturedBarrel = rupturedBarrelBone != null && rupturedBarrelBone.equals(bone.name());
			// Exclude turret subtree generically so low-profile future tanks (T-72/T-90/T-55) keep clean turrets.
			boolean boneAppliesDirt = applyDirt
				&& (turretYawBone == null || !isBoneOrDescendant(geo, bone.name(), turretYawBone));
			if (boneAppliesDirt || hasDepletedEra || isRupturedBarrel || destroyedDecoMask != 0L) {
				int boneSeed = dirtSeed ^ (bone.name().hashCode() * 0x9E3779B9);
				emitQuadsFiltered(
					vc, bone.name(), bone.quads(), worldMat, normalMat, packedLight, tintArgb,
					boneAppliesDirt ? dirtLevel : 0.0f, dirtTintRgb, boneSeed,
					depletedEraPlates, isRupturedBarrel ? rupturedSplitGeoZ : Float.NEGATIVE_INFINITY,
					destroyedDecoMask, pos, norm
				);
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

	private static void emitQuadsFiltered(
		VertexConsumer vc,
		String boneName,
		List<BakedQuad> quads,
		Matrix4f worldMat,
		Matrix3f normalMat,
		int packedLight,
		int baseTintArgb,
		float dirtLevel,
		int dirtTintRgb,
		int boneSeed,
		List<ArmorPlateDef> depletedEraPlates,
		float clampMinZ,
		long destroyedDecoMask,
		Vector3f pos,
		Vector3f norm
	) {
		boolean checkEra = depletedEraPlates != null && !depletedEraPlates.isEmpty();
		boolean clipBarrel = Float.isFinite(clampMinZ);
		boolean applyDirt = dirtLevel > 0.02f;
		for (int i = 0; i < quads.size(); i++) {
			BakedQuad q = quads.get(i);
			if (q.decoBit() >= 0 && ((destroyedDecoMask >>> q.decoBit()) & 1L) != 0L) {
				continue;
			}
			float midX = 0.25f * (q.v0().x() + q.v1().x() + q.v2().x() + q.v3().x());
			float midY = 0.25f * (q.v0().y() + q.v1().y() + q.v2().y() + q.v3().y());
			float midZ = 0.25f * (q.v0().z() + q.v1().z() + q.v2().z() + q.v3().z());
			if (clipBarrel
				&& q.v0().z() < clampMinZ && q.v1().z() < clampMinZ
				&& q.v2().z() < clampMinZ && q.v3().z() < clampMinZ) {
				continue;
			}
			int quadBaseTint = baseTintArgb;
			// Keep armor panels physically intact (never delete whole skirt slabs); scorch depleted ERA subtly instead.
			if (checkEra && isQuadOnDepletedEra(boneName, midX, midY, midZ, depletedEraPlates)) {
				quadBaseTint = multiplyRgb(quadBaseTint, 0.78f);
			}
			normalMat.transform(norm.set(q.nx(), q.ny(), q.nz()));
			if (norm.lengthSquared() > 1e-8f) {
				norm.normalize();
			} else {
				norm.set(0.0f, 1.0f, 0.0f);
			}
			float clipZ = clipBarrel ? clampMinZ : Float.NEGATIVE_INFINITY;
			if (applyDirt) {
				int patchSeed = boneSeed ^ ((i / 6) * 0x27D4EB2D);
				// Evaluate lower-tank mud per vertex Y so tall skirt/glacis slabs show heavy mud at bottom tapering upward.
				int t0 = computeChaoticDirtTint(quadBaseTint, dirtLevel, dirtTintRgb, midX, q.v0().y(), midZ, patchSeed);
				int t1 = computeChaoticDirtTint(quadBaseTint, dirtLevel, dirtTintRgb, midX, q.v1().y(), midZ, patchSeed);
				int t2 = computeChaoticDirtTint(quadBaseTint, dirtLevel, dirtTintRgb, midX, q.v2().y(), midZ, patchSeed);
				int t3 = computeChaoticDirtTint(quadBaseTint, dirtLevel, dirtTintRgb, midX, q.v3().y(), midZ, patchSeed);
				emitVertexClipped(vc, worldMat, q.v0(), clipZ, packedLight, t0, norm, pos);
				emitVertexClipped(vc, worldMat, q.v1(), clipZ, packedLight, t1, norm, pos);
				emitVertexClipped(vc, worldMat, q.v2(), clipZ, packedLight, t2, norm, pos);
				emitVertexClipped(vc, worldMat, q.v3(), clipZ, packedLight, t3, norm, pos);
			} else {
				emitVertexClipped(vc, worldMat, q.v0(), clipZ, packedLight, quadBaseTint, norm, pos);
				emitVertexClipped(vc, worldMat, q.v1(), clipZ, packedLight, quadBaseTint, norm, pos);
				emitVertexClipped(vc, worldMat, q.v2(), clipZ, packedLight, quadBaseTint, norm, pos);
				emitVertexClipped(vc, worldMat, q.v3(), clipZ, packedLight, quadBaseTint, norm, pos);
			}
		}
	}

	private static void emitVertexClipped(
		VertexConsumer vc,
		Matrix4f worldMat,
		BakedVertex v,
		float clampMinZ,
		int packedLight,
		int tintArgb,
		Vector3f norm,
		Vector3f pos
	) {
		float z = Float.isFinite(clampMinZ) ? Math.max(v.z(), clampMinZ) : v.z();
		worldMat.transformPosition(pos.set(v.x(), v.y(), z));
		vc.addVertex(
			pos.x, pos.y, pos.z,
			tintArgb,
			v.u(), v.v(),
			OverlayTexture.NO_OVERLAY,
			packedLight,
			norm.x, norm.y, norm.z
		);
	}

	public static void emitQuads(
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

	/**
	 * Emits barrel thermal glow on the EXACT uninflated bone vertices using {@link CompareOp#EQUAL} depth test
	 * and backface culling so internal intersecting prism seams and edges are 100% rejected by the depth buffer.
	 */
	private static void emitExactSurfaceHeatBone(
		PoseStack.Pose pose,
		VertexConsumer vc,
		GeoBone bone,
		Matrix4f boneHullMat,
		float baseHeat,
		float clampMinZ
	) {
		List<BakedQuad> quads = bone.quads();
		float minZ = Float.POSITIVE_INFINITY;
		float maxZ = Float.NEGATIVE_INFINITY;
		for (BakedQuad q : quads) {
			for (BakedVertex v : q.vertices()) {
				minZ = Math.min(minZ, v.z());
				maxZ = Math.max(maxZ, v.z());
			}
		}
		float invSpanZ = 1.0f / Math.max(maxZ - minZ, 1e-3f);
		boolean clipBarrel = Float.isFinite(clampMinZ);

		Matrix4f worldMat = new Matrix4f(pose.pose()).mul(boneHullMat);
		Vector3f pos = new Vector3f();
		for (BakedQuad q : quads) {
			if (clipBarrel
				&& q.v0().z() < clampMinZ && q.v1().z() < clampMinZ
				&& q.v2().z() < clampMinZ && q.v3().z() < clampMinZ) {
				continue;
			}
			emitExactHeatVertex(vc, worldMat, q.v0(), clipBarrel ? clampMinZ : Float.NEGATIVE_INFINITY, maxZ, invSpanZ, baseHeat, pos);
			emitExactHeatVertex(vc, worldMat, q.v1(), clipBarrel ? clampMinZ : Float.NEGATIVE_INFINITY, maxZ, invSpanZ, baseHeat, pos);
			emitExactHeatVertex(vc, worldMat, q.v2(), clipBarrel ? clampMinZ : Float.NEGATIVE_INFINITY, maxZ, invSpanZ, baseHeat, pos);
			emitExactHeatVertex(vc, worldMat, q.v3(), clipBarrel ? clampMinZ : Float.NEGATIVE_INFINITY, maxZ, invSpanZ, baseHeat, pos);
		}
	}

	private static void emitExactHeatVertex(
		VertexConsumer vc,
		Matrix4f worldMat,
		BakedVertex v,
		float clampMinZ,
		float maxZ,
		float invSpanZ,
		float baseHeat,
		Vector3f pos
	) {
		float z = Float.isFinite(clampMinZ) ? Math.max(v.z(), clampMinZ) : v.z();
		float alongBore01 = Math.clamp((maxZ - z) * invSpanZ, 0.0f, 1.0f);
		int argb = ThermalGlowColor.glowArgb(ThermalGlowColor.longitudinalBarrelHeat(baseHeat, alongBore01));
		worldMat.transformPosition(pos.set(v.x(), v.y(), z));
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
			coreHw = 0.074f;
			haloHw = 0.26f;
		} else if (safeCaliber >= 40.0f) {
			coreHw = 0.054f;
			haloHw = 0.185f;
		} else if (safeCaliber >= 10.0f) {
			coreHw = 0.026f;
			haloHw = 0.082f;
		} else {
			coreHw = 0.021f;
			haloHw = 0.066f;
		}
		return new TracerSegment(tailX, tailY, tailZ, tipX, tipY, tipZ, effectiveLen, coreHw, haloHw);
	}

	/**
	 * Builds a rotation aligning local {@code -Z} nose along {@code (dirX, dirY, dirZ)} with axial spin {@code spinRad}.
	 */
	public static Quaternionf computeProjectileOrientation(float dirX, float dirY, float dirZ, float spinRad) {
		Vector3f dir = new Vector3f(dirX, dirY, dirZ);
		float lenSq = dir.lengthSquared();
		if (!Float.isFinite(lenSq) || lenSq < 1e-8f) {
			dir.set(0.0f, 0.0f, -1.0f);
		} else {
			dir.div((float) Math.sqrt(lenSq));
		}
		Quaternionf q = new Quaternionf().rotationTo(0.0f, 0.0f, -1.0f, dir.x, dir.y, dir.z);
		if (Float.isFinite(spinRad) && spinRad != 0.0f) {
			q.rotateZ(spinRad);
		}
		return q.normalize();
	}

	private record PreparedProjectile(
		ActiveProjectile proj,
		double wx,
		double wy,
		double wz,
		float camRelX,
		float camRelY,
		float camRelZ,
		float dirX,
		float dirY,
		float dirZ,
		float ageS,
		ShellKind shellKind,
		OrdnanceAssets ord,
		OrdnanceMeta meta,
		float renderScale,
		float plumeScale,
		boolean motorBurning,
		boolean hasPlume
	) {
	}

	/**
	 * Smoothly ramps a burning rocket's in-flight tail plume from {@code 0 -> 1} over the first
	 * {@code 0.10 s} and {@code 2.2 m} of travel so the plume never clips back into the launcher pod at {@code t = 0}.
	 */
	public static float computeRocketPlumeLaunchRamp(float ageS, double traveledM) {
		if (!Float.isFinite(ageS) || ageS <= 0.0f || !Double.isFinite(traveledM) || traveledM <= 0.0) {
			return 0.0f;
		}
		float tAge = Math.clamp(ageS / ROCKET_PLUME_RAMP_S, 0.0f, 1.0f);
		float tDist = Math.clamp((float) (traveledM / ROCKET_PLUME_RAMP_DIST_M), 0.0f, 1.0f);
		float t = Math.min(tAge, tDist);
		return t * t * (3.0f - 2.0f * t);
	}

	private static float resolveRocketPlumeScale(
		ActiveProjectile p,
		ClientWorldState worldState,
		VehicleAssetRegistry assets
	) {
		VehicleClientEntity owner = worldState.vehicle(p.ownerVehicleId()).orElse(null);
		if (owner != null) {
			try {
				ShellDef shell = assets.get(owner.specId()).spec().findShell(p.shellId()).orElse(null);
				if (shell != null && shell.rocketMotor() != null) {
					float raw = shell.rocketMotor().plumeScale();
					if (Float.isFinite(raw) && raw > 0.0f) {
						// Calibrate spec plume_scale compactly around OrdnanceAssetRegistry base plume lengths.
						return Math.clamp(0.70f + (raw - 1.0f) * 0.28f, 0.65f, 1.05f);
					}
				}
			} catch (RuntimeException ignored) {
			}
		}
		return 0.85f;
	}

	private static void submitProjectiles(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		OrderedSubmitNodeCollector translucentOrder,
		List<ActiveProjectile> projectiles,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		float partialTick,
		Vec3 cam,
		boolean flirActive,
		ClientLevel level
	) {
		OrdnanceAssetRegistry ordRegistry = OrdnanceAssetRegistry.shared();
		List<PreparedProjectile> prepared = new ArrayList<>(projectiles.size());
		Map<OrdnanceAssets, List<PreparedProjectile>> byModel = null;

		for (ActiveProjectile p : projectiles) {
			double wx = InterpolationMath.lerp(p.prevX(), p.x(), partialTick);
			double wy = InterpolationMath.lerp(p.prevY(), p.y(), partialTick);
			double wz = InterpolationMath.lerp(p.prevZ(), p.z(), partialTick);
			double rx = wx - cam.x;
			double ry = wy - cam.y;
			double rz = wz - cam.z;
			if (!Double.isFinite(rx) || !Double.isFinite(ry) || !Double.isFinite(rz)
				|| rx * rx + ry * ry + rz * rz > MAX_PROJECTILE_RENDER_DIST_SQ) {
				continue;
			}
			float[] vel = p.velocity();
			float speedSq = vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2];
			if (!Float.isFinite(speedSq) || speedSq < 1e-4f) {
				continue;
			}
			float invSpd = 1.0f / (float) Math.sqrt(speedSq);
			float dirX = vel[0] * invSpd;
			float dirY = vel[1] * invSpd;
			float dirZ = vel[2] * invSpd;

			float ageS = Math.max(0.0f, p.ageSeconds() - (1.0f - partialTick) * 0.05f);
			ShellKind shellKind = resolveProjectileShellKind(p, worldState, assets);
			String modelId = OrdnanceAssetRegistry.resolveProjectileModelId(
				p.projectileModelId(), shellKind, p.caliberMm()
			);
			float renderScale = OrdnanceAssetRegistry.resolveProjectileRenderScale(
				p.projectileModelId(), p.renderScale(), shellKind, p.caliberMm()
			);
			OrdnanceAssets ord = modelId != null ? ordRegistry.get(modelId).orElse(null) : null;
			OrdnanceMeta meta = ord != null ? ord.meta() : OrdnanceAssetRegistry.calibrationOrDefault(modelId);
			boolean motorBurning = p.motorBurnS() > 0.0f && ageS <= p.motorBurnS();
			boolean hasPlume = motorBurning && meta.plumeLenM() > 0.0f && meta.plumeRadiusM() > 0.0f;
			float plumeScale = hasPlume ? resolveRocketPlumeScale(p, worldState, assets) : 1.0f;

			PreparedProjectile pp = new PreparedProjectile(
				p, wx, wy, wz, (float) rx, (float) ry, (float) rz,
				dirX, dirY, dirZ, ageS, shellKind, ord, meta, renderScale, plumeScale, motorBurning, hasPlume
			);
			prepared.add(pp);
			if (ord != null) {
				if (byModel == null) {
					byModel = new LinkedHashMap<>();
				}
				byModel.computeIfAbsent(ord, k -> new ArrayList<>()).add(pp);
			}
		}

		if (prepared.isEmpty()) {
			return;
		}

		if (byModel != null) {
			if (flirActive) {
				Sector0ClientMod.decalAtlas().ensureUploaded();
			}
			for (Map.Entry<OrdnanceAssets, List<PreparedProjectile>> entry : byModel.entrySet()) {
				OrdnanceAssets ord = entry.getKey();
				List<PreparedProjectile> group = entry.getValue();
				Identifier textureId = flirActive
					? Sector0ClientMod.decalAtlas().solidWhiteTextureId()
					: ord.textureId();
				collector.submitCustomGeometry(
					poseStack,
					RenderTypes.entityCutoutCull(textureId),
					(pose, vc) -> {
						Matrix4f basePose = pose.pose();
						Matrix3f baseNormal = pose.normal();
						Matrix4f worldMat = new Matrix4f();
						Matrix3f normMat = new Matrix3f();
						Vector3f pos = new Vector3f();
						Vector3f norm = new Vector3f();
						float spinRate = ord.meta().spinRadPerSec();
						for (PreparedProjectile pp : group) {
							Quaternionf rot = computeProjectileOrientation(
								pp.dirX(), pp.dirY(), pp.dirZ(), spinRate * pp.ageS()
							);
							worldMat.set(basePose)
								.translate(pp.camRelX(), pp.camRelY(), pp.camRelZ())
								.rotate(rot)
								.scale(pp.renderScale());
							normMat.set(baseNormal).rotate(rot);
							int light;
							int tint;
							if (flirActive) {
								light = LightCoordsUtil.FULL_BRIGHT;
								tint = pp.motorBurning() ? 0xFFFFFFFF : 0xFFF0F0F0;
							} else if (pp.motorBurning()) {
								light = LightCoordsUtil.FULL_BRIGHT;
								tint = 0xFFFFFFFF;
							} else {
								light = sampleWorldLight(level, pp.wx(), pp.wy(), pp.wz());
								tint = 0xFFFFFFFF;
							}
							emitQuads(vc, ord.flatQuadsMeters(), worldMat, normMat, light, tint, pos, norm);
						}
					}
				);
			}
		}

		double frameTimeSec = (frameTimeNs() % 3_600_000_000_000L) * 1e-9;
		translucentOrder.submitCustomGeometry(poseStack, additiveNoDepthQuads(), (pose, vc) -> {
			Matrix4f mat = pose.pose();
			for (PreparedProjectile pp : prepared) {
				if (pp.hasPlume()) {
					emitRocketPlume(mat, vc, pp, frameTimeSec);
				}
				emitPreparedTracer(mat, vc, pp, cam);
			}
		});
	}

	private static void emitPreparedTracer(
		Matrix4f mat,
		VertexConsumer vc,
		PreparedProjectile pp,
		Vec3 cam
	) {
		ActiveProjectile p = pp.proj();
		float[] vel = p.velocity();
		// Anchor tracer behind the rear base of 3D ordnance so the 3D projectile silhouette stays crisp.
		double anchorX = pp.wx();
		double anchorY = pp.wy();
		double anchorZ = pp.wz();
		if (pp.ord() != null && pp.meta().nozzleBackOffsetM() > 0.0f) {
			float back = pp.meta().nozzleBackOffsetM() * pp.renderScale();
			anchorX -= pp.dirX() * back;
			anchorY -= pp.dirY() * back;
			anchorZ -= pp.dirZ() * back;
		}
		TracerSegment seg = computeTracerSegment(
			p.originX(), p.originY(), p.originZ(),
			anchorX, anchorY, anchorZ,
			vel[0], vel[1], vel[2],
			p.caliberMm()
		);
		if (seg == null) {
			return;
		}
		if (pp.ord() == null) {
			emitDualLayerTracer(
				mat, vc,
				(float) (seg.tailX() - cam.x), (float) (seg.tailY() - cam.y), (float) (seg.tailZ() - cam.z),
				(float) (seg.tipX() - cam.x), (float) (seg.tipY() - cam.y), (float) (seg.tipZ() - cam.z),
				seg.coreHalfWidthM(), seg.haloHalfWidthM(),
				p.caliberMm(), p.shellId(), pp.shellKind(), 1.0f
			);
			return;
		}
		float alphaScale = pp.hasPlume() ? 0.22f : 0.72f;
		emitModeledTracerTail(
			mat, vc,
			(float) (seg.tailX() - cam.x), (float) (seg.tailY() - cam.y), (float) (seg.tailZ() - cam.z),
			(float) (seg.tipX() - cam.x), (float) (seg.tipY() - cam.y), (float) (seg.tipZ() - cam.z),
			seg.coreHalfWidthM() * 0.62f, seg.haloHalfWidthM() * 0.58f,
			p.caliberMm(), pp.shellKind(), alphaScale, !pp.hasPlume()
		);
	}

	private static void emitModeledTracerTail(
		Matrix4f mat,
		VertexConsumer vc,
		float tailX, float tailY, float tailZ,
		float tipX, float tipY, float tipZ,
		float coreHw,
		float haloHw,
		float caliberMm,
		ShellKind shellKind,
		float alphaScale,
		boolean includeBaseEmber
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

		TracerPalette pal = resolveTracerPalette(shellKind, caliberMm);
		int coreTip = scaleAlpha(pal.coreTip(), clampedAlpha);
		int coreTail = scaleAlpha(pal.coreTail(), clampedAlpha);
		int haloTip = scaleAlpha(pal.haloTip(), clampedAlpha);
		int haloTail = pal.haloTail();

		emitTaperedTube(mat, vc, tailX, tailY, tailZ, tipX, tipY, tipZ, right, up, haloHw, haloHw * 0.36f, haloTip, haloTail);
		emitTaperedTube(mat, vc, tailX, tailY, tailZ, tipX, tipY, tipZ, right, up, coreHw, coreHw * 0.30f, coreTip, coreTail);
		if (includeBaseEmber) {
			float flareR = haloHw * 0.95f;
			float flareL = haloHw * 1.45f;
			int flareCenter = scaleAlpha(0xFFFFFFFF, clampedAlpha * 0.90f);
			int flareEdge = scaleAlpha(haloTip & 0x00FFFFFF, clampedAlpha * 0.10f);
			emitFlareDiamond(mat, vc, tipX, tipY, tipZ, dir, right, flareL, flareR, flareCenter, flareEdge);
			emitFlareDiamond(mat, vc, tipX, tipY, tipZ, dir, up, flareL, flareR, flareCenter, flareEdge);
		}
	}

	private static void emitRocketPlume(
		Matrix4f mat,
		VertexConsumer vc,
		PreparedProjectile pp,
		double frameTimeSec
	) {
		float burnFade = Math.clamp((pp.proj().motorBurnS() - pp.ageS()) / 0.15f, 0.0f, 1.0f);
		if (burnFade <= 0.01f) {
			return;
		}
		ActiveProjectile proj = pp.proj();
		double dx = pp.wx() - proj.originX();
		double dy = pp.wy() - proj.originY();
		double dz = pp.wz() - proj.originZ();
		double traveled = Math.sqrt(dx * dx + dy * dy + dz * dz);
		float launchRamp = computeRocketPlumeLaunchRamp(pp.ageS(), traveled);
		if (launchRamp <= 0.01f) {
			return;
		}
		float nozzleBack = pp.meta().nozzleBackOffsetM() * pp.renderScale();
		double forwardDist = dx * pp.dirX() + dy * pp.dirY() + dz * pp.dirZ();
		double nozzleClearanceM = forwardDist - nozzleBack;
		if (nozzleClearanceM <= 0.05) {
			return;
		}
		float flicker = 0.88f + 0.12f * (float) Math.sin(frameTimeSec * 55.0 + proj.projectileId() * 1.9);
		float desiredLen = pp.meta().plumeLenM() * pp.renderScale() * pp.plumeScale() * (0.35f + 0.65f * burnFade) * flicker;
		// Clamp plume tail to nozzleClearanceM so it never pokes backward through the launcher pod on exit.
		float plumeLen = Math.min(desiredLen * launchRamp, (float) nozzleClearanceM);
		float lenFrac = Math.clamp(plumeLen / Math.max(desiredLen, 0.25f), 0.15f, 1.0f);
		float plumeRad = pp.meta().plumeRadiusM() * pp.renderScale() * pp.plumeScale()
			* (0.45f + 0.55f * burnFade) * (0.35f + 0.65f * lenFrac);
		if (plumeLen < 0.05f || plumeRad < 0.02f) {
			return;
		}
		float alphaFade = burnFade * launchRamp;
		float backX = -pp.dirX();
		float backY = -pp.dirY();
		float backZ = -pp.dirZ();
		float nx = pp.camRelX() + backX * nozzleBack;
		float ny = pp.camRelY() + backY * nozzleBack;
		float nz = pp.camRelZ() + backZ * nozzleBack;

		Vector3f back = new Vector3f(backX, backY, backZ);
		Vector3f refUp = Math.abs(backY) > 0.95f ? new Vector3f(0.0f, 0.0f, 1.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f right = back.cross(refUp, new Vector3f()).normalize();
		Vector3f up = right.cross(back, new Vector3f()).normalize();

		float mx = nx + backX * (plumeLen * 0.36f);
		float my = ny + backY * (plumeLen * 0.36f);
		float mz = nz + backZ * (plumeLen * 0.36f);
		float tx = nx + backX * plumeLen;
		float ty = ny + backY * plumeLen;
		float tz = nz + backZ * plumeLen;

		int nozzleCol = scaleAlpha(0xF8FFF6CC, alphaFade);
		int midCol = scaleAlpha(0xE0FF6E14, alphaFade);
		int tailCol = 0x00C82008;
		float rollOffset = (proj.projectileId() * 0.67f) + pp.ageS() * 9.0f;

		// 4 crossed pixel-sharp additive flame fins so the rocket exhaust reads crisply from every angle.
		for (int i = 0; i < 4; i++) {
			double ang = (Math.PI * i) / 4.0 + rollOffset;
			float c = (float) Math.cos(ang);
			float s = (float) Math.sin(ang);
			float ax = (right.x * c + up.x * s) * plumeRad;
			float ay = (right.y * c + up.y * s) * plumeRad;
			float az = (right.z * c + up.z * s) * plumeRad;

			emitAdditiveDoubleSidedQuad(
				mat, vc,
				nx - ax * 0.42f, ny - ay * 0.42f, nz - az * 0.42f, nozzleCol,
				nx + ax * 0.42f, ny + ay * 0.42f, nz + az * 0.42f, nozzleCol,
				mx + ax, my + ay, mz + az, midCol,
				mx - ax, my - ay, mz - az, midCol
			);
			emitAdditiveDoubleSidedQuad(
				mat, vc,
				mx - ax, my - ay, mz - az, midCol,
				mx + ax, my + ay, mz + az, midCol,
				tx + ax * 0.06f, ty + ay * 0.06f, tz + az * 0.06f, tailCol,
				tx - ax * 0.06f, ty - ay * 0.06f, tz - az * 0.06f, tailCol
			);
		}

		// Inner white-yellow incandescent core + nozzle throat flare diamond.
		float coreLen = plumeLen * 0.54f;
		float coreRad = plumeRad * 0.46f;
		float cx = nx + backX * coreLen;
		float cy = ny + backY * coreLen;
		float cz = nz + backZ * coreLen;
		emitTaperedTube(
			mat, vc,
			cx, cy, cz, nx, ny, nz,
			right, up,
			coreRad * 0.85f, coreRad * 0.14f,
			scaleAlpha(0xFFFFFFFF, alphaFade),
			scaleAlpha(0x00FF7A18, 0.0f)
		);
		int throatCenter = scaleAlpha(0xFFFFFFFF, alphaFade);
		int throatEdge = scaleAlpha(0xFFFF8418, alphaFade * 0.18f);
		emitFlareDiamond(mat, vc, nx, ny, nz, back, right, plumeRad * 2.2f, plumeRad * 1.35f, throatCenter, throatEdge);
		emitFlareDiamond(mat, vc, nx, ny, nz, back, up, plumeRad * 2.2f, plumeRad * 1.35f, throatCenter, throatEdge);
	}

	private static void emitAdditiveDoubleSidedQuad(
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

	private static ShellKind resolveProjectileShellKind(
		ActiveProjectile p,
		ClientWorldState worldState,
		VehicleAssetRegistry assets
	) {
		VehicleClientEntity owner = worldState.vehicle(p.ownerVehicleId()).orElse(null);
		if (owner != null) {
			try {
				VehicleSpec spec = assets.get(owner.specId()).spec();
				ShellDef shell = spec.findShell(p.shellId()).orElse(null);
				if (shell != null) {
					return shell.kind();
				}
			} catch (RuntimeException ignored) {
			}
		}
		if (p.motorBurnS() > 0.0f) {
			return p.guidanceMode() != 0 ? ShellKind.GUIDED_ROCKET : ShellKind.ROCKET;
		}
		if (p.guidanceMode() != 0) {
			return ShellKind.GUIDED_ARTILLERY;
		}
		return inferShellKindFallback(p.shellId(), p.caliberMm());
	}

	private static ShellKind inferShellKindFallback(String shellId, float caliberMm) {
		if (caliberMm < 40.0f) {
			return ShellKind.BULLET;
		}
		String lower = shellId == null ? "" : shellId.toLowerCase(Locale.ROOT);
		if (lower.contains("gmlrs") || lower.contains("m31")) {
			return ShellKind.GUIDED_ROCKET;
		}
		if (lower.contains("rocket") || lower.contains("9m22") || lower.contains("grad")) {
			return ShellKind.ROCKET;
		}
		if (lower.contains("excalibur") || lower.contains("krasnopol") || lower.contains("3of39")) {
			return ShellKind.GUIDED_ARTILLERY;
		}
		if (lower.contains("smoke") || lower.contains("dm105") || lower.contains("3d4")) {
			return ShellKind.SMOKE_SHELL;
		}
		if (lower.contains("heat") || lower.contains("bk") || lower.contains("m830")) {
			return ShellKind.HEAT;
		}
		if (lower.contains("aphe") || lower.contains("br412")) {
			return ShellKind.APHE;
		}
		if (lower.contains("_he") || lower.endsWith("he") || lower.contains("of") || lower.contains("m908")) {
			return ShellKind.HE;
		}
		return ShellKind.APFSDS;
	}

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
		emitDualLayerTracer(
			mat, vc, tailX, tailY, tailZ, tipX, tipY, tipZ,
			coreHw, haloHw, caliberMm, shellId, inferShellKindFallback(shellId, caliberMm), alphaScale
		);
	}

	/**
	 * Emits a dual-layer additive tracer (hot inner needle core + wider {@link ShellKind}-colored luminous bloom halo)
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
		ShellKind shellKind,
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

		TracerPalette pal = resolveTracerPalette(shellKind, caliberMm);
		int coreTip = scaleAlpha(pal.coreTip(), clampedAlpha);
		int coreTail = scaleAlpha(pal.coreTail(), clampedAlpha);
		int haloTip = scaleAlpha(pal.haloTip(), clampedAlpha);
		int haloTail = pal.haloTail();

		// Layer 1: wider luminous outer bloom halo fading cleanly to 0x00 at tail.
		emitTaperedTube(mat, vc, tailX, tailY, tailZ, tipX, tipY, tipZ, right, up, haloHw, haloHw * 0.40f, haloTip, haloTail);
		// Layer 2: blazing hot inner needle core.
		emitTaperedTube(mat, vc, tailX, tailY, tailZ, tipX, tipY, tipZ, right, up, coreHw, coreHw * 0.34f, coreTip, coreTail);
		// Layer 3: incandescent projectile head flare bulb so tank shells read unmistakably in mid-air flight.
		if (caliberMm >= 40.0f) {
			float flareR = haloHw * 1.90f;
			float flareL = haloHw * 2.75f;
			int flareCenter = scaleAlpha(0xFFFFFFFF, clampedAlpha);
			int flareEdge = scaleAlpha(haloTip & 0x00FFFFFF, clampedAlpha * 0.12f);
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

	static RenderPipeline barrelHeatPipeline(OitStage oitStage) {
		if (oitStage == null) {
			RenderPipeline cached = barrelHeatClassicPipeline;
			if (cached != null) {
				return cached;
			}
			RenderPipeline created = buildBarrelHeatPipeline(null);
			barrelHeatClassicPipeline = created;
			return created;
		}
		synchronized (BARREL_HEAT_OIT_PIPELINES) {
			return BARREL_HEAT_OIT_PIPELINES.computeIfAbsent(oitStage, Sector0WorldRenderer::buildBarrelHeatPipeline);
		}
	}

	private static RenderPipeline buildBarrelHeatPipeline(OitStage oitStage) {
		// Positive Reverse-Z depth bias lifts the exact uninflated outer barrel surface by ~2 ULPs to avoid
		// cross-shader 1-ULP speckle while still rejecting buried internal cube seams behind the opaque barrel.
		DepthStencilState surfaceDepth = new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, false, 0.5f, 2.0f);
		RenderPipeline.Builder builder = RenderPipeline.builder(RenderPipelines.MATRICES_FOG_SNIPPET)
			.withVertexShader("core/rendertype_lightning")
			.withFragmentShader("core/rendertype_lightning")
			.withVertexBinding(0, DefaultVertexFormat.POSITION_COLOR)
			.withPrimitiveTopology(PrimitiveTopology.QUADS)
			.withCull(true);
		if (oitStage == null) {
			return builder
				.withLocation("sector0_barrel_heat_surface")
				.withColorTargetState(new ColorTargetState(BlendFunction.LIGHTNING))
				.withDepthStencilState(surfaceDepth)
				.build();
		}
		builder.withShaderDefine("OIT_ADDITIVE");
		switch (oitStage) {
			case DEPTH_BOUNDS -> builder.withSnippet(RenderPipelines.OIT_DEPTH_BOUNDS_SNIPPET);
			case TRANSMITTANCE -> builder.withSnippet(RenderPipelines.OIT_TRANSMITTANCE_SNIPPET);
			case ACCUMULATE -> builder.withSnippet(RenderPipelines.OIT_ACCUMULATE_SNIPPET);
		}
		return builder
			.withDepthStencilState(surfaceDepth)
			.withLocation("sector0_barrel_heat_surface_" + oitStage.name().toLowerCase(Locale.ROOT))
			.build();
	}

	public static RenderType barrelHeatQuads() {
		RenderType cached = barrelHeatQuads;
		if (cached != null) {
			return cached;
		}
		RenderType created = RenderType.create(
			"sector0_barrel_heat_surface",
			RenderSetup.builder(Sector0WorldRenderer::barrelHeatPipeline).createRenderSetup()
		);
		barrelHeatQuads = created;
		return created;
	}

	private static long lastAtmosphereFrameNs;

	private static void updateAtmosphereFrameState(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		net.minecraft.client.renderer.state.level.SkyRenderState skyState,
		Vec3 cam,
		float partialTick,
		long frameNs,
		boolean flirActive,
		boolean nvgActive,
		float skyR, float skyG, float skyB,
		float rainLvl,
		ClientLevel level
	) {
		Minecraft mc = Minecraft.getInstance();
		float dtS = (lastAtmosphereFrameNs == 0L || (mc != null && mc.isPaused()))
			? 0.016f
			: Math.clamp((float) ((frameNs - lastAtmosphereFrameNs) * 1e-9), 0.001f, 0.12f);
		lastAtmosphereFrameNs = frameNs;

		float sunAngle = skyState != null ? skyState.sunAngle : 0.35f;
		float moonAngle = skyState != null ? skyState.moonAngle : (sunAngle + (float) Math.PI);
		float srR = 0.95f, srG = 0.50f, srB = 0.25f, srA = 0.0f;
		if (skyState != null && skyState.sunriseAndSunsetColor != null) {
			srR = skyState.sunriseAndSunsetColor.x();
			srG = skyState.sunriseAndSunsetColor.y();
			srB = skyState.sunriseAndSunsetColor.z();
			srA = skyState.sunriseAndSunsetColor.w();
		}

		float thunderLvl = 0.0f;
		boolean isSnowBiome = false;
		boolean isAridBiome = false;
		int skyFlashTicks = 0;
		float skyExposure01 = 1.0f;
		float seaLevelY = 63.0f;
		float localGroundY = (float) cam.y;

		if (level != null) {
			thunderLvl = level.getThunderLevel(partialTick);
			seaLevelY = (float) level.getSeaLevel();
			// On foot, anchor sky-exposure & biome sampling to fixed waist height (player.y + 1.0) rather than
			// cam.y so pressing/releasing Shift (crouch) or prone NEVER shifts the sampled Y block or color grading!
			double sampleX = cam.x;
			double sampleY = cam.y;
			double sampleZ = cam.z;
			if (mc != null && mc.player != null
				&& worldState.localSeat().isEmpty()
				&& !UavCameraState.shared().isActive()
				&& !ArtilleryStrategicCamera.shared().isActive()) {
				sampleX = mc.player.getX();
				sampleY = mc.player.getY() + 1.0;
				sampleZ = mc.player.getZ();
			}
			BlockPos camPos = BlockPos.containing(sampleX, sampleY, sampleZ);
			int surfaceH = level.getHeight(Heightmap.Types.MOTION_BLOCKING_NO_LEAVES, camPos.getX(), camPos.getZ());
			localGroundY = surfaceH > level.getMinY() ? (float) surfaceH : (float) sampleY;

			var biomeHolder = level.getBiome(camPos);
			if (biomeHolder != null && biomeHolder.isBound()) {
				Biome biome = biomeHolder.value();
				Biome.Precipitation prec = biome.getPrecipitationAt(camPos, level.getSeaLevel());
				isSnowBiome = prec == Biome.Precipitation.SNOW;
				isAridBiome = prec == Biome.Precipitation.NONE || biome.getBaseTemperature() >= 1.5f;
			}
			// Detect sandy ground under player feet so desert flat/custom maps also receive warm sand haze.
			if (!isAridBiome) {
				BlockPos under = camPos.below(Math.max(1, (int) Math.floor(sampleY - localGroundY) + 1));
				BlockState belowState = level.getBlockState(under);
				if (belowState.is(net.minecraft.tags.BlockTags.SAND) || belowState.is(Blocks.SANDSTONE) || belowState.is(Blocks.RED_SANDSTONE)) {
					isAridBiome = true;
				}
			}
			// Wide horizontal sky-light sample skipping solid wall/ceiling blocks so standing beside a wall or
			// under a 2-block ceiling gives a smooth, stance-invariant indoor/outdoor exposure gradient.
			BlockPos[] probes = {
				camPos, camPos.north(), camPos.south(), camPos.east(), camPos.west(),
				camPos.north(2), camPos.south(2), camPos.east(2), camPos.west(2)
			};
			float[] weights = { 2.5f, 1.0f, 1.0f, 1.0f, 1.0f, 0.5f, 0.5f, 0.5f, 0.5f };
			float skySum = 0.0f;
			float wSum = 0.0f;
			for (int i = 0; i < probes.length; i++) {
				BlockPos p = probes[i];
				if (i > 0 && level.getBlockState(p).isSolidRender()) {
					continue;
				}
				skySum += level.getBrightness(LightLayer.SKY, p) * weights[i];
				wSum += weights[i];
			}
			float avgSky = wSum > 1e-4f ? (skySum / wSum) : level.getBrightness(LightLayer.SKY, camPos);
			skyExposure01 = Math.clamp((avgSky - 2.0f) / 11.0f, 0.0f, 1.0f);

			for (Entity e : level.entitiesForRendering()) {
				if (e instanceof LightningBolt) {
					skyFlashTicks = 2;
					break;
				}
			}
		}

		Sector0AtmosphereState atm = Sector0AtmosphereState.shared();
		atm.stepEnvironment(
			dtS, sunAngle, moonAngle,
			skyR, skyG, skyB,
			srR, srG, srB, srA,
			rainLvl, thunderLvl,
			isSnowBiome, isAridBiome,
			skyFlashTicks, skyExposure01,
			(float) cam.y, seaLevelY, localGroundY
		);

		boolean enclosed = com.sector0.client.vfx.ConcussionController.isLocalPlayerEnclosed(worldState, assets);
		float conc01 = com.sector0.client.vfx.ConcussionController.shared().intensity();
		atm.stepCombat(dtS, conc01, enclosed);

		boolean strategicActive = ArtilleryStrategicCamera.shared().isActive();
		boolean uavActive = UavCameraState.shared().isActive();
		boolean scopeAdsActive = !strategicActive && !uavActive && worldState.localSeat().isEmpty()
			&& WeaponShaderBridge.isScopeLensActive();
		boolean tankDayOpticActive = !strategicActive && !uavActive && worldState.localSeat().isPresent()
			&& Sector0ClientMod.opticsState().firstPersonOptics()
			&& !flirActive && !nvgActive;

		Sector0AtmosphereState.OpticsProfile optics = Sector0AtmosphereState.resolveOpticsProfile(
			Sector0ShaderConfig.tier(),
			Sector0ShaderBridge.isIrisShaderActive(),
			flirActive,
			nvgActive,
			uavActive,
			strategicActive,
			scopeAdsActive,
			tankDayOpticActive,
			enclosed
		);
		Sector0AtmosphereBridge.beginFrame(
			atm,
			optics,
			Sector0ShaderBridge.lastViewProjMatrix(),
			cam.x, cam.y, cam.z,
			Sector0ShaderConfig.tier(),
			Sector0ShaderConfig.sunRaysAndWeatherEnabled(),
			Sector0ShaderConfig.atmosphereEnabled()
		);
	}

	private static void submitVfxDynamicLights(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		Vec3 cam,
		float partialTick,
		boolean flirActive,
		boolean nvgActive,
		float camNight,
		ClientLevel level
	) {
		if (flirActive || nvgActive || !Sector0ShaderBridge.hasActiveDynamicHeadlights()) {
			return;
		}
		var pool = Sector0ClientMod.muzzleBlastPool();
		if (pool != null) {
			// Submit high-priority detonation BlastFlash point lights FIRST so explosions dominate dynamic light slots.
			for (var bf : pool.blastFlashes()) {
				float intensity = bf.currentIntensity(partialTick);
				if (intensity <= 0.02f) {
					continue;
				}
				Sector0ShaderBridge.addPointLight(
					bf.x(), bf.y(), bf.z(),
					cam.x, cam.y, cam.z,
					bf.rangeM(),
					bf.currentR(partialTick), bf.currentG(partialTick), bf.currentB(partialTick),
					intensity
				);
			}
			for (var flash : pool.muzzleFlashes()) {
				float fade = Math.clamp(1.0f - flash.ageS() / Math.max(flash.lifetimeS(), 0.02f), 0.0f, 1.0f);
				float range;
				float intensity;
				if (flash.mainCannon()) {
					range = 28.0f;
					intensity = 3.2f * fade * fade;
				} else if (flash.isSuppressed()) {
					range = 1.8f;
					intensity = 0.25f * fade * fade;
				} else if (flash.isSmallArms()) {
					range = 7.5f;
					intensity = 1.45f * fade * fade;
				} else {
					range = 8.5f;
					intensity = 1.05f * fade * fade;
				}
				Sector0ShaderBridge.addPointLight(
					flash.x() + flash.dirX() * (flash.mainCannon() ? 1.2 : 0.28),
					flash.y() + flash.dirY() * (flash.mainCannon() ? 1.2 : 0.28),
					flash.z() + flash.dirZ() * (flash.mainCannon() ? 1.2 : 0.28),
					cam.x, cam.y, cam.z,
					range, 1.0f, 0.62f, 0.22f, intensity
				);
			}
			for (var jet : pool.blowoutJets()) {
				Sector0ShaderBridge.addPointLight(
					jet.x(), jet.y() + 1.4, jet.z(),
					cam.x, cam.y, cam.z,
					22.0f, 1.0f, 0.52f, 0.16f, 2.2f
				);
			}
			int fireLights = 0;
			for (var bb : pool.customBillboards()) {
				if (!bb.additive() || fireLights >= 8) {
					continue;
				}
				float t = Math.clamp(bb.ageS() / Math.max(bb.lifetimeS(), 0.05f), 0.0f, 1.0f);
				float fade = (1.0f - t) * (1.0f - t);
				if (fade <= 0.08f || bb.startRadiusM() < 0.35f) {
					continue;
				}
				Sector0ShaderBridge.addPointLight(
					bb.x(), bb.y(), bb.z(),
					cam.x, cam.y, cam.z,
					Math.clamp(bb.endRadiusM() * 4.5f, 8.0f, 48.0f),
					1.0f, 0.56f, 0.18f, 1.9f * fade
				);
				fireLights++;
			}
		}

		// Nighttime glowing small-arms tracer point lights (4.0 m range, 0.35 intensity)
		int tracerLights = 0;
		for (ActiveWeaponBullet b : worldState.activeWeaponBullets()) {
			if (!b.isTracerIgnited() || tracerLights >= 6) {
				continue;
			}
			double bx = InterpolationMath.lerp(b.prevX(), b.x(), partialTick);
			double by = InterpolationMath.lerp(b.prevY(), b.y(), partialTick);
			double bz = InterpolationMath.lerp(b.prevZ(), b.z(), partialTick);
			int rgb = b.tracerRgb();
			float tr = ((rgb >>> 16) & 0xFF) / 255.0f;
			float tg = ((rgb >>> 8) & 0xFF) / 255.0f;
			float tb = (rgb & 0xFF) / 255.0f;
			Sector0ShaderBridge.addPointLight(
				bx, by, bz, cam.x, cam.y, cam.z,
				4.0f, tr, tg, tb, 0.35f * (0.25f + 0.75f * camNight)
			);
			tracerLights++;
		}

		// Tactical weapon flashlights (local + remote players within 48 m)
		submitTacticalFlashlightDynamicLights(worldState, cam, camNight, level);

		// Warm 12 m flickering point lights for lingering fuel fire patches (e.g. Shahed-136).
		float fireTimeS = (float) ((frameTimeNs() & 0x3FFF_FFFF_FFFFL) * 1e-9);
		for (var fp : worldState.fuelFirePatches()) {
			if (fp.remainingS() <= 0.0f) {
				continue;
			}
			double[] p = fp.pos();
			float flicker = 1.50f + 0.35f * (float) Math.sin(fireTimeS * 14.0f + fp.patchId() * 1.9f);
			Sector0ShaderBridge.addPointLight(
				p[0], p[1] + 0.65, p[2],
				cam.x, cam.y, cam.z,
				12.0f, 1.0f, 0.52f, 0.14f, flicker
			);
		}
		// Moving fiery point light trailing every rocket while its solid motor is burning.
		for (ActiveProjectile p : worldState.projectiles()) {
			float ageS = Math.max(0.0f, p.ageSeconds() - (1.0f - partialTick) * 0.05f);
			if (p.motorBurnS() <= 0.0f || ageS > p.motorBurnS()) {
				continue;
			}
			ShellKind kind = resolveProjectileShellKind(p, worldState, assets);
			String modelId = OrdnanceAssetRegistry.resolveProjectileModelId(
				p.projectileModelId(), kind, p.caliberMm()
			);
			OrdnanceMeta meta = OrdnanceAssetRegistry.calibrationOrDefault(modelId);
			if (meta.plumeLenM() <= 0.0f) {
				continue;
			}
			float[] vel = p.velocity();
			float speedSq = vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2];
			if (!Float.isFinite(speedSq) || speedSq < 1e-4f) {
				continue;
			}
			float invSpd = 1.0f / (float) Math.sqrt(speedSq);
			float scale = OrdnanceAssetRegistry.resolveProjectileRenderScale(
				p.projectileModelId(), p.renderScale(), kind, p.caliberMm()
			);
			double px = InterpolationMath.lerp(p.prevX(), p.x(), partialTick);
			double py = InterpolationMath.lerp(p.prevY(), p.y(), partialTick);
			double pz = InterpolationMath.lerp(p.prevZ(), p.z(), partialTick);
			double traveled = Math.sqrt(
				(px - p.originX()) * (px - p.originX())
					+ (py - p.originY()) * (py - p.originY())
					+ (pz - p.originZ()) * (pz - p.originZ())
			);
			float launchRamp = computeRocketPlumeLaunchRamp(ageS, traveled);
			if (launchRamp <= 0.02f) {
				continue;
			}
			float nozzleBack = meta.nozzleBackOffsetM() * scale;
			double nozX = px - vel[0] * invSpd * nozzleBack;
			double nozY = py - vel[1] * invSpd * nozzleBack;
			double nozZ = pz - vel[2] * invSpd * nozzleBack;
			float burnFade = Math.clamp((p.motorBurnS() - ageS) / 0.15f, 0.0f, 1.0f);
			float flicker = 0.88f + 0.12f * (float) Math.sin(ageS * 55.0f + p.projectileId() * 1.7f);
			float rangeM = p.caliberMm() >= 200.0f ? 44.0f : 28.0f;
			float intensity = (p.caliberMm() >= 200.0f ? 4.6f : 3.2f) * flicker * burnFade * launchRamp;
			Sector0ShaderBridge.addPointLight(
				nozX, nozY, nozZ, cam.x, cam.y, cam.z,
				rangeM, 1.0f, 0.58f, 0.16f, intensity
			);
		}
	}

	private static void submitTacticalFlashlightDynamicLights(
		ClientWorldState worldState,
		Vec3 cam,
		float camNight,
		ClientLevel level
	) {
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || level == null) {
			return;
		}
		WeaponClientState ws = worldState.weaponState();
		if (ws.isHoldingFirearm() && mc.player != null) {
			String tacId = ws.equippedAttachment(AttachSlotKind.TACTICAL_SIDE);
			if (FlashlightGlareSolver.isVisibleFlashlightActive(tacId, ws.tacticalMode())) {
				double[] pos = ws.hasLastMuzzleTransform()
					? ws.lastMuzzleWorldPos()
					: new double[] {mc.player.getX(), mc.player.getEyeY() - 0.10, mc.player.getZ()};
				float[] dir = ws.hasLastMuzzleTransform()
					? ws.lastMuzzleForwardDir()
					: new float[] {(float) mc.player.getLookAngle().x, (float) mc.player.getLookAngle().y, (float) mc.player.getLookAngle().z};
				HeadlightProjector.submitTacticalFlashlightDynamicLight(
					pos[0], pos[1], pos[2], dir[0], dir[1], dir[2], cam.x, cam.y, cam.z, camNight, -mc.player.getId()
				);
			}
		}
		int localId = mc.player != null ? mc.player.getId() : Integer.MIN_VALUE;
		for (PlayerWeaponVisualSync vis : ws.allRemoteWeaponVisuals().values()) {
			if (vis == null || vis.entityId() == localId || vis.weaponId().isEmpty()) {
				continue;
			}
			TacticalMode mode = TacticalMode.fromWireTag(vis.tacticalFlags() & 0x07);
			String tacId = vis.equippedAttachments().size() > AttachSlotKind.TACTICAL_SIDE.index()
				? vis.equippedAttachments().get(AttachSlotKind.TACTICAL_SIDE.index())
				: "";
			if (!FlashlightGlareSolver.isVisibleFlashlightActive(tacId, mode)) {
				continue;
			}
			Entity peer = level.getEntity(vis.entityId());
			if (peer == null || !peer.isAlive()) {
				continue;
			}
			Vec3 look = peer.getLookAngle();
			Vec3 emit = peer.getEyePosition().add(look.scale(0.55)).add(0.0, -0.10, 0.0);
			if (emit.distanceToSqr(cam) <= 48.0 * 48.0) {
				HeadlightProjector.submitTacticalFlashlightDynamicLight(
					emit.x, emit.y, emit.z, (float) look.x, (float) look.y, (float) look.z, cam.x, cam.y, cam.z, camNight, -vis.entityId()
				);
			}
		}
	}

	private static void updateWeaponShaderFrameState(
		ClientWorldState worldState,
		Matrix4f viewRotationMatrix,
		Vec3 cam,
		long frameNs,
		boolean nvgActive,
		float camNight,
		ClientLevel level
	) {
		Minecraft mc = Minecraft.getInstance();
		float dtS = (lastWeaponFxFrameNs == 0L || (mc != null && mc.isPaused()))
			? 0.016f
			: Math.clamp((float) ((frameNs - lastWeaponFxFrameNs) * 1e-9), 0.001f, 0.10f);
		lastWeaponFxFrameNs = frameNs;

		WeaponShaderBridge.clearPrimarySpotLight();
		WeaponShaderBridge.clearHeatPlumes();
		WeaponClientState ws = worldState.weaponState();
		Matrix4f viewProj = Sector0ShaderBridge.lastViewProjMatrix();
		if (viewProj != null) {
			collectWorldHeatPlumes(level, worldState, ws, cam, viewProj, viewRotationMatrix);
		}
		int localId = mc != null && mc.player != null ? mc.player.getId() : Integer.MIN_VALUE;

		// Camera world forward direction
		Vector3f camFwd = new Vector3f(0.0f, 0.0f, -1.0f);
		if (viewRotationMatrix != null) {
			new Matrix4f(viewRotationMatrix).invert().transformDirection(camFwd);
			if (camFwd.lengthSquared() > 1e-6f) {
				camFwd.normalize();
			}
		}

		// Local ambient light at viewer eyes (0.0 = pitch black night or dark indoor room even at noon, 1.0 = bright noon outdoors)
		float ambient01 = 1.0f - camNight;
		if (level != null) {
			BlockPos eyePos = BlockPos.containing(cam.x, cam.y, cam.z);
			int skyL = level.getBrightness(LightLayer.SKY, eyePos);
			int blockL = level.getBrightness(LightLayer.BLOCK, eyePos);
			ambient01 = FlashlightGlareSolver.computeLocalEyeAmbient01(skyL, blockL, camNight);
		}

		// Evaluate Tarkov-style flashlight / NVG IR flood blinding glare from all peers
		GlareResult glare = FlashlightGlareSolver.evaluatePeersInWorld(
			level,
			ws.allRemoteWeaponVisuals().values(),
			localId,
			cam,
			camFwd.x, camFwd.y, camFwd.z,
			Sector0ShaderBridge.lastViewProjMatrix(),
			ambient01,
			nvgActive
		);

		// Primary spotlight for depth-reconstructed NVG IR flood (and flashlight fallback when NVG active)
		if (ws.isHoldingFirearm() && mc != null && mc.player != null) {
			String tacId = ws.equippedAttachment(AttachSlotKind.TACTICAL_SIDE);
			boolean visLight = FlashlightGlareSolver.isVisibleFlashlightActive(tacId, ws.tacticalMode());
			boolean irFlood = FlashlightGlareSolver.isIrFloodActive(tacId, ws.tacticalMode());
			if (nvgActive && (visLight || irFlood)) {
				double[] pos = ws.hasLastMuzzleTransform()
					? ws.lastMuzzleWorldPos()
					: new double[] {mc.player.getX(), mc.player.getEyeY() - 0.10, mc.player.getZ()};
				float[] dir = ws.hasLastMuzzleTransform()
					? ws.lastMuzzleForwardDir()
					: new float[] {camFwd.x, camFwd.y, camFwd.z};
				WeaponShaderBridge.setPrimarySpotLightWorld(
					viewRotationMatrix,
					pos[0] - cam.x, pos[1] - cam.y, pos[2] - cam.z,
					dir[0], dir[1], dir[2],
					HeadlightProjector.TACTICAL_FLASHLIGHT_RANGE_M,
					(float) Math.cos(Math.toRadians(HeadlightProjector.TACTICAL_FLASHLIGHT_HALF_DEG)),
					HeadlightProjector.TACTICAL_DIODE_R, HeadlightProjector.TACTICAL_DIODE_G, HeadlightProjector.TACTICAL_DIODE_B,
					irFlood ? 2.1f : 2.5f
				);
			}
		}

		// Non-fullscreen 3D ocular lens rim chromatic aberration + gentle depth-guarded peripheral DoF
		float scopeDof = 0.0f;
		float lensU = 0.5f;
		float lensV = 0.5f;
		float lensRadiusY = 0.0f;
		float chrom = 0.0f;
		boolean firstPersonView = mc != null && mc.options != null && mc.options.getCameraType().isFirstPerson();
		boolean handsHidden = com.sector0.client.radio.EquipmentWorldRenderer.shouldHideFirstPersonHands();
		if (!firstPersonView || handsHidden) {
			ws.clearProjectedOcularLens();
		}
		if (!UavCameraState.shared().isActive()
			&& ws.isHoldingFirearm()
			&& !ws.isCustomizeMode()
			&& worldState.localSeat().isEmpty()) {
			String opticId = ws.equippedAttachment(AttachSlotKind.OPTIC);
			boolean ocularActive = WeaponOpticReticleRenderer.isMagnifiedOcular3DActive(
				opticId, ws.isBackupIronsActive(), ws.adsProgress01(), ws.isCustomizeMode()
			);
			if (WeaponShaderBridge.shouldApplyOcularScopePostFx(
				firstPersonView, handsHidden, ws.isLensProjectedVisible(), ocularActive
			)) {
				lensU = ws.lensScreenU();
				lensV = ws.lensScreenV();
				lensRadiusY = ws.lensScreenRadiusY();
				Sector0ShaderConfig.ShaderTier shaderTier = Sector0ShaderConfig.tier();
				scopeDof = WeaponShaderBridge.computeScopePeripheralDof01(
					ws.adsProgress01(), shaderTier, Sector0ShaderConfig.scopePeripheralDofEnabled()
				);
				float chromFade = Math.clamp((ws.adsProgress01() - 0.78f) / 0.17f, 0.0f, 1.0f);
				chrom = shaderTier != Sector0ShaderConfig.ShaderTier.OFF ? (0.0045f * chromFade) : 0.0f;
			}
		}

		boolean infantryBinocularNvg = worldState.localSeat().isEmpty()
			&& !UavCameraState.shared().isActive()
			&& ws.isInfantryNvgActive();
		WeaponShaderBridge.setInfantryNvgBinocular(infantryBinocularNvg);
		WeaponShaderBridge.updateFrameState(
			dtS,
			glare.glare01(),
			glare.screenU(),
			glare.screenV(),
			nvgActive,
			ws.heat01(),
			ws.adsProgress01(),
			scopeDof,
			lensU,
			lensV,
			lensRadiusY,
			chrom
		);
	}

	private static void collectWorldHeatPlumes(
		ClientLevel level,
		ClientWorldState worldState,
		WeaponClientState ws,
		Vec3 cam,
		Matrix4f viewProj,
		Matrix4f viewRotationMatrix
	) {
		long nowMs = System.currentTimeMillis();
		if (level != null && (nowMs - lastHeatBlockScanMs >= 100L || lastHeatBlockScanMs == 0L)) {
			lastHeatBlockScanMs = nowMs;
			CACHED_WORLD_HEAT_SOURCES.clear();
			int cx = (int) Math.floor(cam.x);
			int cy = (int) Math.floor(cam.y);
			int cz = (int) Math.floor(cam.z);
			BlockPos.MutableBlockPos mpos = new BlockPos.MutableBlockPos();
			outer:
			for (int dy = -5; dy <= 5; dy++) {
				for (int dz = -12; dz <= 12; dz++) {
					for (int dx = -12; dx <= 12; dx++) {
						if (dx * dx + dz * dz > 144) {
							continue;
						}
						mpos.set(cx + dx, cy + dy, cz + dz);
						BlockState st = level.getBlockState(mpos);
						float intensity = 0.0f;
						double yOff = 0.35;
						if (st.is(Blocks.FIRE) || st.is(Blocks.SOUL_FIRE)) {
							intensity = 1.0f;
							yOff = 0.68;
						} else if ((st.is(Blocks.CAMPFIRE) || st.is(Blocks.SOUL_CAMPFIRE))
							&& st.hasProperty(CampfireBlock.LIT) && st.getValue(CampfireBlock.LIT)) {
							intensity = 1.15f;
							yOff = 0.72;
						} else if (st.is(Blocks.LAVA)) {
							intensity = 0.90f;
							yOff = 0.90;
						}
						if (intensity > 0.0f) {
							CACHED_WORLD_HEAT_SOURCES.add(new double[] {
								mpos.getX() + 0.5, mpos.getY() + yOff, mpos.getZ() + 0.5, intensity
							});
							if (CACHED_WORLD_HEAT_SOURCES.size() >= 24) {
								break outer;
							}
						}
					}
				}
			}
		}
		for (double[] src : CACHED_WORLD_HEAT_SOURCES) {
			WeaponShaderBridge.addHeatPlumeWorld(
				viewProj, viewRotationMatrix,
				src[0] - cam.x, src[1] - cam.y, src[2] - cam.z,
				(float) src[3]
			);
		}
		for (var fp : worldState.fuelFirePatches()) {
			if (fp.remainingS() > 0.0f) {
				double[] p = fp.pos();
				WeaponShaderBridge.addHeatPlumeWorld(
					viewProj, viewRotationMatrix,
					p[0] - cam.x, p[1] + 0.35 - cam.y, p[2] - cam.z,
					1.35f
				);
			}
		}
		if (Sector0ClientMod.muzzleBlastPool() != null) {
			for (var jet : Sector0ClientMod.muzzleBlastPool().blowoutJets()) {
				WeaponShaderBridge.addHeatPlumeWorld(
					viewProj, viewRotationMatrix,
					jet.x() - cam.x, jet.y() + 1.0 - cam.y, jet.z() - cam.z,
					1.45f
				);
			}
		}
		if (ws.isHoldingFirearm() && ws.heat01() > 0.28f && ws.hasLastMuzzleTransform()) {
			double[] mp = ws.lastMuzzleWorldPos();
			float barrelInt = Math.clamp((ws.heat01() - 0.28f) / 0.72f, 0.0f, 1.0f) * 0.85f;
			WeaponShaderBridge.addHeatPlumeWorld(
				viewProj, viewRotationMatrix,
				mp[0] - cam.x, mp[1] - cam.y, mp[2] - cam.z,
				barrelInt
			);
		}
	}

	/**
	 * Computes ambient headlight beam visibility ({@code 0.0} = bright open daylight, {@code 1.0} = midnight
	 * or dark covered garage/tunnel, with mild rain atmospheric scatter).
	 */
	static float computeHeadlightNightFactor(
		ClientLevel level,
		double vx, double vy, double vz,
		float partialTick
	) {
		if (level == null || !Double.isFinite(vx) || !Double.isFinite(vy) || !Double.isFinite(vz)) {
			return 0.5f;
		}
		float skyBright = 1.0f - Math.clamp(level.getSkyDarken() / 11.0f, 0.0f, 1.0f);
		float localSky = level.getBrightness(LightLayer.SKY, BlockPos.containing(vx, vy + 1.5, vz)) / 15.0f;
		float openDaylight = skyBright * localSky;
		float rainScatter = Math.clamp(level.getRainLevel(partialTick) * 0.22f, 0.0f, 0.22f);
		return Math.clamp(1.0f - openDaylight + rainScatter, 0.0f, 1.0f);
	}

	/**
	 * Submits world UAVs, launchers, grenades, and drop munitions before the vehicle/projectile early
	 * return guard so aerial and infantry-launched ordnance renders even with 0 vehicles present.
	 */
	public static void submitPreVehicleGuardWorldEntities(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		OrderedSubmitNodeCollector translucentOrder,
		ClientWorldState worldState,
		UavAssetRegistry uavAssets,
		OrdnanceAssetRegistry ordnanceAssets,
		Vec3 cam,
		float partialTick,
		long frameNs,
		boolean flirActive,
		ClientLevel level,
		boolean strategicViewActive
	) {
		if (strategicViewActive) {
			return;
		}
		SubmitNodeCollector uavCollector = Sector0ShadowCaptureCollector.tee(
			collector, Sector0ShadowRenderer.collector(), 0
		);
		UavWorldRenderer.renderWorldUavs(
			poseStack, uavCollector, translucentOrder, worldState, uavAssets, ordnanceAssets,
			cam, partialTick, frameNs, flirActive, level
		);
		ArticulatedPlayerRenderer.submitFirstPersonLocalBody(
			poseStack, collector, worldState, cam, partialTick, level
		);
	}

	private static void emitVehicleShadowGeometry(
		VehicleAssets va,
		Map<String, Matrix4f> hullBones,
		List<TrackLinkPose> leftLinks,
		List<TrackLinkPose> rightLinks,
		double relX, double relY, double relZ,
		Quaternionf chassisRot,
		long destroyedDecoMask,
		int vehicleId
	) {
		Sector0ShadowCollector shadowCol = Sector0ShadowRenderer.collector();
		Matrix4f rootMat = new Matrix4f().translation((float) relX, (float) relY, (float) relZ).rotate(chassisRot);
		shadowCol.emitGeoModel(va.geo(), hullBones, rootMat, name -> "radio_led".equals(name), destroyedDecoMask, vehicleId);
		float invU = 1.0f / va.spec().unitsPerMeter();
		Matrix4f linkMat = new Matrix4f();
		emitTrackLinkShadows(shadowCol, rootMat, linkMat, invU, va.leftLinkQuads(), leftLinks, vehicleId);
		emitTrackLinkShadows(shadowCol, rootMat, linkMat, invU, va.rightLinkQuads(), rightLinks, vehicleId);
	}

	private static void emitTrackLinkShadows(
		Sector0ShadowCollector shadowCol,
		Matrix4f rootMat,
		Matrix4f linkMat,
		float invU,
		List<BakedQuad> linkQuads,
		List<TrackLinkPose> poses,
		int vehicleId
	) {
		if (linkQuads == null || linkQuads.isEmpty() || poses == null || poses.isEmpty()) {
			return;
		}
		for (int i = 0; i < poses.size(); i++) {
			TrackLinkPose lp = poses.get(i);
			linkMat.set(rootMat).scale(-invU, invU, invU).translate(lp.x(), lp.y(), lp.z()).rotateX(lp.pitchRad());
			shadowCol.emitBakedQuads(linkQuads, linkMat, 0L, vehicleId);
		}
	}

	private static void emitDetachedTurretShadowGeometry(
		VehicleAssets va,
		DetachedTurretSim turret,
		float partialTick,
		Vec3 cam,
		long destroyedDecoMask
	) {
		Map<String, Matrix4f> turretBones = VehicleRigSolver.solveDetachedTurretSubtree(va.geo(), va.spec());
		if (turretBones.isEmpty()) {
			return;
		}
		double tx = InterpolationMath.lerp(turret.prevX(), turret.x(), partialTick);
		double ty = InterpolationMath.lerp(turret.prevY(), turret.y(), partialTick);
		double tz = InterpolationMath.lerp(turret.prevZ(), turret.z(), partialTick);
		Quaternionf rot = turret.prevRotation().slerp(turret.rotation(), partialTick, new Quaternionf());
		Matrix4f rootMat = new Matrix4f().translation((float) (tx - cam.x), (float) (ty - cam.y), (float) (tz - cam.z)).rotate(rot);
		Sector0ShadowRenderer.collector().emitGeoModel(
			va.geo(), turretBones, rootMat, name -> "radio_led".equals(name), destroyedDecoMask, 0
		);
	}

	public static int sampleWorldLight(ClientLevel level, double x, double y, double z) {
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
