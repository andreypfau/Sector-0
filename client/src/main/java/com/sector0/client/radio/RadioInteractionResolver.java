package com.sector0.client.radio;

import com.sector0.client.input.VehicleCollisionHelper;
import com.sector0.client.input.VehicleCollisionHelper.WorldObb;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ArmorPlateDef;
import com.sector0.client.model.VehicleSpec.CabRadioDef;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.VehicleClientEntity;
import java.util.List;
import java.util.Locale;
import java.util.Objects;
import java.util.Optional;
import java.util.OptionalDouble;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.joml.Vector4f;

/**
 * Pure-Java 5-tier interaction priority resolver (Spec §9.2), cab {@code radio_panel} OBB picking
 * and viewport projection, {@code ew_jammer_dome} mount-surface/world raycasting, and auto-close
 * safety checks.
 */
public final class RadioInteractionResolver {
	public static final double CAB_RADIO_MAX_DIST_M = 2.6;
	public static final double EW_MOUNT_MAX_DIST_M = 3.8;
	public static final double EW_GROUND_MAX_DIST_M = 3.2;
	public static final double EW_GROUND_MIN_NORMAL_Y = Math.cos(Math.toRadians(35.0));
	public static final double EW_WORLD_INTERACT_MAX_DIST_M = 3.2;
	public static final int EW_MAX_MOUNTED_PER_VEHICLE = 2;

	public static final float EW_HALF_X_M = 0.31f;
	public static final float EW_HALF_Y_M = 0.23f;
	public static final float EW_HALF_Z_M = 0.31f;

	private static final float CAB_PANEL_RAY_INFLATE_M = 0.04f;
	private static final double BROADPHASE_VEHICLE_RADIUS_SQ_M = 144.0;
	private static final float ANCHOR_MIN_POS = 0.08f;
	private static final float ANCHOR_MAX_POS = 0.92f;
	private static final float ANCHOR_MIN_SCALE = 0.10f;
	private static final float ANCHOR_MAX_SCALE = 0.35f;

	public static final ScreenAnchor FALLBACK_ANCHOR = new ScreenAnchor(0.50f, 0.68f, 0.16f);

	public enum RightClickAction {
		NONE,
		OPEN_VEHICLE_RADIO,
		OPEN_TACTICAL_RADIO,
		OPEN_CARRIED_EW_CONFIG,
		OPEN_WORLD_EW_CONFIG,
		FALLBACK_VANILLA_OR_VEHICLE
	}

	public enum InteractFAction {
		NONE,
		ATTACH_EW_TO_VEHICLE,
		PLACE_EW_ON_GROUND,
		PICKUP_WORLD_EW,
		FALLBACK_CAB_DOORS
	}

	public record ScreenAnchor(float xNorm, float yNorm, float scale) {
		public ScreenAnchor {
			if (!Float.isFinite(xNorm) || !Float.isFinite(yNorm) || !Float.isFinite(scale)) {
				xNorm = FALLBACK_ANCHOR.xNorm();
				yNorm = FALLBACK_ANCHOR.yNorm();
				scale = FALLBACK_ANCHOR.scale();
			} else {
				xNorm = Math.clamp(xNorm, ANCHOR_MIN_POS, ANCHOR_MAX_POS);
				yNorm = Math.clamp(yNorm, ANCHOR_MIN_POS, ANCHOR_MAX_POS);
				scale = Math.clamp(scale, ANCHOR_MIN_SCALE, ANCHOR_MAX_SCALE);
			}
		}
	}

	public record RightClickResolution(RightClickAction action, int vehicleId, int jammerId) {
	}

	public record InteractFResolution(InteractFAction action, int vehicleId, int jammerId) {
	}

	public record VehicleMountHit(
		int vehicleId,
		String attachBone,
		float[] attachLocalPosGeo,
		float[] attachLocalNormalGeo,
		double[] worldPos,
		float[] worldNormal,
		float yawRad,
		double distanceM
	) {
		public VehicleMountHit {
			attachBone = Objects.requireNonNull(attachBone, "attachBone");
			attachLocalPosGeo = attachLocalPosGeo.clone();
			attachLocalNormalGeo = attachLocalNormalGeo.clone();
			worldPos = worldPos.clone();
			worldNormal = worldNormal.clone();
		}

		@Override
		public float[] attachLocalPosGeo() {
			return attachLocalPosGeo.clone();
		}

		@Override
		public float[] attachLocalNormalGeo() {
			return attachLocalNormalGeo.clone();
		}

		@Override
		public double[] worldPos() {
			return worldPos.clone();
		}

		@Override
		public float[] worldNormal() {
			return worldNormal.clone();
		}
	}

	private RadioInteractionResolver() {
	}

	/**
	 * Resolves right-click ({@code ПКМ}) priority (Spec §9.2):
	 * 1. Seated in {@code FIRST_PERSON_CAB} aiming at {@code radio_panel} -> {@link RightClickAction#OPEN_VEHICLE_RADIO}.
	 * 2. On foot holding {@code ew_jammer_dome} -> {@link RightClickAction#OPEN_CARRIED_EW_CONFIG}.
	 * 3. On foot holding {@code tactical_radio} -> {@link RightClickAction#OPEN_TACTICAL_RADIO}.
	 * 4. On foot aiming directly at deployed/mounted jammer ({@code <= 3.2 m}) -> {@link RightClickAction#OPEN_WORLD_EW_CONFIG}.
	 * 5. Otherwise -> {@link RightClickAction#FALLBACK_VANILLA_OR_VEHICLE}.
	 */
	public static RightClickResolution resolveRightClick(
		boolean incapacitated,
		boolean seated,
		boolean firstPersonCab,
		int cabVehicleId,
		boolean aimingCabRadioPanel,
		String heldItemId,
		int targetWorldJammerId
	) {
		if (incapacitated) {
			return new RightClickResolution(RightClickAction.NONE, -1, -1);
		}
		if (seated) {
			if (firstPersonCab && cabVehicleId >= 0 && aimingCabRadioPanel) {
				return new RightClickResolution(RightClickAction.OPEN_VEHICLE_RADIO, cabVehicleId, -1);
			}
			return new RightClickResolution(RightClickAction.FALLBACK_VANILLA_OR_VEHICLE, cabVehicleId, -1);
		}
		if (EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(heldItemId)) {
			return new RightClickResolution(RightClickAction.OPEN_CARRIED_EW_CONFIG, -1, 0);
		}
		if (EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(heldItemId)) {
			return new RightClickResolution(RightClickAction.OPEN_TACTICAL_RADIO, -1, -1);
		}
		if (targetWorldJammerId > 0) {
			return new RightClickResolution(RightClickAction.OPEN_WORLD_EW_CONFIG, -1, targetWorldJammerId);
		}
		return new RightClickResolution(RightClickAction.FALLBACK_VANILLA_OR_VEHICLE, -1, -1);
	}

	/**
	 * Resolves {@code F} priority (Spec §9.2):
	 * - Holding {@code ew_jammer_dome} on foot blocks cab doors and attaches to vehicle ({@code <= 3.8 m})
	 *   or places on ground ({@code <= 3.2 m, slope <= 35 deg}).
	 * - Otherwise, aiming at a world/vehicle-mounted jammer ({@code <= 3.2 m}) picks it up before cab doors.
	 * - Otherwise falls back to cab door toggle.
	 */
	public static InteractFResolution resolveInteractF(
		boolean incapacitated,
		boolean seated,
		String heldItemId,
		boolean aimingMountVehicle,
		int mountVehicleId,
		boolean validGroundTarget,
		int targetWorldJammerId
	) {
		if (incapacitated) {
			return new InteractFResolution(InteractFAction.NONE, -1, -1);
		}
		if (!seated && EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(heldItemId)) {
			if (aimingMountVehicle && mountVehicleId >= 0) {
				return new InteractFResolution(InteractFAction.ATTACH_EW_TO_VEHICLE, mountVehicleId, -1);
			}
			if (validGroundTarget) {
				return new InteractFResolution(InteractFAction.PLACE_EW_ON_GROUND, -1, -1);
			}
			if (targetWorldJammerId > 0) {
				return new InteractFResolution(InteractFAction.PICKUP_WORLD_EW, -1, targetWorldJammerId);
			}
			return new InteractFResolution(InteractFAction.NONE, -1, -1);
		}
		if (!seated && targetWorldJammerId > 0) {
			return new InteractFResolution(InteractFAction.PICKUP_WORLD_EW, -1, targetWorldJammerId);
		}
		return new InteractFResolution(InteractFAction.FALLBACK_CAB_DOORS, -1, -1);
	}

	/**
	 * Resolves whether the given player is incapacitated ({@code DOWNED} or {@code DEAD}).
	 */
	public static boolean isIncapacitated(ClientWorldState worldState, int playerEntityId) {
		if (worldState == null) {
			return false;
		}
		if (worldState.localDetailedMedical()
			.filter(m -> m.entityId() == playerEntityId && m.lifeState() != LifeStateKind.ALIVE)
			.isPresent()) {
			return true;
		}
		return worldState.localMedical(playerEntityId)
			.map(m -> m.lifeState() != LifeStateKind.ALIVE)
			.orElse(false);
	}

	/**
	 * Resolves the magnetic EW vehicle-mount preview for an on-foot, alive player holding {@code ew_jammer_dome},
	 * respecting solid block occlusion ({@code maxBlockDistM}).
	 */
	public static Optional<VehicleMountHit> resolvePlacementSilhouette(
		boolean seated,
		boolean incapacitated,
		String heldItemId,
		double eyeX, double eyeY, double eyeZ,
		double dirX, double dirY, double dirZ,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		RadioClientState radioState,
		long frameTimeNs,
		double maxBlockDistM
	) {
		if (seated || incapacitated || !EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(heldItemId)) {
			return Optional.empty();
		}
		return raycastVehicleMountSurface(
			eyeX, eyeY, eyeZ, dirX, dirY, dirZ,
			worldState, assets, radioState, frameTimeNs,
			EW_MOUNT_MAX_DIST_M, maxBlockDistM
		);
	}

	/**
	 * Tests whether the open {@link com.sector0.client.radio.ui.VehicleRadioScreen} must auto-close
	 * immediately (seat exit, switched vehicles, or vehicle knocked out).
	 */
	public static boolean shouldAutoCloseCabRadio(
		boolean seated,
		int openVehicleId,
		int currentVehicleId,
		boolean vehicleKnockedOut
	) {
		return !seated || openVehicleId < 0 || currentVehicleId < 0
			|| currentVehicleId != openVehicleId || vehicleKnockedOut;
	}

	/**
	 * Raycasts from the cab occupant's camera against the live {@code cab_radio} OBB inside {@code FIRST_PERSON_CAB}.
	 */
	public static OptionalDouble raycastCabRadioPanel(
		double eyeX, double eyeY, double eyeZ,
		double dirX, double dirY, double dirZ,
		boolean firstPersonCab,
		InterpolatedVehiclePose pose,
		VehicleSpec spec
	) {
		if (!firstPersonCab || pose == null || spec == null || spec.cabRadio() == null) {
			return OptionalDouble.empty();
		}
		if (!isFiniteVec3(eyeX, eyeY, eyeZ) || !isFiniteVec3(dirX, dirY, dirZ)) {
			return OptionalDouble.empty();
		}
		double lenSq = dirX * dirX + dirY * dirY + dirZ * dirZ;
		if (lenSq < 1e-8) {
			return OptionalDouble.empty();
		}
		double invLen = 1.0 / Math.sqrt(lenSq);
		double ux = dirX * invLen;
		double uy = dirY * invLen;
		double uz = dirZ * invLen;

		CabRadioDef cabRadio = spec.cabRadio();
		Matrix4f boneHullMat = pose.hullBones().get(cabRadio.panelBone());
		if (boneHullMat == null) {
			boneHullMat = pose.hullBones().get(cabRadio.parentBone());
		}
		if (boneHullMat == null) {
			return OptionalDouble.empty();
		}
		WorldObb panelObb = VehicleCollisionHelper.boneGeoBoxToWorld(
			pose, boneHullMat, cabRadio.centerU(), cabRadio.halfExtentsU(), null
		);
		return panelObb.rayIntersect(eyeX, eyeY, eyeZ, ux, uy, uz, CAB_PANEL_RAY_INFLATE_M, CAB_RADIO_MAX_DIST_M);
	}

	/**
	 * Projects a camera-relative cab {@code radio_panel} center and radius to normalized viewport
	 * coordinates clamped strictly within {@code [0.08, 0.92]} and scale {@code [0.10, 0.35]},
	 * returning {@link #FALLBACK_ANCHOR} when behind the camera or non-finite.
	 */
	public static ScreenAnchor projectCabRadioAnchor(
		Vector3f camRelCenter,
		float panelRadiusM,
		Matrix4f viewProj,
		int screenW,
		int screenH
	) {
		if (camRelCenter == null || viewProj == null || screenW <= 0 || screenH <= 0
			|| !camRelCenter.isFinite() || !isMatrixFinite(viewProj)) {
			return FALLBACK_ANCHOR;
		}
		Vector4f clip = viewProj.transform(new Vector4f(camRelCenter.x, camRelCenter.y, camRelCenter.z, 1.0f));
		if (!Float.isFinite(clip.w) || clip.w <= 1e-4f) {
			return FALLBACK_ANCHOR;
		}
		float ndcX = clip.x / clip.w;
		float ndcY = clip.y / clip.w;
		if (!Float.isFinite(ndcX) || !Float.isFinite(ndcY)) {
			return FALLBACK_ANCHOR;
		}
		float xNorm = ndcX * 0.5f + 0.5f;
		float yNorm = 0.5f - ndcY * 0.5f;
		float safeR = (Float.isFinite(panelRadiusM) && panelRadiusM > 0.02f) ? panelRadiusM : 0.20f;
		float m11 = Math.abs(viewProj.m11());
		float estScale = m11 > 1e-3f
			? (safeR * m11) / Math.max(0.25f, clip.w)
			: (safeR / Math.max(0.25f, clip.w));
		if (!Float.isFinite(xNorm) || !Float.isFinite(yNorm) || !Float.isFinite(estScale)) {
			return FALLBACK_ANCHOR;
		}
		return new ScreenAnchor(xNorm, yNorm, estScale);
	}

	/**
	 * Raycasts a single deployed/vehicle-mounted {@link EwJammerEntry} OBB ({@code 0.62 x 0.46 x 0.62 m}).
	 */
	public static OptionalDouble raycastJammerObb(
		double ox, double oy, double oz,
		double dx, double dy, double dz,
		EwJammerEntry entry,
		double maxDistM
	) {
		if (entry == null
			|| entry.placementMode() == RadioClientState.PLACEMENT_CARRIED
			|| entry.justDestroyed()
			|| entry.hpRatio() <= 0.0f
			|| !Double.isFinite(maxDistM)
			|| maxDistM <= 0.0
			|| !isFiniteVec3(ox, oy, oz)
			|| !isFiniteVec3(dx, dy, dz)) {
			return OptionalDouble.empty();
		}
		double lenSq = dx * dx + dy * dy + dz * dz;
		if (lenSq < 1e-8) {
			return OptionalDouble.empty();
		}
		double invLen = 1.0 / Math.sqrt(lenSq);
		double ux = dx * invLen;
		double uy = dy * invLen;
		double uz = dz * invLen;

		double[] basePos = entry.pos();
		if (!isFiniteVec3(basePos[0], basePos[1], basePos[2])) {
			return OptionalDouble.empty();
		}
		float[] rawNormal = entry.attachLocalNormal();
		Vector3f normal = new Vector3f(rawNormal[0], rawNormal[1], rawNormal[2]);
		if (!normal.isFinite() || normal.lengthSquared() < 1e-6f) {
			normal.set(0.0f, 1.0f, 0.0f);
		} else {
			normal.normalize();
		}
		float yawRad = Float.isFinite(entry.yawRad()) ? entry.yawRad() : 0.0f;
		Quaternionf rot = new Quaternionf()
			.rotationTo(0.0f, 1.0f, 0.0f, normal.x, normal.y, normal.z)
			.rotateY(yawRad);

		Vector3f ax = rot.transform(new Vector3f(1.0f, 0.0f, 0.0f)).normalize();
		Vector3f ay = rot.transform(new Vector3f(0.0f, 1.0f, 0.0f)).normalize();
		Vector3f az = rot.transform(new Vector3f(0.0f, 0.0f, 1.0f)).normalize();

		WorldObb obb = new WorldObb(
			basePos[0] + normal.x * EW_HALF_Y_M,
			basePos[1] + normal.y * EW_HALF_Y_M,
			basePos[2] + normal.z * EW_HALF_Y_M,
			ax, ay, az,
			EW_HALF_X_M, EW_HALF_Y_M, EW_HALF_Z_M
		);
		return obb.rayIntersect(ox, oy, oz, ux, uy, uz, 0.08f, maxDistM);
	}

	/**
	 * Finds the nearest deployed or vehicle-mounted {@link EwJammerEntry} targeted within {@code maxDistM}.
	 */
	public static Optional<EwJammerEntry> raycastTargetJammer(
		double eyeX, double eyeY, double eyeZ,
		double dirX, double dirY, double dirZ,
		List<EwJammerEntry> jammers,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		long frameTimeNs,
		double maxDistM,
		double maxOcclusionDistM
	) {
		if (jammers == null || jammers.isEmpty() || !isFiniteVec3(eyeX, eyeY, eyeZ) || !isFiniteVec3(dirX, dirY, dirZ)) {
			return Optional.empty();
		}
		double limitDist = Double.isFinite(maxOcclusionDistM) && maxOcclusionDistM > 0.0
			? Math.min(maxDistM, maxOcclusionDistM + 0.05)
			: maxDistM;

		EwJammerEntry best = null;
		double bestDist = Double.POSITIVE_INFINITY;
		for (EwJammerEntry entry : jammers) {
			if (entry == null || entry.placementMode() == RadioClientState.PLACEMENT_CARRIED || entry.justDestroyed()) {
				continue;
			}
			// Vehicle-mounted jammers can be detached/configured from the full vehicle mount reach (3.8 m).
			double reachM = entry.placementMode() == RadioClientState.PLACEMENT_VEHICLE_MOUNTED
				? Math.max(maxDistM, EW_MOUNT_MAX_DIST_M)
				: maxDistM;
			double entryLimit = Double.isFinite(maxOcclusionDistM) && maxOcclusionDistM > 0.0
				? Math.min(reachM, maxOcclusionDistM + 0.05)
				: reachM;
			double cap = Math.min(bestDist, entryLimit);
			if (cap <= 0.0) {
				continue;
			}
			EwJammerEntry resolvedEntry = resolveInterpolatedJammerEntry(entry, worldState, assets, frameTimeNs);
			OptionalDouble hit = raycastJammerObb(eyeX, eyeY, eyeZ, dirX, dirY, dirZ, resolvedEntry, cap);
			if (hit.isPresent() && hit.getAsDouble() < bestDist) {
				bestDist = hit.getAsDouble();
				best = resolvedEntry;
			}
		}
		return Optional.ofNullable(best);
	}

	/**
	 * Computes live world base position and outward normal for a jammer, locking vehicle-mounted
	 * units rigidly onto the interpolated target vehicle bone.
	 */
	public static EwJammerEntry resolveInterpolatedJammerEntry(
		EwJammerEntry entry,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		long frameTimeNs
	) {
		if (entry == null
			|| entry.placementMode() != RadioClientState.PLACEMENT_VEHICLE_MOUNTED
			|| entry.attachVehicleId() <= 0
			|| worldState == null
			|| assets == null) {
			return entry;
		}
		VehicleClientEntity veh = worldState.vehicle(entry.attachVehicleId()).orElse(null);
		if (veh == null) {
			return entry;
		}
		VehicleAssets va;
		try {
			va = assets.get(veh.specId());
		} catch (RuntimeException ex) {
			return entry;
		}
		InterpolatedVehiclePose pose = Sector0WorldRenderer.interpolatePoseNs(veh, va, frameTimeNs);
		if (!pose.hullBones().containsKey(entry.attachBone())) {
			return entry;
		}
		double[] wp = pose.toWorldPoint(entry.attachBone(), entry.attachLocalPos(), 0.0f);
		float[] wn = pose.toWorldDirection(entry.attachBone(), entry.attachLocalNormal());
		float[] fwd = pose.toWorldDirection(entry.attachBone(), new float[] {0.0f, 0.0f, -1.0f});
		float yawRad = (fwd[0] * fwd[0] + fwd[2] * fwd[2]) > 1e-6f
			? (float) Math.atan2(-fwd[0], -fwd[2])
			: entry.yawRad();
		return new EwJammerEntry(
			entry.jammerId(),
			entry.ownerEntityId(),
			entry.teamId(),
			entry.placementMode(),
			entry.active(),
			entry.jamMode(),
			entry.centerFreqKhz(),
			entry.halfBwKhz(),
			wp,
			yawRad,
			entry.attachVehicleId(),
			entry.attachBone(),
			entry.attachLocalPos(),
			wn,
			entry.radiusM(),
			entry.batteryRatio(),
			entry.hpRatio(),
			entry.justDestroyed()
		);
	}

	/**
	 * Raycasts any nearby live vehicle's exterior structural armor plates or non-deco bones
	 * within {@link #EW_MOUNT_MAX_DIST_M} ({@code 3.8 m}) to preview &amp; perform magnetic EW mounting.
	 */
	public static Optional<VehicleMountHit> raycastVehicleMountSurface(
		double eyeX, double eyeY, double eyeZ,
		double dirX, double dirY, double dirZ,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		RadioClientState radioState,
		long frameTimeNs,
		double maxDistM,
		double maxBlockDistM
	) {
		if (worldState == null || assets == null
			|| !isFiniteVec3(eyeX, eyeY, eyeZ)
			|| !isFiniteVec3(dirX, dirY, dirZ)
			|| !Double.isFinite(maxDistM)
			|| maxDistM <= 0.0) {
			return Optional.empty();
		}
		double lenSq = dirX * dirX + dirY * dirY + dirZ * dirZ;
		if (lenSq < 1e-8) {
			return Optional.empty();
		}
		double invLen = 1.0 / Math.sqrt(lenSq);
		double ux = dirX * invLen;
		double uy = dirY * invLen;
		double uz = dirZ * invLen;

		if (Double.isFinite(maxBlockDistM) && maxBlockDistM >= 0.0 && maxBlockDistM <= 1e-4) {
			return Optional.empty();
		}
		double bestDist = Double.isFinite(maxBlockDistM) && maxBlockDistM > 0.0
			? Math.min(maxDistM, maxBlockDistM)
			: maxDistM;
		VehicleMountHit bestHit = null;

		for (VehicleClientEntity veh : worldState.vehicles()) {
			if (veh.isKnockedOut()) {
				continue;
			}
			if (radioState != null && countMountedJammers(radioState.jammers(), veh.vehicleId()) >= EW_MAX_MOUNTED_PER_VEHICLE) {
				continue;
			}
			double[] vp = veh.currState().pos();
			double dx = vp[0] - eyeX;
			double dy = vp[1] - eyeY;
			double dz = vp[2] - eyeZ;
			if (dx * dx + dy * dy + dz * dz > BROADPHASE_VEHICLE_RADIUS_SQ_M) {
				continue;
			}
			VehicleAssets va;
			try {
				va = assets.get(veh.specId());
			} catch (RuntimeException ex) {
				continue;
			}
			InterpolatedVehiclePose pose = Sector0WorldRenderer.interpolatePoseNs(veh, va, frameTimeNs);
			Optional<VehicleMountHit> candidate = raycastSingleVehicleSurface(
				veh.vehicleId(), pose, va, eyeX, eyeY, eyeZ, ux, uy, uz, bestDist
			);
			if (candidate.isPresent() && candidate.get().distanceM() < bestDist) {
				bestHit = candidate.get();
				bestDist = bestHit.distanceM();
			}
		}
		return Optional.ofNullable(bestHit);
	}

	private static Optional<VehicleMountHit> raycastSingleVehicleSurface(
		int vehicleId,
		InterpolatedVehiclePose pose,
		VehicleAssets va,
		double eyeX, double eyeY, double eyeZ,
		double ux, double uy, double uz,
		double maxDistM
	) {
		double bestDist = maxDistM;
		VehicleMountHit bestHit = null;

		Quaternionf invChassis = new Quaternionf(pose.chassisRot()).conjugate();
		Vector3f relEyeHull = invChassis.transform(new Vector3f(
			(float) (eyeX - pose.x()),
			(float) (eyeY - pose.y()),
			(float) (eyeZ - pose.z())
		));
		Vector3f dirHull = invChassis.transform(new Vector3f((float) ux, (float) uy, (float) uz)).normalize();

		// 1. Primary hit test: structural non-deco GeoModel quads on mountable bones (matches visible vehicle shell 1:1).
		Matrix4f invBone = new Matrix4f();
		Vector3f oGeo = new Vector3f();
		Vector3f dGeo = new Vector3f();
		Vector3f e1 = new Vector3f();
		Vector3f e2 = new Vector3f();
		Vector3f triNorm = new Vector3f();
		for (GeoBone bone : va.geo().bones()) {
			if (!isMountableGeoBone(bone.name()) || bone.quads().isEmpty()) {
				continue;
			}
			Matrix4f boneHullMat = pose.hullBones().get(bone.name());
			if (boneHullMat == null || Math.abs(boneHullMat.determinant()) < 1e-12f) {
				continue;
			}
			boneHullMat.invert(invBone);
			invBone.transformPosition(relEyeHull, oGeo);
			invBone.transformDirection(dirHull, dGeo);
			float dGeoLen = dGeo.length();
			if (dGeoLen < 1e-6f) {
				continue;
			}

			for (BakedQuad q : bone.quads()) {
				if (q.decoBit() >= 0) {
					continue;
				}
				float tGeo = intersectQuadFrontOrDouble(oGeo, dGeo, q.v0(), q.v1(), q.v2(), q.v3(), e1, e2, triNorm);
				if (!Float.isFinite(tGeo) || tGeo < 0.0f) {
					continue;
				}
				// Since dGeo is normalized ONLY relative to geo units (unitsPerMeter), tGeo IS distance in world meters!
				if (tGeo > bestDist) {
					continue;
				}
				Vector3f hitGeo = new Vector3f(oGeo).fma(tGeo, dGeo);
				Vector3f worldNorm = new Vector3f(q.nx(), q.ny(), q.nz());
				boneHullMat.transformDirection(worldNorm);
				pose.chassisRot().transform(worldNorm);
				if (worldNorm.lengthSquared() < 1e-8f) {
					continue;
				}
				worldNorm.normalize();
				if (worldNorm.dot((float) ux, (float) uy, (float) uz) > 0.0f) {
					worldNorm.negate();
				}
				if (worldNorm.y < -0.3f) {
					continue;
				}
				bestDist = tGeo;
				bestHit = buildMountHit(vehicleId, pose, bone.name(), hitGeo, new float[] {q.nx(), q.ny(), q.nz()},
					eyeX + ux * tGeo, eyeY + uy * tGeo, eyeZ + uz * tGeo, worldNorm, bestDist);
			}
		}
		if (bestHit != null) {
			return Optional.of(bestHit);
		}

		// 2. Fallback: armor-plate OBBs if no structural geo quad matched directly.
		for (ArmorPlateDef plate : va.spec().armorPlates()) {
			String pb = plate.parentBone();
			if (!isMountableGeoBone(pb)) {
				continue;
			}
			Matrix4f boneHullMat = pose.hullBones().get(pb);
			if (boneHullMat == null) {
				continue;
			}
			WorldObb plateObb = VehicleCollisionHelper.boneGeoBoxToWorld(
				pose, boneHullMat, plate.center(), plate.halfExtents(), plate.rotationDeg()
			);
			OptionalDouble hitDist = plateObb.rayIntersect(eyeX, eyeY, eyeZ, ux, uy, uz, 0.0f, bestDist);
			if (hitDist.isEmpty() || hitDist.getAsDouble() <= 1e-4 || hitDist.getAsDouble() >= bestDist) {
				continue;
			}
			double d = hitDist.getAsDouble();
			double hx = eyeX + ux * d;
			double hy = eyeY + uy * d;
			double hz = eyeZ + uz * d;
			Vector3f worldNorm = computeObbHitNormal(plateObb, hx, hy, hz, ux, uy, uz);
			if (worldNorm.y < -0.3f) {
				continue;
			}
			Vector3f hitHull = invChassis.transform(new Vector3f(
				(float) (hx - pose.x()),
				(float) (hy - pose.y()),
				(float) (hz - pose.z())
			));
			boneHullMat.invert(invBone);
			Vector3f hitGeo = invBone.transformPosition(hitHull, new Vector3f());
			Vector3f localNorm = invChassis.transform(new Vector3f(worldNorm));
			invBone.transformDirection(localNorm).normalize();
			bestDist = d;
			bestHit = buildMountHit(
				vehicleId, pose, pb, hitGeo, new float[] {localNorm.x, localNorm.y, localNorm.z},
				hx, hy, hz, worldNorm, d
			);
		}
		return Optional.ofNullable(bestHit);
	}

	private static VehicleMountHit buildMountHit(
		int vehicleId,
		InterpolatedVehiclePose pose,
		String boneName,
		Vector3f hitGeo,
		float[] geoNormFallback,
		double wx, double wy, double wz,
		Vector3f worldNorm,
		double distM
	) {
		Matrix4f boneMat = pose.hullBones().get(boneName);
		float[] localNorm = geoNormFallback.clone();
		if (boneMat != null && Math.abs(boneMat.determinant()) >= 1e-12f) {
			Quaternionf invChassis = new Quaternionf(pose.chassisRot()).conjugate();
			Vector3f nHull = invChassis.transform(new Vector3f(worldNorm));
			Vector3f nGeo = new Matrix4f(boneMat).invert().transformDirection(nHull, new Vector3f());
			if (nGeo.isFinite() && nGeo.lengthSquared() > 1e-8f) {
				nGeo.normalize();
				localNorm = new float[] {nGeo.x, nGeo.y, nGeo.z};
			}
		}
		float[] fwd = pose.toWorldDirection(boneName, new float[] {0.0f, 0.0f, -1.0f});
		float yawRad = (fwd[0] * fwd[0] + fwd[2] * fwd[2]) > 1e-6f
			? (float) Math.atan2(-fwd[0], -fwd[2])
			: 0.0f;
		return new VehicleMountHit(
			vehicleId,
			boneName,
			new float[] {hitGeo.x, hitGeo.y, hitGeo.z},
			localNorm,
			new double[] {wx, wy, wz},
			new float[] {worldNorm.x, worldNorm.y, worldNorm.z},
			yawRad,
			distM
		);
	}

	private static float intersectQuadFrontOrDouble(
		Vector3f o,
		Vector3f d,
		BakedVertex v0,
		BakedVertex v1,
		BakedVertex v2,
		BakedVertex v3,
		Vector3f e1,
		Vector3f e2,
		Vector3f tmp
	) {
		float t0 = intersectTriangle(o, d, v0, v1, v2, e1, e2, tmp);
		float t1 = intersectTriangle(o, d, v0, v2, v3, e1, e2, tmp);
		if (Float.isFinite(t0) && Float.isFinite(t1)) {
			return Math.min(t0, t1);
		}
		return Float.isFinite(t0) ? t0 : t1;
	}

	private static float intersectTriangle(
		Vector3f o,
		Vector3f d,
		BakedVertex a,
		BakedVertex b,
		BakedVertex c,
		Vector3f e1,
		Vector3f e2,
		Vector3f pvec
	) {
		e1.set(b.x() - a.x(), b.y() - a.y(), b.z() - a.z());
		e2.set(c.x() - a.x(), c.y() - a.y(), c.z() - a.z());
		d.cross(e2, pvec);
		float det = e1.dot(pvec);
		if (Math.abs(det) < 1e-8f) {
			return Float.NaN;
		}
		float invDet = 1.0f / det;
		float tx = o.x - a.x();
		float ty = o.y - a.y();
		float tz = o.z - a.z();
		float u = (tx * pvec.x + ty * pvec.y + tz * pvec.z) * invDet;
		if (u < -1e-4f || u > 1.0001f) {
			return Float.NaN;
		}
		Vector3f tvec = new Vector3f(tx, ty, tz);
		Vector3f qvec = tvec.cross(e1, new Vector3f());
		float v = d.dot(qvec) * invDet;
		if (v < -1e-4f || u + v > 1.0002f) {
			return Float.NaN;
		}
		float t = e2.dot(qvec) * invDet;
		return t >= 0.0f ? t : Float.NaN;
	}

	private static Vector3f computeObbHitNormal(
		WorldObb obb,
		double hx, double hy, double hz,
		double ux, double uy, double uz
	) {
		double rx = hx - obb.cx();
		double ry = hy - obb.cy();
		double rz = hz - obb.cz();
		double lx = rx * obb.axisX().x + ry * obb.axisX().y + rz * obb.axisX().z;
		double ly = rx * obb.axisY().x + ry * obb.axisY().y + rz * obb.axisY().z;
		double lz = rx * obb.axisZ().x + ry * obb.axisZ().y + rz * obb.axisZ().z;
		double dxFace = Math.abs(Math.abs(lx) - obb.hx());
		double dyFace = Math.abs(Math.abs(ly) - obb.hy());
		double dzFace = Math.abs(Math.abs(lz) - obb.hz());
		Vector3f n;
		if (dxFace <= dyFace && dxFace <= dzFace) {
			n = new Vector3f(obb.axisX()).mul(lx >= 0.0 ? 1.0f : -1.0f);
		} else if (dyFace <= dzFace) {
			n = new Vector3f(obb.axisY()).mul(ly >= 0.0 ? 1.0f : -1.0f);
		} else {
			n = new Vector3f(obb.axisZ()).mul(lz >= 0.0 ? 1.0f : -1.0f);
		}
		if (n.dot((float) ux, (float) uy, (float) uz) > 0.0f) {
			n.negate();
		}
		return n.normalize();
	}

	private static int countMountedJammers(List<EwJammerEntry> jammers, int vehicleId) {
		int count = 0;
		for (EwJammerEntry j : jammers) {
			if (j != null
				&& j.placementMode() == RadioClientState.PLACEMENT_VEHICLE_MOUNTED
				&& j.attachVehicleId() == vehicleId
				&& !j.justDestroyed()
				&& j.hpRatio() > 0.0f) {
				count++;
			}
		}
		return count;
	}

	private static boolean isMountableGeoBone(String boneName) {
		if (boneName == null || boneName.isEmpty()) {
			return false;
		}
		String lower = boneName.toLowerCase(Locale.ROOT);
		return !(lower.contains("wheel")
			|| lower.contains("track")
			|| lower.contains("idler")
			|| lower.contains("sprocket")
			|| lower.contains("barrel")
			|| lower.contains("rcws")
			|| lower.startsWith("door_")
			|| lower.startsWith("radio_"));
	}

	private static boolean isFiniteVec3(double x, double y, double z) {
		return Double.isFinite(x) && Double.isFinite(y) && Double.isFinite(z);
	}

	private static boolean isMatrixFinite(Matrix4f m) {
		return Float.isFinite(m.m00()) && Float.isFinite(m.m11())
			&& Float.isFinite(m.m22()) && Float.isFinite(m.m33())
			&& Float.isFinite(m.m30()) && Float.isFinite(m.m31()) && Float.isFinite(m.m32());
	}
}
