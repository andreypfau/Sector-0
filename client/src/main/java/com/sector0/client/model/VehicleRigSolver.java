package com.sector0.client.model;

import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.VehicleSpec.TrackSideDef;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WeaponRole;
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
	private record BoneMotion(float offsetY, float spinX) {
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
		Objects.requireNonNull(geo, "geo");
		Objects.requireNonNull(spec, "spec");
		Objects.requireNonNull(pose, "pose");

		float invU = 1.0f / sanitizeUnitsPerMeter(spec.unitsPerMeter());
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);

		Map<String, BoneMotion> wheelMotions = buildWheelMotions(spec, pose);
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
			mainRecoilBone,
			wheelMotions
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
			geo, spec, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, null, Map.of()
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

	private static Map<String, BoneMotion> buildWheelMotions(VehicleSpec spec, RigPose pose) {
		Map<String, BoneMotion> map = new HashMap<>();
		addSideMotions(map, spec.tracksLeft(), pose.leftWheelOffsets, pose.leftTrackDist());
		addSideMotions(map, spec.tracksRight(), pose.rightWheelOffsets, pose.rightTrackDist());
		return map;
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

		map.put(side.idlerBone(), new BoneMotion(0.0f, -dist / sanitizeRadius(side.idlerRadius())));
		map.put(side.sprocketBone(), new BoneMotion(0.0f, -dist / sanitizeRadius(side.sprocketRadius())));

		float wheelSpin = -dist / sanitizeRadius(side.roadwheelRadius());
		List<String> wheelBones = side.roadwheelBones();
		for (int i = 0; i < wheelBones.size(); i++) {
			float rawOff = (offsets != null && i < offsets.length) ? offsets[i] : 0.0f;
			float off = Float.isFinite(rawOff) ? Math.clamp(rawOff, -travelDown, travelUp) : 0.0f;
			map.put(wheelBones.get(i), new BoneMotion(off, wheelSpin));
		}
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
		String mainRecoilBone,
		Map<String, BoneMotion> wheelMotions
	) {
		int count = geo.bones().size();
		Matrix4f[] cache = new Matrix4f[count];
		boolean[] visiting = new boolean[count];
		for (int i = 0; i < count; i++) {
			resolveGeoBone(
				i, geo, spec, tYaw, tPitch, rYaw, rPitch,
				barrelRecoilU, rcwsRecoilU, commanderSightYaw, mainRecoilBone,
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
				barrelRecoilU, rcwsRecoilU, commanderSightYaw, mainRecoilBone,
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

		float offsetY = 0.0f;
		BoneMotion motion = wheelMotions.get(name);
		if (motion != null) {
			offsetY = motion.offsetY();
			if (motion.spinX() != 0.0f) {
				qLive.rotateX(motion.spinX());
			}
		}

		// Recoil slides rearward along local +Z inside the bone's rotated frame (follows bore elevation).
		float offsetZ = 0.0f;
		if (barrelRecoilU != 0.0f && mainRecoilBone != null && ("barrel".equals(name) || name.equals(mainRecoilBone))) {
			offsetZ = barrelRecoilU;
		} else if (rcwsRecoilU != 0.0f && name.equals(spec.turret().rcwsPitchBone())) {
			offsetZ = rcwsRecoilU;
		}

		float[] pivot = bone.pivot();
		Quaternionf totalRot = qLive.mul(bone.restRotationQuat());
		Matrix4f local = new Matrix4f()
			.translation(pivot[0], pivot[1] + offsetY, pivot[2])
			.rotate(totalRot)
			.translate(-pivot[0], -pivot[1], -pivot[2] + offsetZ);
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
