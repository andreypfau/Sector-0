package com.sector0.client.uav;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.OrdnanceAssetRegistry;
import com.sector0.client.model.OrdnanceAssetRegistry.OrdnanceAssets;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.UavStateEntry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.ThermalGlowColor;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.ActiveGrenade;
import com.sector0.client.state.ClientWorldState.ActiveUavDrop;
import com.sector0.client.state.ClientWorldState.RatoJettisonDebris;
import com.sector0.client.state.ClientWorldState.UavClientEntity;
import com.sector0.client.state.ClientWorldState.UavClientEntity.UavSnapshotBracket;
import com.sector0.client.state.ClientWorldState.UavLauncherClientState;
import com.sector0.client.uav.UavAssetRegistry.UavAssets;
import com.sector0.client.vfx.DecalTextureAtlas;
import com.sector0.client.vfx.Sector0VfxRenderer;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import net.fabricmc.fabric.api.client.rendering.v1.level.LevelRenderContext;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.OrderedSubmitNodeCollector;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix3f;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Renders world UAV launchers ({@code shahed_launcher_rail}, {@code lancet_3_catapult}),
 * mounted/sliding launch drones, all 5 flying UAV types with modular payloads, stabilized
 * gimbals, propeller/rotor blur discs, RATO jettison debris, thrown grenades, and UAV drops.
 */
public final class UavWorldRenderer {
	private static final Identifier SOLID_WHITE_TEX = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"vfx/solid_white"
	);
	private static final float DROP_ATTACHED_SCALE = 0.30f;
	private static final float DROP_FLYING_SCALE = 0.30f;
	private static final float GRENADE_THROWN_SCALE = 0.28f;
	private static final float PROP_BLUR_RPM_THRESHOLD = 1500.0f;
	private static final int PROP_BLUR_ARGB = (0x38 << 24) | 0xD8DCE0;
	private static final int PROP_BLUR_FLIR_ARGB = (0x26 << 24) | 0x909090;
	public static final Set<String> GRENADE_LIVE_HIDDEN_BONES = Set.of("pin_ring", "safety_spoon");
	private static final float FPV_REST_CAM_TILT_RAD = (float) Math.toRadians(22.0);
	private static final double LIVE_LAUNCH_DEDUP_NS = 1.0e9;

	private static final ConcurrentHashMap<String, Map<String, Matrix4f>> ORDNANCE_REST_BONES =
		new ConcurrentHashMap<>();
	private static final ConcurrentHashMap<String, float[]> ORDNANCE_Y_BOUNDS_U =
		new ConcurrentHashMap<>();
	private static final ConcurrentHashMap<String, PropDiscSpec> PROP_DISC_CACHE =
		new ConcurrentHashMap<>();

	private record PropDiscSpec(float cx, float cy, float cz, float radius) {
	}

	private UavWorldRenderer() {
	}

	public static void renderWorldUavs(
		LevelRenderContext ctx,
		ClientWorldState worldState,
		UavAssetRegistry uavAssets,
		OrdnanceAssetRegistry ordnanceAssets
	) {
		if (ctx == null || worldState == null) {
			return;
		}
		var camState = ctx.levelState().cameraRenderState;
		Vec3 cam = camState.pos;
		float partialTick = Math.clamp(ctx.levelState().worldPartialTicks, 0.0f, 1.0f);
		long frameNs = Sector0WorldRenderer.frameTimeNs();
		Minecraft mc = Minecraft.getInstance();
		ClientLevel level = mc != null ? mc.level : null;
		boolean flirActive = Sector0ClientMod.opticsState().isFlirActive()
			|| UavCameraState.shared().isFlirActive();
		SubmitNodeCollector collector = ctx.submitNodeCollector();
		renderWorldUavs(
			ctx.poseStack(),
			collector,
			collector.order(1),
			worldState,
			uavAssets,
			ordnanceAssets,
			cam,
			partialTick,
			frameNs,
			flirActive,
			level
		);
	}

	public static void renderWorldUavs(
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
		ClientLevel level
	) {
		if (poseStack == null || collector == null || worldState == null || cam == null) {
			return;
		}
		UavAssetRegistry uavReg = uavAssets != null ? uavAssets : UavAssetRegistry.shared();
		OrdnanceAssetRegistry ordReg = ordnanceAssets != null ? ordnanceAssets : OrdnanceAssetRegistry.shared();
		long nowMs = System.currentTimeMillis();

		for (UavLauncherClientState launcher : worldState.uavLaunchers()) {
			renderLauncher(poseStack, collector, worldState, launcher, uavReg, cam, frameNs, nowMs, flirActive, level);
		}
		for (UavClientEntity uav : worldState.activeUavs()) {
			if (UavCameraState.shared().isCameraAttachedTo(uav.uavId())) {
				continue;
			}
			renderActiveUav(poseStack, collector, translucentOrder, uav, uavReg, ordReg, cam, frameNs, flirActive, level);
		}
		for (RatoJettisonDebris debris : worldState.ratoDebris()) {
			renderRatoDebris(poseStack, collector, debris, uavReg, cam, partialTick, flirActive, level);
		}
		for (ActiveGrenade grenade : worldState.activeGrenades()) {
			renderActiveGrenade(poseStack, collector, grenade, ordReg, cam, partialTick, flirActive, level);
		}
		for (ActiveUavDrop drop : worldState.activeUavDrops()) {
			renderActiveUavDrop(poseStack, collector, drop, ordReg, cam, partialTick, flirActive, level);
		}
	}

	/**
	 * Computes a rigid right-handed transform ({@code det = +1}, in meters) locating a child
	 * {@link GeoModel}'s origin at parent bone {@code mountBoneName} after translating the
	 * parent bone by {@code slideGeoZ} units in its local geo coordinates.
	 */
	public static Matrix4f computeMountMatrixMeters(
		GeoModel geo,
		float unitsPerMeter,
		String mountBoneName,
		float slideGeoZ
	) {
		Objects.requireNonNull(geo, "geo");
		Objects.requireNonNull(mountBoneName, "mountBoneName");
		float u = Float.isFinite(unitsPerMeter) && unitsPerMeter > 0.0f
			? unitsPerMeter
			: UavAssetRegistry.UAV_UNITS_PER_METER;
		GeoBone mountBone = geo.findBone(mountBoneName).orElse(null);
		if (mountBone == null) {
			return new Matrix4f();
		}
		Map<String, BoneMotion> motions = Math.abs(slideGeoZ) > 1e-6f
			? Map.of(mountBoneName, new BoneMotion(0.0f, 0.0f, slideGeoZ, 0.0f, 0.0f, 0.0f))
			: Map.of();
		Map<String, Matrix4f> solved = EquipmentWorldRenderer.resolveEquipmentBones(geo, u, motions);
		Matrix4f boneMat = solved.get(mountBoneName);
		if (boneMat == null) {
			return new Matrix4f();
		}

		float[] pivot = mountBone.pivot();
		Vector3f posM = boneMat.transformPosition(new Vector3f(pivot[0], pivot[1], pivot[2]));
		// Strip 1/u and the left X-reflection so the child GeoModel's own X-reflection produces det = +1.
		Matrix3f rot = new Matrix3f(boneMat).scale(u);
		Matrix3f rightFlipX = new Matrix3f().scaling(-1.0f, 1.0f, 1.0f);
		rot.mul(rightFlipX);

		Matrix4f mountMat = new Matrix4f().set(rot);
		mountMat.setTranslation(posM.x, posM.y, posM.z);
		return mountMat;
	}

	public static Set<String> computeHiddenBones(String specId, GeoModel geo, int flags) {
		if (specId == null || geo == null) {
			return Set.of();
		}
		Set<String> hidden = new HashSet<>();
		switch (specId) {
			case UavAssetRegistry.ID_SHAHED_136 -> {
				if ((flags & Sector0Flags.UAV_FLAG_RATO_ATTACHED) == 0) {
					addBoneWithDescendants(geo, "rato_booster", hidden);
				}
				if ((flags & Sector0Flags.UAV_FLAG_WING_LEFT_DESTROYED) != 0) {
					addBoneWithDescendants(geo, "wing_left", hidden);
				}
				if ((flags & Sector0Flags.UAV_FLAG_WING_RIGHT_DESTROYED) != 0) {
					addBoneWithDescendants(geo, "wing_right", hidden);
				}
			}
			case UavAssetRegistry.ID_RQ20_PUMA -> {
				if ((flags & Sector0Flags.UAV_FLAG_WING_LEFT_DESTROYED) != 0) {
					addBoneWithDescendants(geo, "wing_left", hidden);
				}
				if ((flags & Sector0Flags.UAV_FLAG_WING_RIGHT_DESTROYED) != 0) {
					addBoneWithDescendants(geo, "wing_right", hidden);
				}
			}
			case UavAssetRegistry.ID_LANCET_3 -> {
				if ((flags & Sector0Flags.UAV_FLAG_WING_LEFT_DESTROYED) != 0) {
					addBoneWithDescendants(geo, "front_wings", hidden);
				}
				if ((flags & Sector0Flags.UAV_FLAG_WING_RIGHT_DESTROYED) != 0) {
					addBoneWithDescendants(geo, "rear_wings", hidden);
				}
			}
			case UavAssetRegistry.ID_FPV_QUAD_10 -> {
				if ((flags & Sector0Flags.UAV_FLAG_FIBER_OPTIC) != 0) {
					addBoneWithDescendants(geo, "vtx_antenna", hidden);
				}
			}
			default -> {
			}
		}
		return hidden.isEmpty() ? Set.of() : Set.copyOf(hidden);
	}

	public static Set<String> computeHiddenBones(
		String specId,
		GeoModel geo,
		int flags,
		UavFlightPhase phase,
		float remainingFuelS
	) {
		Set<String> base = computeHiddenBones(specId, geo, flags);
		if (UavAssetRegistry.ID_MAVIC_3T.equals(specId)
			&& geo != null
			&& phase == UavFlightPhase.GROUNDED_IDLE
			&& (!Float.isFinite(remainingFuelS) || remainingFuelS <= 0.0f)) {
			Set<String> hidden = new HashSet<>(base);
			addBoneWithDescendants(geo, "battery", hidden);
			return Set.copyOf(hidden);
		}
		return base;
	}

	/**
	 * Resolves stabilized local {@code gimbal_yaw} and {@code gimbal_pitch} bone rotations for
	 * {@code rq20_puma} so its camera looks along world {@code (worldGimbalYawRad, worldGimbalPitchRad)}
	 * while compensating for airframe roll, pitch, and yaw.
	 */
	public static Map<String, BoneMotion> computePumaGimbalMotions(
		float airframeYawRad,
		float airframePitchRad,
		float airframeRollRad,
		float worldGimbalYawRad,
		float worldGimbalPitchRad
	) {
		Quaternionf airframeRot = InterpolationMath.chassisRotationYXZ(
			airframeYawRad, airframePitchRad, airframeRollRad
		);
		return computePumaGimbalMotions(airframeRot, worldGimbalYawRad, worldGimbalPitchRad);
	}

	private static Map<String, BoneMotion> computePumaGimbalMotions(
		Quaternionf airframeRot,
		float worldGimbalYawRad,
		float worldGimbalPitchRad
	) {
		float cp = (float) Math.cos(worldGimbalPitchRad);
		Vector3f worldLook = new Vector3f(
			(float) -Math.sin(worldGimbalYawRad) * cp,
			(float) Math.sin(worldGimbalPitchRad),
			(float) -Math.cos(worldGimbalYawRad) * cp
		);
		Vector3f localLook = airframeRot.conjugate(new Quaternionf()).transform(worldLook);
		float localYawRad = (float) Math.atan2(-localLook.x, -localLook.z);
		float horiz = (float) Math.hypot(localLook.x, localLook.z);
		float localPitchRad = horiz > 1e-5f
			? (float) Math.atan2(localLook.y, horiz)
			: (localLook.y >= 0.0f ? (float) (Math.PI * 0.5) : (float) (-Math.PI * 0.5));
		// Negate Y inside geo-space BoneMotion because EquipmentWorldRenderer conjugates by X-mirror.
		return Map.of(
			"gimbal_yaw", new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, -localYawRad, 0.0f),
			"gimbal_pitch", new BoneMotion(0.0f, 0.0f, 0.0f, localPitchRad, 0.0f, 0.0f)
		);
	}

	public static Map<String, BoneMotion> computeMavicArmMotions(float fold01) {
		float f = Float.isFinite(fold01) ? Math.clamp(fold01, 0.0f, 1.0f) : 0.0f;
		if (f <= 1e-5f) {
			return Map.of();
		}
		float front = (float) Math.toRadians(125.0) * f;
		float rear = (float) Math.toRadians(135.0) * f;
		return Map.of(
			"arm_fl", new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, -front, 0.0f),
			"arm_fr", new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, front, 0.0f),
			"arm_rl", new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, rear, 0.0f),
			"arm_rr", new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, -rear, 0.0f)
		);
	}

	/**
	 * Computes world orientation for falling drops and thrown grenades. In our ordnance models,
	 * nose/fuze-bottom points along local {@code -Y}, so {@code hedp_drop_mun} returns identity
	 * to stay strictly vertical ({@code -90 deg} nose-down).
	 */
	public static Quaternionf computeDropOrientation(
		String ordnanceId,
		float vx,
		float vy,
		float vz,
		float ageSeconds
	) {
		if (OrdnanceAssetRegistry.ID_HEDP_DROP_MUN.equals(ordnanceId)) {
			return new Quaternionf();
		}
		float speedSq = vx * vx + vy * vy + vz * vz;
		if (OrdnanceAssetRegistry.ID_VOG_17_DROP.equals(ordnanceId)) {
			if (!Float.isFinite(speedSq) || speedSq < 0.06f) {
				return new Quaternionf();
			}
			float inv = 1.0f / (float) Math.sqrt(speedSq);
			return new Quaternionf().rotationTo(0.0f, -1.0f, 0.0f, vx * inv, vy * inv, vz * inv);
		}
		float age = Float.isFinite(ageSeconds) ? Math.max(0.0f, ageSeconds) : 0.0f;
		if (!Float.isFinite(speedSq) || speedSq < 0.05f) {
			return new Quaternionf().rotateZ((float) (Math.PI * 0.5));
		}
		return new Quaternionf().rotationYXZ(age * 5.2f, age * 3.7f, age * 2.1f);
	}

	public static int launcherLedArgb(int state, long nowMs) {
		return switch (state) {
			case UavLauncherClientState.STATE_ARMED -> 0xFF38E860;
			case UavLauncherClientState.STATE_FIRING -> 0xFF56FC88;
			case UavLauncherClientState.STATE_RELOADING ->
				((nowMs / 250L) & 1L) == 0L ? 0xFFF0B838 : 0xFF5A4410;
			default -> 0xFFE84038;
		};
	}

	private static void renderLauncher(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		ClientWorldState worldState,
		UavLauncherClientState launcher,
		UavAssetRegistry uavReg,
		Vec3 cam,
		long frameNs,
		long nowMs,
		boolean flirActive,
		ClientLevel level
	) {
		UavAssets launcherAssets = uavReg.tryGet(launcher.specId()).orElse(null);
		if (launcherAssets == null) {
			return;
		}
		double[] pos = launcher.pos();
		float yawRad = launcher.interpolatedYawRad(frameNs);
		boolean isLancetCat = UavAssetRegistry.ID_LANCET_3_CATAPULT.equals(launcher.specId());
		float slideDurS = launcherAssets.railSlideDurationS() > 0.0f
			? launcherAssets.railSlideDurationS()
			: (isLancetCat ? 0.22f : 0.275f);
		float slideGeoZ = -launcher.firingSlideFraction(slideDurS) * launcherAssets.railSlideLengthU();
		Map<String, BoneMotion> launcherMotions = Math.abs(slideGeoZ) > 1e-5f
			? Map.of("drone_mount", new BoneMotion(0.0f, 0.0f, slideGeoZ, 0.0f, 0.0f, 0.0f))
			: Map.of();
		Map<String, Matrix4f> launcherBones = EquipmentWorldRenderer.resolveEquipmentBones(
			launcherAssets.geo(), launcherAssets.unitsPerMeter(), launcherMotions
		);

		int light = flirActive
			? LightCoordsUtil.FULL_BRIGHT
			: Sector0WorldRenderer.sampleWorldLight(level, pos[0], pos[1] + 0.8, pos[2]);
		int bodyTint = flirActive ? ThermalGlowColor.fromHeat(0.12f) : 0xFFFFFFFF;
		int controlTint = flirActive ? ThermalGlowColor.fromHeat(0.24f) : bodyTint;

		poseStack.pushPose();
		poseStack.translate(pos[0] - cam.x, pos[1] - cam.y, pos[2] - cam.z);
		poseStack.rotate(new Quaternionf().rotationY(yawRad));

		submitGeoModel(
			poseStack, collector, launcherAssets.geo(), launcherAssets.textureId(),
			launcherAssets.unitsPerMeter(), launcherBones, Set.of(), light, bodyTint, "control_box", controlTint
		);

		if (UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL.equals(launcher.specId())) {
			emitShahedControlBoxLed(poseStack, collector, launcherBones, launcherLedArgb(launcher.state(), nowMs));
		}

		boolean armed = launcher.state() == UavLauncherClientState.STATE_ARMED;
		boolean firingSlideVisible = launcher.isFiringSlideActive(slideDurS)
			&& !hasLiveLaunchedUav(worldState, launcher.launcherId(), frameNs);
		if (armed || firingSlideVisible) {
			String childId = isLancetCat ? UavAssetRegistry.ID_LANCET_3 : UavAssetRegistry.ID_SHAHED_136;
			UavAssets droneAssets = uavReg.tryGet(childId).orElse(null);
			if (droneAssets != null) {
				Matrix4f mountMat = computeMountMatrixMeters(
					launcherAssets.geo(), launcherAssets.unitsPerMeter(), "drone_mount", slideGeoZ
				);
				Map<String, Matrix4f> droneBones = EquipmentWorldRenderer.resolveEquipmentBones(
					droneAssets.geo(), droneAssets.unitsPerMeter(), Map.of()
				);
				int droneTint = flirActive ? ThermalGlowColor.fromHeat(0.16f) : 0xFFFFFFFF;
				poseStack.pushPose();
				applyRigidTransform(poseStack, mountMat);
				submitGeoModel(
					poseStack, collector, droneAssets.geo(), droneAssets.textureId(),
					droneAssets.unitsPerMeter(), droneBones, Set.of(), light, droneTint, null, droneTint
				);
				poseStack.popPose();
			}
		}

		poseStack.popPose();
	}

	private static boolean hasLiveLaunchedUav(ClientWorldState worldState, int launcherId, long frameNs) {
		for (UavClientEntity uav : worldState.activeUavs()) {
			if (uav.ownerLauncherId() == launcherId && (frameNs - uav.spawnTimeNs()) < LIVE_LAUNCH_DEDUP_NS) {
				return true;
			}
		}
		return false;
	}

	private static void renderActiveUav(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		OrderedSubmitNodeCollector translucentOrder,
		UavClientEntity entity,
		UavAssetRegistry uavReg,
		OrdnanceAssetRegistry ordReg,
		Vec3 cam,
		long frameNs,
		boolean flirActive,
		ClientLevel level
	) {
		UavAssets uavAssets = uavReg.tryGet(entity.specId()).orElse(null);
		if (uavAssets == null) {
			return;
		}
		UavSnapshotBracket bracket = entity.sampleAtFrameNs(frameNs);
		UavStateEntry prev = bracket.prev();
		UavStateEntry curr = bracket.next();
		float alpha = bracket.alpha();

		double x = InterpolationMath.lerp(prev.pos()[0], curr.pos()[0], alpha);
		double y = InterpolationMath.lerp(prev.pos()[1], curr.pos()[1], alpha);
		double z = InterpolationMath.lerp(prev.pos()[2], curr.pos()[2], alpha);
		Quaternionf prevRot = InterpolationMath.chassisRotationYXZ(prev.yawRad(), prev.pitchRad(), prev.rollRad());
		Quaternionf nextRot = InterpolationMath.chassisRotationYXZ(curr.yawRad(), curr.pitchRad(), curr.rollRad());
		Quaternionf bodyRot = new Quaternionf(prevRot).slerp(nextRot, alpha).normalize();
		float elevonL = InterpolationMath.lerp(prev.elevonLeftRad(), curr.elevonLeftRad(), alpha);
		float elevonR = InterpolationMath.lerp(prev.elevonRightRad(), curr.elevonRightRad(), alpha);
		float gimbalYaw = InterpolationMath.lerpAngleRad(prev.gimbalYawRad(), curr.gimbalYawRad(), alpha);
		float gimbalPitch = InterpolationMath.lerp(prev.gimbalPitchRad(), curr.gimbalPitchRad(), alpha);
		float propRpm = InterpolationMath.lerp(prev.propRpm(), curr.propRpm(), alpha);
		float propPhaseRad = entity.propPhaseAtNs(frameNs);

		Map<String, BoneMotion> motions = buildActiveUavMotions(
			uavAssets.id(), bodyRot, elevonL, elevonR, gimbalYaw, gimbalPitch, propPhaseRad
		);
		Map<String, Matrix4f> uavBones = EquipmentWorldRenderer.resolveEquipmentBones(
			uavAssets.geo(), uavAssets.unitsPerMeter(), motions
		);
		Set<String> hidden = computeHiddenBones(
			uavAssets.id(), uavAssets.geo(), curr.flags(), curr.flightPhase(), curr.remainingFuelS()
		);

		int light = flirActive
			? LightCoordsUtil.FULL_BRIGHT
			: Sector0WorldRenderer.sampleWorldLight(level, x, y, z);
		int bodyTint = flirActive
			? ThermalGlowColor.fromHeat(
				UavAssetRegistry.ID_SHAHED_136.equals(uavAssets.id()) ? 0.14f : uavAssets.flirHeat() * 0.72f
			)
			: 0xFFFFFFFF;
		int hotTint = flirActive ? ThermalGlowColor.fromHeat(uavAssets.flirHeat()) : 0xFFFFFFFF;

		poseStack.pushPose();
		poseStack.translate(x - cam.x, y - cam.y, z - cam.z);
		poseStack.rotate(bodyRot);

		submitGeoModel(
			poseStack, collector, uavAssets.geo(), uavAssets.textureId(),
			uavAssets.unitsPerMeter(), uavBones, hidden, light, bodyTint, uavAssets.flirHotBone(), hotTint
		);

		renderAttachedPayloads(poseStack, collector, entity, curr, uavAssets, ordReg, light, bodyTint);

		if (translucentOrder != null && propRpm > PROP_BLUR_RPM_THRESHOLD) {
			submitPropellerBlurDiscs(poseStack, translucentOrder, uavAssets, uavBones, hidden, flirActive, light);
		}

		poseStack.popPose();
	}

	private static Map<String, BoneMotion> buildActiveUavMotions(
		String specId,
		Quaternionf airframeRot,
		float elevonL,
		float elevonR,
		float gimbalYaw,
		float gimbalPitch,
		float propPhaseRad
	) {
		Map<String, BoneMotion> motions = new HashMap<>();
		switch (specId) {
			case UavAssetRegistry.ID_SHAHED_136, UavAssetRegistry.ID_LANCET_3 -> {
				motions.put("propeller", new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, propPhaseRad));
				motions.put("elevon_left", new BoneMotion(0.0f, 0.0f, 0.0f, -elevonL, 0.0f, 0.0f));
				motions.put("elevon_right", new BoneMotion(0.0f, 0.0f, 0.0f, -elevonR, 0.0f, 0.0f));
			}
			case UavAssetRegistry.ID_RQ20_PUMA -> {
				motions.put("propeller", new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, propPhaseRad));
				motions.putAll(computePumaGimbalMotions(airframeRot, gimbalYaw, gimbalPitch));
			}
			case UavAssetRegistry.ID_FPV_QUAD_10 -> {
				putQuadRotorMotions(motions, propPhaseRad);
				float camDelta = gimbalPitch - FPV_REST_CAM_TILT_RAD;
				motions.put("fpv_cam", new BoneMotion(0.0f, 0.0f, 0.0f, camDelta, 0.0f, 0.0f));
			}
			case UavAssetRegistry.ID_MAVIC_3T -> {
				putQuadRotorMotions(motions, propPhaseRad);
				float clampedPitch = Math.clamp(gimbalPitch, (float) (-Math.PI * 0.5), (float) Math.toRadians(15.0));
				motions.put("gimbal_pitch", new BoneMotion(0.0f, 0.0f, 0.0f, clampedPitch, 0.0f, 0.0f));
			}
			default -> {
			}
		}
		return motions;
	}

	private static void putQuadRotorMotions(Map<String, BoneMotion> motions, float propPhaseRad) {
		motions.put("rotor_fl", new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, -propPhaseRad, 0.0f));
		motions.put("rotor_fr", new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, propPhaseRad, 0.0f));
		motions.put("rotor_rl", new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, propPhaseRad, 0.0f));
		motions.put("rotor_rr", new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, -propPhaseRad, 0.0f));
	}

	private static void renderAttachedPayloads(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		UavClientEntity entity,
		UavStateEntry curr,
		UavAssets uavAssets,
		OrdnanceAssetRegistry ordReg,
		int light,
		int tintArgb
	) {
		if (UavAssetRegistry.ID_FPV_QUAD_10.equals(uavAssets.id())) {
			if ((curr.flags() & Sector0Flags.UAV_FLAG_PAYLOAD_ATTACHED) != 0 && !entity.payloadId().isEmpty()) {
				OrdnanceAssets warhead = ordReg.tryGet(entity.payloadId()).orElse(null);
				if (warhead != null) {
					Matrix4f mountMat = computeMountMatrixMeters(
						uavAssets.geo(), uavAssets.unitsPerMeter(), "payload_mount", 0.0f
					);
					poseStack.pushPose();
					applyRigidTransform(poseStack, mountMat);
					submitOrdnanceModel(poseStack, collector, warhead, Set.of(), light, tintArgb);
					poseStack.popPose();
				}
			}
			if ((curr.flags() & Sector0Flags.UAV_FLAG_FIBER_OPTIC) != 0) {
				OrdnanceAssets spool = ordReg.tryGet(OrdnanceAssetRegistry.ID_FIBER_SPOOL_MODULE).orElse(null);
				if (spool != null) {
					Matrix4f mountMat = computeMountMatrixMeters(
						uavAssets.geo(), uavAssets.unitsPerMeter(), "spool_mount", 0.0f
					);
					poseStack.pushPose();
					applyRigidTransform(poseStack, mountMat);
					submitOrdnanceModel(poseStack, collector, spool, Set.of(), light, tintArgb);
					poseStack.popPose();
				}
			}
		} else if (UavAssetRegistry.ID_MAVIC_3T.equals(uavAssets.id())) {
			int drops = entity.remainingDrops();
			String dropId = entity.loadedPayloadId();
			if (drops > 0 && !dropId.isEmpty()) {
				OrdnanceAssets dropOrd = ordReg.tryGet(dropId).orElse(null);
				if (dropOrd != null) {
					Matrix4f mountMat = computeMountMatrixMeters(
						uavAssets.geo(), uavAssets.unitsPerMeter(), "drop_mount", 0.0f
					);
					float maxGeoY = ordnanceYBoundsU(dropOrd)[1];
					float ordU = dropOrd.meta().unitsPerMeter();
					float hangShiftY = -((maxGeoY * DROP_ATTACHED_SCALE) / ordU + 0.14f / uavAssets.unitsPerMeter());
					int visualCount = Math.min(drops, 2);
					float spacingM = visualCount == 2 ? 0.032f : 0.0f;

					poseStack.pushPose();
					applyRigidTransform(poseStack, mountMat);
					for (int i = 0; i < visualCount; i++) {
						float offsetX = visualCount == 2 ? (i == 0 ? -spacingM : spacingM) : 0.0f;
						poseStack.pushPose();
						poseStack.translate(offsetX, hangShiftY, 0.0f);
						poseStack.scale(DROP_ATTACHED_SCALE, DROP_ATTACHED_SCALE, DROP_ATTACHED_SCALE);
						submitOrdnanceModel(poseStack, collector, dropOrd, GRENADE_LIVE_HIDDEN_BONES, light, tintArgb);
						poseStack.popPose();
					}
					poseStack.popPose();
				}
			}
		}
	}

	private static void renderRatoDebris(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		RatoJettisonDebris debris,
		UavAssetRegistry uavReg,
		Vec3 cam,
		float partialTick,
		boolean flirActive,
		ClientLevel level
	) {
		UavAssets shahed = uavReg.tryGet(UavAssetRegistry.ID_SHAHED_136).orElse(null);
		if (shahed == null) {
			return;
		}
		GeoBone ratoBone = shahed.geo().findBone("rato_booster").orElse(null);
		if (ratoBone == null || ratoBone.quads().isEmpty()) {
			return;
		}
		Map<String, Matrix4f> bones = EquipmentWorldRenderer.resolveEquipmentBones(
			shahed.geo(), shahed.unitsPerMeter(), Map.of()
		);
		Matrix4f ratoMat = bones.get("rato_booster");
		if (ratoMat == null) {
			return;
		}
		double dx = InterpolationMath.lerp(debris.prevX(), debris.x(), partialTick);
		double dy = InterpolationMath.lerp(debris.prevY(), debris.y(), partialTick);
		double dz = InterpolationMath.lerp(debris.prevZ(), debris.z(), partialTick);
		float tumbleX = InterpolationMath.lerpAngleRad(debris.prevRotXRad(), debris.rotXRad(), partialTick);
		float cool01 = Math.clamp(debris.ageSeconds() / 4.0f, 0.0f, 1.0f);
		int tint = flirActive ? ThermalGlowColor.fromHeat(InterpolationMath.lerp(0.75f, 0.18f, cool01)) : 0xFFFFFFFF;
		int light = flirActive
			? LightCoordsUtil.FULL_BRIGHT
			: Sector0WorldRenderer.sampleWorldLight(level, dx, dy, dz);
		float[] pivot = ratoBone.pivot();
		float invU = 1.0f / shahed.unitsPerMeter();

		poseStack.pushPose();
		poseStack.translate(dx - cam.x, dy - cam.y, dz - cam.z);
		poseStack.rotate(InterpolationMath.chassisRotationYXZ(debris.yawRad(), tumbleX, 0.0f));
		poseStack.translate(pivot[0] * invU, -pivot[1] * invU, -pivot[2] * invU);
		submitSingleBone(poseStack, collector, shahed.textureId(), shahed.unitsPerMeter(), ratoBone, ratoMat, light, tint);
		poseStack.popPose();
	}

	private static void renderActiveGrenade(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		ActiveGrenade grenade,
		OrdnanceAssetRegistry ordReg,
		Vec3 cam,
		float partialTick,
		boolean flirActive,
		ClientLevel level
	) {
		OrdnanceAssets ord = ordReg.tryGet(grenade.grenadeId()).orElse(null);
		if (ord == null) {
			return;
		}
		double gx = InterpolationMath.lerp(grenade.prevX(), grenade.x(), partialTick);
		double gy = InterpolationMath.lerp(grenade.prevY(), grenade.y(), partialTick);
		double gz = InterpolationMath.lerp(grenade.prevZ(), grenade.z(), partialTick);
		float age = grenade.ageSeconds() + partialTick * 0.05f;
		Quaternionf rot = computeDropOrientation(
			grenade.grenadeId(), grenade.vx(), grenade.vy(), grenade.vz(), age
		);
		float[] yBounds = ordnanceYBoundsU(ord);
		float midYM = ((yBounds[0] + yBounds[1]) * 0.5f) / ord.meta().unitsPerMeter();
		int light = flirActive
			? LightCoordsUtil.FULL_BRIGHT
			: Sector0WorldRenderer.sampleWorldLight(level, gx, gy, gz);
		int tint = flirActive ? ThermalGlowColor.fromHeat(0.24f) : 0xFFFFFFFF;

		poseStack.pushPose();
		poseStack.translate(gx - cam.x, gy - cam.y, gz - cam.z);
		poseStack.rotate(rot);
		poseStack.translate(0.0f, -midYM * GRENADE_THROWN_SCALE, 0.0f);
		poseStack.scale(GRENADE_THROWN_SCALE, GRENADE_THROWN_SCALE, GRENADE_THROWN_SCALE);
		submitOrdnanceModel(poseStack, collector, ord, GRENADE_LIVE_HIDDEN_BONES, light, tint);
		poseStack.popPose();
	}

	private static void renderActiveUavDrop(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		ActiveUavDrop drop,
		OrdnanceAssetRegistry ordReg,
		Vec3 cam,
		float partialTick,
		boolean flirActive,
		ClientLevel level
	) {
		OrdnanceAssets ord = ordReg.tryGet(drop.ordnanceId()).orElse(null);
		if (ord == null) {
			return;
		}
		double dx = InterpolationMath.lerp(drop.prevX(), drop.x(), partialTick);
		double dy = InterpolationMath.lerp(drop.prevY(), drop.y(), partialTick);
		double dz = InterpolationMath.lerp(drop.prevZ(), drop.z(), partialTick);
		float age = drop.ageSeconds() + partialTick * 0.05f;
		Quaternionf rot = computeDropOrientation(
			drop.ordnanceId(), drop.vx(), drop.vy(), drop.vz(), age
		);
		float[] yBounds = ordnanceYBoundsU(ord);
		float midYM = ((yBounds[0] + yBounds[1]) * 0.5f) / ord.meta().unitsPerMeter();
		int light = flirActive
			? LightCoordsUtil.FULL_BRIGHT
			: Sector0WorldRenderer.sampleWorldLight(level, dx, dy, dz);
		int tint = flirActive ? ThermalGlowColor.fromHeat(0.26f) : 0xFFFFFFFF;

		poseStack.pushPose();
		poseStack.translate(dx - cam.x, dy - cam.y, dz - cam.z);
		poseStack.rotate(rot);
		poseStack.translate(0.0f, -midYM * DROP_FLYING_SCALE, 0.0f);
		poseStack.scale(DROP_FLYING_SCALE, DROP_FLYING_SCALE, DROP_FLYING_SCALE);
		submitOrdnanceModel(poseStack, collector, ord, GRENADE_LIVE_HIDDEN_BONES, light, tint);
		poseStack.popPose();
	}

	private static void submitOrdnanceModel(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		OrdnanceAssets ord,
		Set<String> hiddenBones,
		int packedLight,
		int tintArgb
	) {
		Map<String, Matrix4f> boneMats = ORDNANCE_REST_BONES.computeIfAbsent(
			ord.id(),
			ignored -> EquipmentWorldRenderer.resolveEquipmentBones(ord.geo(), ord.meta().unitsPerMeter(), Map.of())
		);
		submitGeoModel(
			poseStack, collector, ord.geo(), ord.textureId(),
			ord.meta().unitsPerMeter(), boneMats, hiddenBones, packedLight, tintArgb, null, tintArgb
		);
	}

	private static void submitGeoModel(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		GeoModel geo,
		Identifier textureId,
		float unitsPerMeter,
		Map<String, Matrix4f> boneMats,
		Set<String> hiddenBones,
		int packedLight,
		int defaultTintArgb,
		String hotBone,
		int hotTintArgb
	) {
		if (boneMats.isEmpty()) {
			return;
		}
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(textureId),
			(pose, vc) -> {
				Matrix4f basePose = pose.pose();
				Matrix3f baseNorm = pose.normal();
				Matrix4f worldMat = new Matrix4f();
				Matrix3f normalMat = new Matrix3f();
				Matrix3f boneRot = new Matrix3f();
				Vector3f pos = new Vector3f();
				Vector3f norm = new Vector3f();
				for (GeoBone bone : geo.bones()) {
					String name = bone.name();
					if (hiddenBones.contains(name) || bone.quads().isEmpty()) {
						continue;
					}
					Matrix4f bm = boneMats.get(name);
					if (bm == null) {
						continue;
					}
					int tint = (hotBone != null && hotBone.equals(name)) ? hotTintArgb : defaultTintArgb;
					worldMat.set(basePose).mul(bm);
					boneRot.set(bm);
					normalMat.set(baseNorm).mul(boneRot).scale(unitsPerMeter);
					Sector0WorldRenderer.emitQuads(vc, bone.quads(), worldMat, normalMat, packedLight, tint, pos, norm);
				}
			}
		);
	}

	private static void submitSingleBone(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Identifier textureId,
		float unitsPerMeter,
		GeoBone bone,
		Matrix4f boneMat,
		int packedLight,
		int tintArgb
	) {
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(textureId),
			(pose, vc) -> {
				Matrix4f worldMat = new Matrix4f(pose.pose()).mul(boneMat);
				Matrix3f normalMat = new Matrix3f(pose.normal()).mul(new Matrix3f(boneMat)).scale(unitsPerMeter);
				Sector0WorldRenderer.emitQuads(
					vc, bone.quads(), worldMat, normalMat, packedLight, tintArgb, new Vector3f(), new Vector3f()
				);
			}
		);
	}

	private static void emitShahedControlBoxLed(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Map<String, Matrix4f> launcherBones,
		int ledArgb
	) {
		Matrix4f controlMat = launcherBones.get("control_box");
		if (controlMat == null) {
			return;
		}
		Identifier whiteTex = resolveSolidWhiteTexture();
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(whiteTex),
			(pose, vc) -> {
				Matrix4f worldMat = new Matrix4f(pose.pose()).mul(controlMat);
				Matrix3f normalMat = new Matrix3f(pose.normal()).mul(new Matrix3f(controlMat))
					.scale(UavAssetRegistry.UAV_UNITS_PER_METER);
				Vector3f pos = new Vector3f();
				Vector3f norm = normalMat.transform(new Vector3f(-1.0f, 0.0f, 0.0f)).normalize();
				float x = -18.04f;
				float[] ys = {8.04f, 7.26f, 7.26f, 8.04f};
				float[] zs = {12.26f, 12.26f, 13.04f, 13.04f};
				for (int i = 0; i < 4; i++) {
					worldMat.transformPosition(pos.set(x, ys[i], zs[i]));
					vc.addVertex(pos.x, pos.y, pos.z, ledArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY,
						LightCoordsUtil.FULL_BRIGHT, norm.x, norm.y, norm.z);
				}
				for (int i = 3; i >= 0; i--) {
					worldMat.transformPosition(pos.set(x, ys[i], zs[i]));
					vc.addVertex(pos.x, pos.y, pos.z, ledArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY,
						LightCoordsUtil.FULL_BRIGHT, -norm.x, -norm.y, -norm.z);
				}
			}
		);
	}

	private static void submitPropellerBlurDiscs(
		PoseStack poseStack,
		OrderedSubmitNodeCollector translucentOrder,
		UavAssets uavAssets,
		Map<String, Matrix4f> boneMats,
		Set<String> hiddenBones,
		boolean flirActive,
		int light
	) {
		boolean isQuad = UavAssetRegistry.ID_FPV_QUAD_10.equals(uavAssets.id())
			|| UavAssetRegistry.ID_MAVIC_3T.equals(uavAssets.id());
		List<String> boneNames = isQuad
			? List.of("rotor_fl", "rotor_fr", "rotor_rl", "rotor_rr")
			: List.of("propeller");
		Identifier whiteTex = resolveSolidWhiteTexture();
		int tint = flirActive ? PROP_BLUR_FLIR_ARGB : PROP_BLUR_ARGB;
		int blurLight = flirActive ? LightCoordsUtil.FULL_BRIGHT : light;

		translucentOrder.submitCustomGeometry(
			poseStack,
			Sector0VfxRenderer.translucentNoDepthWriteQuads(whiteTex),
			(pose, vc) -> {
				Matrix4f basePose = pose.pose();
				Matrix3f baseNorm = pose.normal();
				Matrix4f worldMat = new Matrix4f();
				Matrix3f normalMat = new Matrix3f();
				Vector3f pos = new Vector3f();
				Vector3f norm = new Vector3f();
				for (String name : boneNames) {
					if (hiddenBones.contains(name)) {
						continue;
					}
					GeoBone bone = uavAssets.geo().findBone(name).orElse(null);
					Matrix4f bm = boneMats.get(name);
					if (bone == null || bm == null || bone.quads().isEmpty()) {
						continue;
					}
					PropDiscSpec disc = propDiscSpec(uavAssets.id(), bone, !isQuad);
					if (disc.radius() <= 0.25f) {
						continue;
					}
					worldMat.set(basePose).mul(bm);
					normalMat.set(baseNorm).mul(new Matrix3f(bm)).scale(uavAssets.unitsPerMeter());
					emitOctagonDiscBothSides(
						vc, worldMat, normalMat, disc, !isQuad, blurLight, tint, pos, norm
					);
				}
			}
		);
	}

	private static void emitOctagonDiscBothSides(
		VertexConsumer vc,
		Matrix4f worldMat,
		Matrix3f normalMat,
		PropDiscSpec disc,
		boolean verticalPlaneXY,
		int light,
		int tintArgb,
		Vector3f pos,
		Vector3f norm
	) {
		float[] rx = new float[8];
		float[] ry = new float[8];
		float[] rz = new float[8];
		for (int i = 0; i < 8; i++) {
			double a = i * (Math.PI * 0.25);
			float ca = (float) Math.cos(a) * disc.radius();
			float sa = (float) Math.sin(a) * disc.radius();
			if (verticalPlaneXY) {
				rx[i] = disc.cx() + ca;
				ry[i] = disc.cy() + sa;
				rz[i] = disc.cz();
			} else {
				rx[i] = disc.cx() + ca;
				ry[i] = disc.cy();
				rz[i] = disc.cz() + sa;
			}
		}
		Vector3f localNormal = verticalPlaneXY ? new Vector3f(0.0f, 0.0f, 1.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		normalMat.transform(norm.set(localNormal));
		if (norm.lengthSquared() > 1e-8f) {
			norm.normalize();
		} else {
			norm.set(0.0f, 1.0f, 0.0f);
		}
		for (int s = 0; s < 4; s++) {
			int i0 = s * 2;
			int i1 = i0 + 1;
			int i2 = (i0 + 2) & 7;
			emitDiscQuad(vc, worldMat, disc.cx(), disc.cy(), disc.cz(),
				rx[i0], ry[i0], rz[i0], rx[i1], ry[i1], rz[i1], rx[i2], ry[i2], rz[i2],
				norm.x, norm.y, norm.z, light, tintArgb, pos);
			emitDiscQuad(vc, worldMat, disc.cx(), disc.cy(), disc.cz(),
				rx[i2], ry[i2], rz[i2], rx[i1], ry[i1], rz[i1], rx[i0], ry[i0], rz[i0],
				-norm.x, -norm.y, -norm.z, light, tintArgb, pos);
		}
	}

	private static void emitDiscQuad(
		VertexConsumer vc,
		Matrix4f worldMat,
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		float x2, float y2, float z2,
		float x3, float y3, float z3,
		float nx, float ny, float nz,
		int light,
		int tintArgb,
		Vector3f pos
	) {
		worldMat.transformPosition(pos.set(x0, y0, z0));
		vc.addVertex(pos.x, pos.y, pos.z, tintArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, nx, ny, nz);
		worldMat.transformPosition(pos.set(x1, y1, z1));
		vc.addVertex(pos.x, pos.y, pos.z, tintArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, nx, ny, nz);
		worldMat.transformPosition(pos.set(x2, y2, z2));
		vc.addVertex(pos.x, pos.y, pos.z, tintArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, nx, ny, nz);
		worldMat.transformPosition(pos.set(x3, y3, z3));
		vc.addVertex(pos.x, pos.y, pos.z, tintArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, nx, ny, nz);
	}

	private static PropDiscSpec propDiscSpec(String uavId, GeoBone bone, boolean verticalPlaneXY) {
		return PROP_DISC_CACHE.computeIfAbsent(uavId + ":" + bone.name(), ignored -> {
			float[] pivot = bone.pivot();
			float maxR = 0.0f;
			float sumAxis = 0.0f;
			int count = 0;
			for (BakedQuad q : bone.quads()) {
				for (BakedVertex v : q.vertices()) {
					float dx = v.x() - pivot[0];
					float d2 = verticalPlaneXY ? (v.y() - pivot[1]) : (v.z() - pivot[2]);
					float r = (float) Math.hypot(dx, d2);
					if (r > maxR) {
						maxR = r;
					}
					sumAxis += verticalPlaneXY ? v.z() : v.y();
					count++;
				}
			}
			float avgAxis = count > 0 ? (sumAxis / count) : (verticalPlaneXY ? pivot[2] : pivot[1]);
			return verticalPlaneXY
				? new PropDiscSpec(pivot[0], pivot[1], avgAxis, maxR)
				: new PropDiscSpec(pivot[0], avgAxis, pivot[2], maxR);
		});
	}

	private static float[] ordnanceYBoundsU(OrdnanceAssets ord) {
		return ORDNANCE_Y_BOUNDS_U.computeIfAbsent(ord.id(), ignored -> {
			float minY = Float.POSITIVE_INFINITY;
			float maxY = Float.NEGATIVE_INFINITY;
			for (GeoBone bone : ord.geo().bones()) {
				if (GRENADE_LIVE_HIDDEN_BONES.contains(bone.name())) {
					continue;
				}
				for (BakedQuad q : bone.quads()) {
					for (BakedVertex v : q.vertices()) {
						minY = Math.min(minY, v.y());
						maxY = Math.max(maxY, v.y());
					}
				}
			}
			if (!Float.isFinite(minY) || !Float.isFinite(maxY)) {
				return new float[] {0.0f, 0.0f};
			}
			return new float[] {minY, maxY};
		});
	}

	private static void addBoneWithDescendants(GeoModel geo, String rootBoneName, Set<String> out) {
		if (!out.add(rootBoneName)) {
			return;
		}
		boolean added;
		do {
			added = false;
			for (GeoBone bone : geo.bones()) {
				if (bone.parent() != null && out.contains(bone.parent()) && out.add(bone.name())) {
					added = true;
				}
			}
		} while (added);
	}

	private static void applyRigidTransform(PoseStack poseStack, Matrix4f rigidMat) {
		Vector3f trans = rigidMat.getTranslation(new Vector3f());
		Quaternionf rot = rigidMat.getUnnormalizedRotation(new Quaternionf());
		poseStack.translate(trans.x, trans.y, trans.z);
		poseStack.rotate(rot);
	}

	private static Identifier resolveSolidWhiteTexture() {
		if (Minecraft.getInstance() != null) {
			DecalTextureAtlas atlas = Sector0ClientMod.decalAtlas();
			atlas.ensureUploaded();
			return atlas.solidWhiteTextureId();
		}
		return SOLID_WHITE_TEX;
	}
}
