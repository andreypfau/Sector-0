package com.sector0.client.uav;

import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.UavEquipmentAction;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.UavStateEntry;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.state.ClientWorldState.UavClientEntity;
import com.sector0.client.state.ClientWorldState.UavLauncherClientState;
import java.util.Collection;

/**
 * Pure-Java look-ray target resolution for deployed UAV launchers (OBB + block occlusion),
 * recoverable friendly drones (sphere + block occlusion), ground quad placement packets,
 * and device-to-drone connection matching.
 */
public final class UavLookTargetResolver {
	public static final double LAUNCHER_LOOK_MAX_RANGE_M = 4.5;
	public static final double LAUNCHER_SERVER_INTERACT_MAX_CENTER_M = 4.95;
	public static final double RECOVERABLE_UAV_LOOK_MAX_RANGE_M = 5.0;
	public static final double RECOVERABLE_UAV_HIT_RADIUS_M = 0.55;
	public static final double RECOVERABLE_UAV_MAX_SPEED_MPS = 3.5;

	private static final double SHAHED_HALF_W = 0.75;
	private static final double SHAHED_HEIGHT = 2.10;
	private static final double SHAHED_HALF_L = 1.60;

	private static final double LANCET_HALF_W = 0.55;
	private static final double LANCET_HEIGHT = 1.60;
	private static final double LANCET_HALF_L = 1.30;

	public record AimedLauncherTarget(
		UavLauncherClientState launcher,
		double hitX,
		double hitY,
		double hitZ,
		double distM
	) {
	}

	public record AimedUavTarget(
		UavClientEntity uav,
		double hitX,
		double hitY,
		double hitZ,
		double distM
	) {
	}

	private UavLookTargetResolver() {
	}

	/**
	 * Raycasts the player's look vector against all friendly non-despawned launchers' oriented
	 * bounding boxes, rejecting anything beyond {@code maxRangeM}, beyond the server's 5 m center
	 * interact radius ({@value #LAUNCHER_SERVER_INTERACT_MAX_CENTER_M} m), or occluded by a closer block.
	 */
	public static AimedLauncherTarget raycastLookTargetLauncher(
		Collection<UavLauncherClientState> launchers,
		double eyeX,
		double eyeY,
		double eyeZ,
		double dirX,
		double dirY,
		double dirZ,
		double maxRangeM,
		double blockOcclusionDistM
	) {
		return raycastLookTargetLauncher(
			launchers,
			eyeX, eyeY, eyeZ,
			dirX, dirY, dirZ,
			maxRangeM, blockOcclusionDistM,
			eyeX, eyeY - 1.62, eyeZ,
			LAUNCHER_SERVER_INTERACT_MAX_CENTER_M
		);
	}

	/**
	 * Raycasts the player's look vector against friendly non-despawned launchers' OBBs while also
	 * gating on player-feet-to-launcher-center distance ({@code maxCenterDistM}) to match server
	 * {@code handle_launcher_interact} range checks.
	 */
	public static AimedLauncherTarget raycastLookTargetLauncher(
		Collection<UavLauncherClientState> launchers,
		double eyeX,
		double eyeY,
		double eyeZ,
		double dirX,
		double dirY,
		double dirZ,
		double maxRangeM,
		double blockOcclusionDistM,
		double playerFeetX,
		double playerFeetY,
		double playerFeetZ,
		double maxCenterDistM
	) {
		if (launchers == null || launchers.isEmpty()
			|| !isFiniteVec3(eyeX, eyeY, eyeZ)
			|| !isFiniteVec3(dirX, dirY, dirZ)
			|| !Double.isFinite(maxRangeM) || maxRangeM <= 0.0) {
			return null;
		}
		double dirLen = Math.sqrt(dirX * dirX + dirY * dirY + dirZ * dirZ);
		if (dirLen < 1e-6) {
			return null;
		}
		double ndx = dirX / dirLen;
		double ndy = dirY / dirLen;
		double ndz = dirZ / dirLen;

		double limitDist = Double.isFinite(blockOcclusionDistM)
			? Math.min(maxRangeM, blockOcclusionDistM)
			: maxRangeM;
		if (limitDist <= 0.0) {
			return null;
		}
		boolean checkCenterDist = Double.isFinite(maxCenterDistM)
			&& maxCenterDistM > 0.0
			&& isFiniteVec3(playerFeetX, playerFeetY, playerFeetZ);
		double maxCenterDistSq = checkCenterDist ? maxCenterDistM * maxCenterDistM : Double.POSITIVE_INFINITY;

		AimedLauncherTarget best = null;
		double bestDist = limitDist;
		for (UavLauncherClientState launcher : launchers) {
			if (launcher == null
				|| launcher.teamId() != 1
				|| launcher.state() == UavLauncherClientState.STATE_DESPAWNED) {
				continue;
			}
			double[] pos = launcher.pos();
			if (pos == null || pos.length != 3 || !isFiniteVec3(pos[0], pos[1], pos[2])) {
				continue;
			}
			if (checkCenterDist) {
				double cdx = pos[0] - playerFeetX;
				double cdy = pos[1] - playerFeetY;
				double cdz = pos[2] - playerFeetZ;
				if (cdx * cdx + cdy * cdy + cdz * cdz > maxCenterDistSq) {
					continue;
				}
			}
			boolean isLancet = UavAssetRegistry.ID_LANCET_3_CATAPULT.equals(launcher.specId());
			double halfW = isLancet ? LANCET_HALF_W : SHAHED_HALF_W;
			double height = isLancet ? LANCET_HEIGHT : SHAHED_HEIGHT;
			double halfL = isLancet ? LANCET_HALF_L : SHAHED_HALF_L;

			double yaw = launcher.yawRad();
			double cos = Math.cos(yaw);
			double sin = Math.sin(yaw);

			// World -> launcher local via Ry(-yaw) matching UavWorldRenderer's Ry(+yaw).
			double relX = eyeX - pos[0];
			double relY = eyeY - pos[1];
			double relZ = eyeZ - pos[2];
			double ox = relX * cos - relZ * sin;
			double oy = relY;
			double oz = relX * sin + relZ * cos;

			double rdx = ndx * cos - ndz * sin;
			double rdy = ndy;
			double rdz = ndx * sin + ndz * cos;

			double hitT = intersectRayLocalAabb(ox, oy, oz, rdx, rdy, rdz, -halfW, halfW, 0.0, height, -halfL, halfL);
			if (!Double.isFinite(hitT) || hitT > bestDist) {
				continue;
			}
			if (hitT <= 0.0) {
				// Eye is inside launcher footprint: require ray pointing generally toward center.
				double cx = pos[0] - eyeX;
				double cy = (pos[1] + height * 0.5) - eyeY;
				double cz = pos[2] - eyeZ;
				if (cx * ndx + cy * ndy + cz * ndz < 0.0) {
					continue;
				}
				bestDist = 0.0;
				best = new AimedLauncherTarget(launcher, pos[0], pos[1] + height * 0.5, pos[2], 0.0);
			} else {
				bestDist = hitT;
				best = new AimedLauncherTarget(
					launcher,
					eyeX + ndx * hitT,
					eyeY + ndy * hitT,
					eyeZ + ndz * hitT,
					hitT
				);
			}
		}
		return best;
	}

	/**
	 * Raycasts the player's look vector against recoverable friendly drones (grounded or slow hovering),
	 * rejecting anything occluded by a closer block or behind the camera.
	 */
	public static AimedUavTarget raycastLookTargetRecoverableUav(
		Collection<UavClientEntity> uavs,
		double eyeX,
		double eyeY,
		double eyeZ,
		double dirX,
		double dirY,
		double dirZ,
		double maxRangeM,
		double blockOcclusionDistM
	) {
		if (uavs == null || uavs.isEmpty()
			|| !isFiniteVec3(eyeX, eyeY, eyeZ)
			|| !isFiniteVec3(dirX, dirY, dirZ)
			|| !Double.isFinite(maxRangeM) || maxRangeM <= 0.0) {
			return null;
		}
		double dirLen = Math.sqrt(dirX * dirX + dirY * dirY + dirZ * dirZ);
		if (dirLen < 1e-6) {
			return null;
		}
		double ndx = dirX / dirLen;
		double ndy = dirY / dirLen;
		double ndz = dirZ / dirLen;

		double limitDist = Double.isFinite(blockOcclusionDistM)
			? Math.min(maxRangeM, blockOcclusionDistM)
			: maxRangeM;
		if (limitDist <= 0.0) {
			return null;
		}

		AimedUavTarget best = null;
		double bestDist = limitDist;
		double maxSpdSq = RECOVERABLE_UAV_MAX_SPEED_MPS * RECOVERABLE_UAV_MAX_SPEED_MPS;

		for (UavClientEntity uav : uavs) {
			if (uav == null || uav.teamId() != 1 || !isRecoverableSpec(uav.specId())) {
				continue;
			}
			UavStateEntry curr = uav.currEntry();
			if (curr == null
				|| curr.flightPhase() == UavFlightPhase.BURNING_SPIRAL
				|| (curr.flags() & Sector0Flags.UAV_FLAG_ENGINE_DAMAGED) != 0) {
				continue;
			}
			float[] vel = curr.vel();
			if (vel != null && vel.length == 3) {
				double spdSq = (double) vel[0] * vel[0] + (double) vel[1] * vel[1] + (double) vel[2] * vel[2];
				if (spdSq > maxSpdSq) {
					continue;
				}
			}
			double[] pos = curr.pos();
			if (pos == null || pos.length != 3 || !isFiniteVec3(pos[0], pos[1], pos[2])) {
				continue;
			}
			double cx = pos[0];
			double cy = pos[1] + 0.12;
			double cz = pos[2];

			double ocX = eyeX - cx;
			double ocY = eyeY - cy;
			double ocZ = eyeZ - cz;
			double b = ocX * ndx + ocY * ndy + ocZ * ndz;
			double c = (ocX * ocX + ocY * ocY + ocZ * ocZ) - RECOVERABLE_UAV_HIT_RADIUS_M * RECOVERABLE_UAV_HIT_RADIUS_M;
			double disc = b * b - c;
			if (disc < 0.0) {
				continue;
			}
			double sqrtDisc = Math.sqrt(disc);
			double t0 = -b - sqrtDisc;
			double t1 = -b + sqrtDisc;
			if (t1 < 0.0) {
				continue;
			}
			double hitT = t0 >= 0.0 ? t0 : 0.0;
			if (hitT > bestDist) {
				continue;
			}
			if (hitT == 0.0 && (-ocX * ndx - ocY * ndy - ocZ * ndz) < 0.0) {
				continue;
			}
			bestDist = hitT;
			if (hitT == 0.0) {
				best = new AimedUavTarget(uav, cx, cy, cz, 0.0);
			} else {
				best = new AimedUavTarget(
					uav,
					eyeX + ndx * hitT,
					eyeY + ndy * hitT,
					eyeZ + ndz * hitT,
					hitT
				);
			}
		}
		return best;
	}

	public static boolean isRecoverableSpec(String specId) {
		return UavAssetRegistry.ID_FPV_QUAD_10.equals(specId)
			|| UavAssetRegistry.ID_MAVIC_3T.equals(specId);
	}

	public static boolean isMatchingDroneItemForLauncher(String itemId, String launcherSpecId) {
		if (itemId == null || launcherSpecId == null) {
			return false;
		}
		if (UavAssetRegistry.ID_LANCET_3_CATAPULT.equals(launcherSpecId)) {
			return EquipmentAssetRegistry.ID_LANCET_3.equals(itemId);
		}
		if (UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL.equals(launcherSpecId)) {
			return EquipmentAssetRegistry.ID_SHAHED_136.equals(itemId);
		}
		return false;
	}

	/**
	 * Resolves which deployed friendly drone to connect to when pressing {@code V} on foot
	 * with a controller, FPV goggles (held or worn), or UAV tablet.
	 */
	public static int resolveConnectableUavIdForDevice(
		Collection<UavClientEntity> uavs,
		String heldItemId,
		boolean wearingFpvGoggles,
		int lastAttachedId,
		AimedUavTarget aimedUav
	) {
		if (uavs == null || uavs.isEmpty()) {
			return -1;
		}
		if (EquipmentAssetRegistry.ID_FPV_CONTROLLER.equals(heldItemId)
			|| EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(heldItemId)) {
			return pickFriendlyUavBySpec(uavs, UavAssetRegistry.ID_FPV_QUAD_10, lastAttachedId, aimedUav);
		}
		if (EquipmentAssetRegistry.ID_MAVIC_RC.equals(heldItemId)) {
			return pickFriendlyUavBySpec(uavs, UavAssetRegistry.ID_MAVIC_3T, lastAttachedId, aimedUav);
		}
		if (EquipmentAssetRegistry.ID_UAV_TABLET.equals(heldItemId)) {
			int strategic = pickFriendlyStrategicCameraUav(uavs, lastAttachedId, aimedUav);
			if (strategic > 0) {
				return strategic;
			}
			return pickAnyFriendlyCameraUav(uavs, lastAttachedId, aimedUav);
		}
		if (wearingFpvGoggles) {
			return pickFriendlyUavBySpec(uavs, UavAssetRegistry.ID_FPV_QUAD_10, lastAttachedId, aimedUav);
		}
		return -1;
	}

	/**
	 * Builds the {@link Sector0Flags#UAV_ACTION_PLACE_QUAD_GROUND} packet for placing a quadrotor
	 * physically on the ground in {@code GROUNDED_IDLE} without forcing live camera attachment.
	 */
	public static UavEquipmentAction buildGroundQuadPlaceAction(
		String droneSpecId,
		double[] eyePos,
		float[] lookDir,
		boolean locallyPrepped,
		String preppedPayloadId,
		boolean preppedFiberSpool,
		boolean hasBatteryOrCreative
	) {
		boolean battery = locallyPrepped || hasBatteryOrCreative;
		String payload = locallyPrepped && preppedPayloadId != null ? preppedPayloadId : "";
		boolean fiber = locallyPrepped && preppedFiberSpool;
		return new UavEquipmentAction(
			Sector0Flags.UAV_ACTION_PLACE_QUAD_GROUND,
			0,
			eyePos,
			lookDir,
			droneSpecId,
			battery,
			payload,
			fiber
		);
	}

	private static int pickFriendlyUavBySpec(
		Collection<UavClientEntity> uavs,
		String specId,
		int lastAttachedId,
		AimedUavTarget aimedUav
	) {
		if (aimedUav != null && aimedUav.uav() != null
			&& aimedUav.uav().teamId() == 1
			&& specId.equals(aimedUav.uav().specId())) {
			return aimedUav.uav().uavId();
		}
		int fallback = -1;
		for (UavClientEntity uav : uavs) {
			if (uav == null || uav.teamId() != 1 || !specId.equals(uav.specId())) {
				continue;
			}
			if (uav.uavId() == lastAttachedId) {
				return uav.uavId();
			}
			fallback = uav.uavId();
		}
		return fallback;
	}

	private static int pickFriendlyStrategicCameraUav(
		Collection<UavClientEntity> uavs,
		int lastAttachedId,
		AimedUavTarget aimedUav
	) {
		if (aimedUav != null && aimedUav.uav() != null
			&& aimedUav.uav().teamId() == 1
			&& isTabletCameraSpec(aimedUav.uav().specId())) {
			return aimedUav.uav().uavId();
		}
		int pumaId = -1;
		int lancetId = -1;
		for (UavClientEntity uav : uavs) {
			if (uav == null || uav.teamId() != 1 || !isTabletCameraSpec(uav.specId())) {
				continue;
			}
			if (uav.uavId() == lastAttachedId) {
				return uav.uavId();
			}
			if (UavAssetRegistry.ID_RQ20_PUMA.equals(uav.specId())) {
				pumaId = uav.uavId();
			} else if (UavAssetRegistry.ID_LANCET_3.equals(uav.specId())) {
				lancetId = uav.uavId();
			}
		}
		return pumaId > 0 ? pumaId : lancetId;
	}

	private static int pickAnyFriendlyCameraUav(
		Collection<UavClientEntity> uavs,
		int lastAttachedId,
		AimedUavTarget aimedUav
	) {
		if (aimedUav != null && aimedUav.uav() != null
			&& aimedUav.uav().teamId() == 1
			&& UavCameraState.feedModeForSpec(aimedUav.uav().specId()).isPresent()) {
			return aimedUav.uav().uavId();
		}
		int fallback = -1;
		for (UavClientEntity uav : uavs) {
			if (uav == null || uav.teamId() != 1 || UavCameraState.feedModeForSpec(uav.specId()).isEmpty()) {
				continue;
			}
			if (uav.uavId() == lastAttachedId) {
				return uav.uavId();
			}
			fallback = uav.uavId();
		}
		return fallback;
	}

	private static boolean isTabletCameraSpec(String specId) {
		return UavAssetRegistry.ID_RQ20_PUMA.equals(specId)
			|| UavAssetRegistry.ID_LANCET_3.equals(specId);
	}

	private static double intersectRayLocalAabb(
		double ox, double oy, double oz,
		double dx, double dy, double dz,
		double minX, double maxX,
		double minY, double maxY,
		double minZ, double maxZ
	) {
		double tMin = Double.NEGATIVE_INFINITY;
		double tMax = Double.POSITIVE_INFINITY;

		double[] o = {ox, oy, oz};
		double[] d = {dx, dy, dz};
		double[] mn = {minX, minY, minZ};
		double[] mx = {maxX, maxY, maxZ};

		for (int i = 0; i < 3; i++) {
			if (Math.abs(d[i]) < 1e-9) {
				if (o[i] < mn[i] || o[i] > mx[i]) {
					return Double.NaN;
				}
			} else {
				double invD = 1.0 / d[i];
				double t1 = (mn[i] - o[i]) * invD;
				double t2 = (mx[i] - o[i]) * invD;
				if (t1 > t2) {
					double tmp = t1;
					t1 = t2;
					t2 = tmp;
				}
				tMin = Math.max(tMin, t1);
				tMax = Math.min(tMax, t2);
				if (tMin > tMax) {
					return Double.NaN;
				}
			}
		}
		if (tMax < 0.0) {
			return Double.NaN;
		}
		return tMin >= 0.0 ? tMin : 0.0;
	}

	private static boolean isFiniteVec3(double x, double y, double z) {
		return Double.isFinite(x) && Double.isFinite(y) && Double.isFinite(z);
	}
}
