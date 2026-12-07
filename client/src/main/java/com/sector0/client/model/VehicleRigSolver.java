package com.sector0.client.model;

import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.VehicleSpec.DeployBoneAnimDef;
import com.sector0.client.model.VehicleSpec.DeploySpec;
import com.sector0.client.model.VehicleSpec.PodReloadDef;
import com.sector0.client.model.VehicleSpec.PodReloadMode;
import com.sector0.client.model.VehicleSpec.TrackSideDef;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WheelDef;
import com.sector0.client.model.VehicleSpec.WheelSide;
import com.sector0.client.model.VehicleSpec.WheeledChassisDef;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Resolves {@code .geo.json} bone chains into hull-local meter transforms ({@code diag(-1/u, 1/u, 1/u) * M_geo}).
 * Mirrors {@code crates/sector0_ballistics/src/armor_trace.rs#resolve_geo_bone}.
 */
public final class VehicleRigSolver {
	private static final float CRANE_SWING_DEG = 12.0f;
	private static final float CRANE_LIFT_U = 2.0f;
	private static final float POD_SWAP_LIFT_U = 4.0f;
	private static final float STEERING_WHEEL_MAX_SPIN_DEG = 185.0f;
	private static final float CAB_DOOR_MAX_SWING_DEG = 75.0f;

	private record BoneMotion(
		float offsetX,
		float offsetY,
		float offsetZ,
		float yawY,
		float rotX,
		float rotZ
	) {
		BoneMotion add(float dx, float dy, float dz, float dYawY, float dRotX, float dRotZ) {
			return new BoneMotion(
				offsetX + dx,
				offsetY + dy,
				offsetZ + dz,
				yawY + dYawY,
				rotX + dRotX,
				rotZ + dRotZ
			);
		}
	}

	public record RigPose(
		float turretYawRad,
		float turretPitchRad,
		float rcwsYawRad,
		float rcwsPitchRad,
		float[] leftWheelOffsets,
		float[] rightWheelOffsets,
		float leftTrackDist,
		float rightTrackDist,
		boolean turretDetached,
		float barrelRecoilOffsetU,
		float rcwsRecoilOffsetU,
		float commanderSightYawRad
	) {
		public RigPose {
			leftWheelOffsets = leftWheelOffsets == null ? new float[0] : leftWheelOffsets.clone();
			rightWheelOffsets = rightWheelOffsets == null ? new float[0] : rightWheelOffsets.clone();
		}

		public RigPose(
			float turretYawRad,
			float turretPitchRad,
			float rcwsYawRad,
			float rcwsPitchRad,
			float[] leftWheelOffsets,
			float[] rightWheelOffsets,
			float leftTrackDist,
			float rightTrackDist,
			boolean turretDetached
		) {
			this(
				turretYawRad, turretPitchRad, rcwsYawRad, rcwsPitchRad,
				leftWheelOffsets, rightWheelOffsets, leftTrackDist, rightTrackDist,
				turretDetached, 0.0f, 0.0f, 0.0f
			);
		}

		public RigPose(
			float turretYawRad,
			float turretPitchRad,
			float rcwsYawRad,
			float rcwsPitchRad,
			float[] leftWheelOffsets,
			float[] rightWheelOffsets,
			float leftTrackDist,
			float rightTrackDist,
			boolean turretDetached,
			float barrelRecoilOffsetU,
			float rcwsRecoilOffsetU
		) {
			this(
				turretYawRad, turretPitchRad, rcwsYawRad, rcwsPitchRad,
				leftWheelOffsets, rightWheelOffsets, leftTrackDist, rightTrackDist,
				turretDetached, barrelRecoilOffsetU, rcwsRecoilOffsetU, 0.0f
			);
		}

		@Override
		public float[] leftWheelOffsets() {
			return leftWheelOffsets.clone();
		}

		@Override
		public float[] rightWheelOffsets() {
			return rightWheelOffsets.clone();
		}

		public static RigPose rest() {
			return new RigPose(
				0.0f, 0.0f, 0.0f, 0.0f, new float[0], new float[0], 0.0f, 0.0f, false, 0.0f, 0.0f, 0.0f
			);
		}
	}

	private VehicleRigSolver() {
	}

	public static Map<String, Matrix4f> solveHullLocalBones(GeoModel geo, VehicleSpec spec, RigPose pose) {
		return solveHullLocalBones(geo, spec, pose, 0.0f, 0.0f, 0.0f);
	}

	public static Map<String, Matrix4f> solveHullLocalBones(
		GeoModel geo,
		VehicleSpec spec,
		RigPose pose,
		float deployProgress,
		float steerAngleRad,
		float podReloadProgress
	) {
		return solveHullLocalBones(
			geo, spec, pose, deployProgress, steerAngleRad, podReloadProgress, 0.0f, 0.0f
		);
	}

	public static Map<String, Matrix4f> solveHullLocalBones(
		GeoModel geo,
		VehicleSpec spec,
		RigPose pose,
		float deployProgress,
		float steerAngleRad,
		float podReloadProgress,
		float leftDoorProgress,
		float rightDoorProgress
	) {
		return solveHullLocalBones(
			geo, spec, pose, deployProgress, steerAngleRad, podReloadProgress,
			leftDoorProgress, rightDoorProgress, computeSteeringWheelSpinZRad(spec, steerAngleRad)
		);
	}

	public static Map<String, Matrix4f> solveHullLocalBones(
		GeoModel geo,
		VehicleSpec spec,
		RigPose pose,
		float deployProgress,
		float steerAngleRad,
		float podReloadProgress,
		float leftDoorProgress,
		float rightDoorProgress,
		float steeringWheelSpinZRad
	) {
		Objects.requireNonNull(geo, "geo");
		Objects.requireNonNull(spec, "spec");
		Objects.requireNonNull(pose, "pose");

		float invU = 1.0f / sanitizeUnitsPerMeter(spec.unitsPerMeter());
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);

		Map<String, BoneMotion> boneMotions = buildBoneMotions(
			spec, pose, deployProgress, steerAngleRad, podReloadProgress, leftDoorProgress, rightDoorProgress
		);
		float safeWheelSpinZRad = finiteOrZero(steeringWheelSpinZRad);
		String mainRecoilBone = resolveMainRecoilBone(spec);
		Matrix4f[] geoCache = resolveAllGeoBones(
			geo,
			spec,
			finiteOrZero(pose.turretYawRad()),
			finiteOrZero(pose.turretPitchRad()),
			finiteOrZero(pose.rcwsYawRad()),
			finiteOrZero(pose.rcwsPitchRad()),
			finiteOrZero(pose.barrelRecoilOffsetU()),
			finiteOrZero(pose.rcwsRecoilOffsetU()),
			finiteOrZero(pose.commanderSightYawRad()),
			safeWheelSpinZRad,
			mainRecoilBone,
			boneMotions
		);

		String hideLeft = spec.tracksLeft() != null ? spec.tracksLeft().beltBoneToHide() : null;
		String hideRight = spec.tracksRight() != null ? spec.tracksRight().beltBoneToHide() : null;
		int turretRootIdx = pose.turretDetached() ? geo.boneIndex(spec.turret().yawBone()) : -1;

		List<GeoBone> bones = geo.bones();
		Map<String, Matrix4f> out = new LinkedHashMap<>(bones.size());
		for (int i = 0; i < bones.size(); i++) {
			Matrix4f mGeo = geoCache[i];
			if (mGeo == null) {
				continue;
			}
			String name = bones.get(i).name();
			if (name.equals(hideLeft) || name.equals(hideRight)) {
				continue;
			}
			if (turretRootIdx >= 0 && isInSubtree(geo, i, turretRootIdx)) {
				continue;
			}
			out.put(name, new Matrix4f(mirrorScale).mul(mGeo));
		}
		return out;
	}

	/**
	 * Resolves the turret bone subtree in rest pose, X-mirrored to meters and centered so the
	 * {@code spec.turret().yawBone()} pivot sits at {@code (0, 0, 0)}.
	 */
	public static Map<String, Matrix4f> solveDetachedTurretSubtree(GeoModel geo, VehicleSpec spec) {
		Objects.requireNonNull(geo, "geo");
		Objects.requireNonNull(spec, "spec");

		int turretRootIdx = geo.boneIndex(spec.turret().yawBone());
		if (turretRootIdx < 0) {
			return Map.of();
		}

		float invU = 1.0f / sanitizeUnitsPerMeter(spec.unitsPerMeter());
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);
		Matrix4f[] geoCache = resolveAllGeoBones(
			geo, spec, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, null, Map.of()
		);
		Matrix4f rootGeo = geoCache[turretRootIdx];
		if (rootGeo == null) {
			return Map.of();
		}

		GeoBone rootBone = geo.bones().get(turretRootIdx);
		Vector3f pivotHullM = new Matrix4f(mirrorScale)
			.mul(rootGeo)
			.transformPosition(new Vector3f(rootBone.pivot()));
		Matrix4f recenterMirror = new Matrix4f()
			.translation(-pivotHullM.x, -pivotHullM.y, -pivotHullM.z)
			.mul(mirrorScale);

		String hideLeft = spec.tracksLeft() != null ? spec.tracksLeft().beltBoneToHide() : null;
		String hideRight = spec.tracksRight() != null ? spec.tracksRight().beltBoneToHide() : null;

		List<GeoBone> bones = geo.bones();
		Map<String, Matrix4f> out = new LinkedHashMap<>();
		for (int i = 0; i < bones.size(); i++) {
			Matrix4f mGeo = geoCache[i];
			if (mGeo == null || !isInSubtree(geo, i, turretRootIdx)) {
				continue;
			}
			String name = bones.get(i).name();
			if (name.equals(hideLeft) || name.equals(hideRight)) {
				continue;
			}
			out.put(name, new Matrix4f(recenterMirror).mul(mGeo));
		}
		return out;
	}

	/**
	 * Maps live front-wheel steering angle to local Z steering-wheel spin (up to +/-185 deg at full lock).
	 * Positive {@code steerAngleRad} (right turn) produces positive local Z spin (clockwise right after X-mirror).
	 */
	public static float computeSteeringWheelSpinZRad(VehicleSpec spec, float steerAngleRad) {
		if (spec == null || spec.wheeled() == null || !Float.isFinite(steerAngleRad)) {
			return 0.0f;
		}
		float maxSteerDeg = spec.wheeled().maxSteerDeg();
		if (!Float.isFinite(maxSteerDeg) || maxSteerDeg <= 1e-3f) {
			return 0.0f;
		}
		float maxSteerRad = (float) Math.toRadians(maxSteerDeg);
		float maxSpinRad = (float) Math.toRadians(STEERING_WHEEL_MAX_SPIN_DEG);
		return Math.clamp((steerAngleRad / maxSteerRad) * maxSpinRad, -maxSpinRad, maxSpinRad);
	}

	private static Map<String, BoneMotion> buildBoneMotions(
		VehicleSpec spec,
		RigPose pose,
		float deployProgress,
		float steerAngleRad,
		float podReloadProgress,
		float leftDoorProgress,
		float rightDoorProgress
	) {
		Map<String, BoneMotion> map = new HashMap<>();
		addSideMotions(map, spec.tracksLeft(), pose.leftWheelOffsets, pose.leftTrackDist());
		addSideMotions(map, spec.tracksRight(), pose.rightWheelOffsets, pose.rightTrackDist());
		addWheeledMotions(
			map,
			spec.wheeled(),
			pose.leftWheelOffsets,
			pose.rightWheelOffsets,
			pose.leftTrackDist(),
			pose.rightTrackDist(),
			steerAngleRad
		);
		addDeployMotions(map, spec, deployProgress);
		addPodReloadMotions(map, spec, podReloadProgress);
		addCabDoorMotions(map, leftDoorProgress, rightDoorProgress);
		return map;
	}

	private static void addCabDoorMotions(
		Map<String, BoneMotion> map,
		float leftDoorProgress,
		float rightDoorProgress
	) {
		float leftP = Float.isFinite(leftDoorProgress) ? Math.clamp(leftDoorProgress, 0.0f, 1.0f) : 0.0f;
		if (leftP > 0.0f) {
			addMotion(map, "door_left", 0.0f, 0.0f, 0.0f, (float) Math.toRadians(CAB_DOOR_MAX_SWING_DEG * leftP), 0.0f, 0.0f);
		}
		float rightP = Float.isFinite(rightDoorProgress) ? Math.clamp(rightDoorProgress, 0.0f, 1.0f) : 0.0f;
		if (rightP > 0.0f) {
			addMotion(map, "door_right", 0.0f, 0.0f, 0.0f, (float) Math.toRadians(-CAB_DOOR_MAX_SWING_DEG * rightP), 0.0f, 0.0f);
		}
	}

	private static void addMotion(
		Map<String, BoneMotion> map,
		String bone,
		float dx,
		float dy,
		float dz,
		float yawY,
		float rotX,
		float rotZ
	) {
		if (bone == null || bone.isEmpty()) {
			return;
		}
		BoneMotion existing = map.get(bone);
		map.put(
			bone,
			existing == null
				? new BoneMotion(dx, dy, dz, yawY, rotX, rotZ)
				: existing.add(dx, dy, dz, yawY, rotX, rotZ)
		);
	}

	private static void addSideMotions(
		Map<String, BoneMotion> map,
		TrackSideDef side,
		float[] offsets,
		float trackDist
	) {
		if (side == null) {
			return;
		}
		float dist = finiteOrZero(trackDist);
		float travelUp = Float.isFinite(side.suspensionTravelUp()) ? Math.max(side.suspensionTravelUp(), 0.0f) : 0.0f;
		float travelDown = Float.isFinite(side.suspensionTravelDown()) ? Math.max(side.suspensionTravelDown(), 0.0f) : 0.0f;

		addMotion(map, side.idlerBone(), 0.0f, 0.0f, 0.0f, 0.0f, -dist / sanitizeRadius(side.idlerRadius()), 0.0f);
		addMotion(map, side.sprocketBone(), 0.0f, 0.0f, 0.0f, 0.0f, -dist / sanitizeRadius(side.sprocketRadius()), 0.0f);

		float wheelSpin = -dist / sanitizeRadius(side.roadwheelRadius());
		List<String> wheelBones = side.roadwheelBones();
		for (int i = 0; i < wheelBones.size(); i++) {
			float rawOff = (offsets != null && i < offsets.length) ? offsets[i] : 0.0f;
			float off = Float.isFinite(rawOff) ? Math.clamp(rawOff, -travelDown, travelUp) : 0.0f;
			addMotion(map, wheelBones.get(i), 0.0f, off, 0.0f, 0.0f, wheelSpin, 0.0f);
		}
	}

	private static void addWheeledMotions(
		Map<String, BoneMotion> map,
		WheeledChassisDef wheeled,
		float[] leftOffsets,
		float[] rightOffsets,
		float leftTrackDist,
		float rightTrackDist,
		float steerAngleRad
	) {
		if (wheeled == null) {
			return;
		}
		// Positive steerAngleRad = right/CW turn (-yaw in world => +yaw in X-mirrored .geo.json space).
		float steerGeoY = finiteOrZero(steerAngleRad);
		float leftDist = finiteOrZero(leftTrackDist);
		float rightDist = finiteOrZero(rightTrackDist);
		for (WheelDef wheel : wheeled.wheels()) {
			float[] sideOffsets = wheel.side() == WheelSide.LEFT ? leftOffsets : rightOffsets;
			float sideDist = wheel.side() == WheelSide.LEFT ? leftDist : rightDist;
			int axle = wheel.axleIndex();
			float rawOff = (sideOffsets != null && axle >= 0 && axle < sideOffsets.length) ? sideOffsets[axle] : 0.0f;
			float travelUp = Float.isFinite(wheel.suspensionTravelUp()) ? Math.max(wheel.suspensionTravelUp(), 0.0f) : 0.0f;
			float travelDown = Float.isFinite(wheel.suspensionTravelDown()) ? Math.max(wheel.suspensionTravelDown(), 0.0f) : 0.0f;
			float offY = Float.isFinite(rawOff) ? Math.clamp(rawOff, -travelDown, travelUp) : 0.0f;
			float spinX = -sideDist / sanitizeRadius(wheel.radiusU());
			float yawY = wheel.steerable() ? steerGeoY : 0.0f;
			addMotion(map, wheel.bone(), 0.0f, offY, 0.0f, yawY, spinX, 0.0f);
		}
	}

	private static void addDeployMotions(
		Map<String, BoneMotion> map,
		VehicleSpec spec,
		float deployProgress
	) {
		DeploySpec deploy = spec.deploy();
		float dp = Float.isFinite(deployProgress) ? Math.clamp(deployProgress, 0.0f, 1.0f) : 0.0f;
		if (deploy == null || dp <= 0.0f || deploy.animatedBones().isEmpty()) {
			return;
		}
		String pitchBone = spec.turret().pitchBone();
		for (DeployBoneAnimDef anim : deploy.animatedBones()) {
			float s = smoothstepPhase(dp, anim.phaseStart(), anim.phaseEnd());
			if (s <= 0.0f) {
				continue;
			}
			float[] off = anim.deployedOffsetU();
			float[] rot = anim.deployedRotationDeg();
			boolean isPitchBone = anim.bone().equals(pitchBone);
			// Skip X pitch on turret.pitchBone (HIMARS launcher_boom) so turretPitchRad stays single source of truth.
			float rotX = isPitchBone ? 0.0f : (float) Math.toRadians(finiteOrZero(rot[0]) * s);
			float yawY = (float) Math.toRadians(-finiteOrZero(rot[1]) * s);
			float rotZ = (float) Math.toRadians(-finiteOrZero(rot[2]) * s);
			addMotion(
				map,
				anim.bone(),
				finiteOrZero(off[0]) * s,
				finiteOrZero(off[1]) * s,
				finiteOrZero(off[2]) * s,
				yawY,
				rotX,
				rotZ
			);
		}
	}

	private static void addPodReloadMotions(
		Map<String, BoneMotion> map,
		VehicleSpec spec,
		float podReloadProgress
	) {
		float rp = Float.isFinite(podReloadProgress) ? Math.clamp(podReloadProgress, 0.0f, 1.0f) : 0.0f;
		if (rp <= 0.0f || rp >= 1.0f || spec.indirectFire() == null || spec.indirectFire().podReload() == null) {
			return;
		}
		PodReloadDef podReload = spec.indirectFire().podReload();
		if (podReload.reloadMode() != PodReloadMode.POD_SWAP
			|| podReload.craneBone() == null
			|| podReload.craneBone().isEmpty()) {
			return;
		}
		float swing = (float) Math.sin(rp * Math.PI);
		addMotion(
			map,
			podReload.craneBone(),
			0.0f,
			CRANE_LIFT_U * swing,
			0.0f,
			(float) Math.toRadians(-CRANE_SWING_DEG * swing),
			0.0f,
			0.0f
		);
		if (podReload.podBone() != null && !podReload.podBone().isEmpty()) {
			addMotion(map, podReload.podBone(), 0.0f, POD_SWAP_LIFT_U * swing, 0.0f, 0.0f, 0.0f, 0.0f);
		}
	}

	private static float smoothstepPhase(float progress, float phaseStart, float phaseEnd) {
		float p = Float.isFinite(progress) ? Math.clamp(progress, 0.0f, 1.0f) : 0.0f;
		float start = Float.isFinite(phaseStart) ? Math.clamp(phaseStart, 0.0f, 1.0f) : 0.0f;
		float end = Float.isFinite(phaseEnd) ? Math.clamp(phaseEnd, 0.0f, 1.0f) : 1.0f;
		if (p <= start) {
			return 0.0f;
		}
		if (p >= end || end <= start + 1e-6f) {
			return 1.0f;
		}
		float t = Math.clamp((p - start) / (end - start), 0.0f, 1.0f);
		return t * t * (3.0f - 2.0f * t);
	}

	private static Matrix4f[] resolveAllGeoBones(
		GeoModel geo,
		VehicleSpec spec,
		float tYaw,
		float tPitch,
		float rYaw,
		float rPitch,
		float barrelRecoilU,
		float rcwsRecoilU,
		float commanderSightYaw,
		float steeringWheelSpinZRad,
		String mainRecoilBone,
		Map<String, BoneMotion> wheelMotions
	) {
		int count = geo.bones().size();
		Matrix4f[] cache = new Matrix4f[count];
		boolean[] visiting = new boolean[count];
		for (int i = 0; i < count; i++) {
			resolveGeoBone(
				i, geo, spec, tYaw, tPitch, rYaw, rPitch,
				barrelRecoilU, rcwsRecoilU, commanderSightYaw, steeringWheelSpinZRad, mainRecoilBone,
				wheelMotions, visiting, cache
			);
		}
		return cache;
	}

	private static Matrix4f resolveGeoBone(
		int idx,
		GeoModel geo,
		VehicleSpec spec,
		float tYaw,
		float tPitch,
		float rYaw,
		float rPitch,
		float barrelRecoilU,
		float rcwsRecoilU,
		float commanderSightYaw,
		float steeringWheelSpinZRad,
		String mainRecoilBone,
		Map<String, BoneMotion> wheelMotions,
		boolean[] visiting,
		Matrix4f[] cache
	) {
		if (cache[idx] != null) {
			return cache[idx];
		}
		if (visiting[idx]) {
			return null;
		}
		GeoBone bone = geo.bones().get(idx);
		visiting[idx] = true;

		Matrix4f parentMat;
		if (bone.parent() != null) {
			int parentIdx = geo.boneIndex(bone.parent());
			if (parentIdx < 0) {
				visiting[idx] = false;
				return null;
			}
			parentMat = resolveGeoBone(
				parentIdx, geo, spec, tYaw, tPitch, rYaw, rPitch,
				barrelRecoilU, rcwsRecoilU, commanderSightYaw, steeringWheelSpinZRad, mainRecoilBone,
				wheelMotions, visiting, cache
			);
			if (parentMat == null) {
				visiting[idx] = false;
				return null;
			}
		} else {
			parentMat = new Matrix4f();
		}
		visiting[idx] = false;

		Quaternionf qLive = new Quaternionf();
		String name = bone.name();
		if (name.equals(spec.turret().yawBone())) {
			// World +yaw (CCW, -Z -> -X) mirrors to -yaw in .geo.json space.
			qLive.rotateY(-tYaw);
		}
		if (name.equals(spec.turret().pitchBone())) {
			qLive.rotateX(tPitch);
		}
		if (name.equals(spec.turret().rcwsYawBone())) {
			qLive.rotateY(-rYaw);
		}
		if (name.equals(spec.turret().rcwsPitchBone())) {
			qLive.rotateX(rPitch);
		}
		if (commanderSightYaw != 0.0f && "commander_sight".equals(name)) {
			qLive.rotateY(-commanderSightYaw);
		}

		float offsetX = 0.0f;
		float offsetY = 0.0f;
		float offsetZ = 0.0f;
		BoneMotion motion = wheelMotions.get(name);
		if (motion != null) {
			offsetX = motion.offsetX();
			offsetY = motion.offsetY();
			offsetZ = motion.offsetZ();
			// Apply Y steer/swing before local X spin/pitch so steered wheels spin around their steered axle.
			if (motion.yawY() != 0.0f) {
				qLive.rotateY(motion.yawY());
			}
			if (motion.rotX() != 0.0f) {
				qLive.rotateX(motion.rotX());
			}
			if (motion.rotZ() != 0.0f) {
				qLive.rotateZ(motion.rotZ());
			}
		}

		// Recoil slides rearward along local +Z inside the bone's rotated frame (follows bore elevation).
		float recoilZ = 0.0f;
		if (barrelRecoilU != 0.0f && mainRecoilBone != null && ("barrel".equals(name) || name.equals(mainRecoilBone))) {
			recoilZ = barrelRecoilU;
		} else if (rcwsRecoilU != 0.0f && name.equals(spec.turret().rcwsPitchBone())) {
			recoilZ = rcwsRecoilU;
		}

		float[] pivot = bone.pivot();
		Quaternionf totalRot = qLive.mul(bone.restRotationQuat());
		if (steeringWheelSpinZRad != 0.0f && "steering_wheel".equals(name)) {
			// Post-multiply so steering wheel spins strictly around its 34-deg tilted local Z axis with zero wobble.
			totalRot.rotateZ(steeringWheelSpinZRad);
		}
		Matrix4f local = new Matrix4f()
			.translation(pivot[0] + offsetX, pivot[1] + offsetY, pivot[2] + offsetZ)
			.rotate(totalRot)
			.translate(-pivot[0], -pivot[1], -pivot[2] + recoilZ);
		Matrix4f mat = new Matrix4f(parentMat).mul(local);
		cache[idx] = mat;
		return mat;
	}

	private static String resolveMainRecoilBone(VehicleSpec spec) {
		for (WeaponDef weapon : spec.weapons()) {
			if (weapon.role().hasBarrelRecoil()) {
				return weapon.parentBone();
			}
		}
		return null;
	}

	private static boolean isInSubtree(GeoModel geo, int boneIdx, int rootIdx) {
		int cur = boneIdx;
		int maxDepth = geo.bones().size();
		for (int depth = 0; depth < maxDepth && cur >= 0; depth++) {
			if (cur == rootIdx) {
				return true;
			}
			String parent = geo.bones().get(cur).parent();
			cur = parent == null ? -1 : geo.boneIndex(parent);
		}
		return false;
	}

	private static float sanitizeUnitsPerMeter(float u) {
		return Float.isFinite(u) && u > 0.0f ? u : 16.0f;
	}

	private static float sanitizeRadius(float r) {
		return Float.isFinite(r) ? Math.max(r, 0.1f) : 0.1f;
	}

	private static float finiteOrZero(float v) {
		return Float.isFinite(v) ? v : 0.0f;
	}
}
