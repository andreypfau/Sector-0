package com.sector0.client.input;

import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ArmorPlateDef;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WheelDef;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.VehicleClientEntity;
import java.util.ArrayList;
import java.util.List;
import java.util.Objects;
import java.util.Optional;
import java.util.OptionalDouble;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Pure-Java oriented bounding box (OBB) geometry engine for Sector-0 vehicles:
 * ray-OBB LOS boarding checks, camera anti-clipping containment/pushout, and
 * solid player-AABB-vs-vehicle-OBB walking/deck-climbing/side-collision resolution.
 */
public final class VehicleCollisionHelper {
	public static final double ENTER_SURFACE_REACH_M = 2.8;
	public static final double CAB_DOOR_REACH_M = 2.0;
	public static final double CAB_DOOR_MIN_FORWARD_DOT = 0.50;
	public static final float ENTER_OBB_INFLATE_M = 0.5f;
	public static final double ENTER_MIN_FORWARD_DOT = 0.45;
	public static final float CAMERA_BOX_MARGIN_M = 0.28f;
	public static final float CAMERA_WALL_PULLBACK_M = 0.25f;

	private static final double VEHICLE_BROADPHASE_RADIUS_M = 12.0;
	private static final double MAX_PUSHOUT_PER_TICK_M = 0.55;
	public static final float OPEN_CAB_DOOR_MIN_PROGRESS = 0.06f;
	private static final float DOOR_BUMP_IMPULSE_GAIN = 32.0f;
	private static final float DOOR_BUMP_MAX_IMPULSE_RAD_S = 7.5f;
	private static final double DOOR_BUMP_YIELD_FACTOR = 0.78;

	@FunctionalInterface
	public interface OcclusionCheck {
		boolean isOccluded(double rayHitDistanceM);
	}

	@FunctionalInterface
	public interface RayHitDistance {
		/** Returns hit distance along ray from start to end, or {@code Double.NaN} / negative on miss. */
		double cast(double startX, double startY, double startZ, double endX, double endY, double endZ);
	}

	/**
	 * World-space oriented bounding box defined by center, orthonormal axes, and half-extents (meters).
	 */
	public record WorldObb(
		double cx,
		double cy,
		double cz,
		Vector3f axisX,
		Vector3f axisY,
		Vector3f axisZ,
		float hx,
		float hy,
		float hz
	) {
		public WorldObb {
			axisX = new Vector3f(Objects.requireNonNull(axisX, "axisX"));
			axisY = new Vector3f(Objects.requireNonNull(axisY, "axisY"));
			axisZ = new Vector3f(Objects.requireNonNull(axisZ, "axisZ"));
		}

		public boolean containsPoint(double px, double py, double pz, float inflateM) {
			double rx = px - cx;
			double ry = py - cy;
			double rz = pz - cz;
			double lx = rx * axisX.x + ry * axisX.y + rz * axisX.z;
			double ly = rx * axisY.x + ry * axisY.y + rz * axisY.z;
			double lz = rx * axisZ.x + ry * axisZ.y + rz * axisZ.z;
			return Math.abs(lx) <= (double) hx + inflateM
				&& Math.abs(ly) <= (double) hy + inflateM
				&& Math.abs(lz) <= (double) hz + inflateM;
		}

		public double surfaceDistance(double px, double py, double pz) {
			double rx = px - cx;
			double ry = py - cy;
			double rz = pz - cz;
			double lx = rx * axisX.x + ry * axisX.y + rz * axisX.z;
			double ly = rx * axisY.x + ry * axisY.y + rz * axisY.z;
			double lz = rx * axisZ.x + ry * axisZ.y + rz * axisZ.z;
			double dx = Math.max(0.0, Math.abs(lx) - hx);
			double dy = Math.max(0.0, Math.abs(ly) - hy);
			double dz = Math.max(0.0, Math.abs(lz) - hz);
			return Math.sqrt(dx * dx + dy * dy + dz * dz);
		}

		public double[] closestPoint(double px, double py, double pz) {
			double rx = px - cx;
			double ry = py - cy;
			double rz = pz - cz;
			double lx = Math.clamp(rx * axisX.x + ry * axisX.y + rz * axisX.z, -(double) hx, (double) hx);
			double ly = Math.clamp(rx * axisY.x + ry * axisY.y + rz * axisY.z, -(double) hy, (double) hy);
			double lz = Math.clamp(rx * axisZ.x + ry * axisZ.y + rz * axisZ.z, -(double) hz, (double) hz);
			return new double[] {
				cx + axisX.x * lx + axisY.x * ly + axisZ.x * lz,
				cy + axisX.y * lx + axisY.y * ly + axisZ.y * lz,
				cz + axisX.z * lx + axisY.z * ly + axisZ.z * lz
			};
		}

		public OptionalDouble rayIntersect(
			double ox, double oy, double oz,
			double dx, double dy, double dz,
			float inflateM,
			double maxDist
		) {
			double rx = ox - cx;
			double ry = oy - cy;
			double rz = oz - cz;

			double lox = rx * axisX.x + ry * axisX.y + rz * axisX.z;
			double loy = rx * axisY.x + ry * axisY.y + rz * axisY.z;
			double loz = rx * axisZ.x + ry * axisZ.y + rz * axisZ.z;

			double ldx = dx * axisX.x + dy * axisX.y + dz * axisX.z;
			double ldy = dx * axisY.x + dy * axisY.y + dz * axisY.z;
			double ldz = dx * axisZ.x + dy * axisZ.y + dz * axisZ.z;

			double tMin = 0.0;
			double tMax = maxDist;

			double[] lo = {lox, loy, loz};
			double[] ld = {ldx, ldy, ldz};
			double[] he = {(double) hx + inflateM, (double) hy + inflateM, (double) hz + inflateM};

			for (int i = 0; i < 3; i++) {
				if (Math.abs(ld[i]) < 1e-8) {
					if (lo[i] < -he[i] || lo[i] > he[i]) {
						return OptionalDouble.empty();
					}
				} else {
					double inv = 1.0 / ld[i];
					double t1 = (-he[i] - lo[i]) * inv;
					double t2 = (he[i] - lo[i]) * inv;
					if (t1 > t2) {
						double tmp = t1;
						t1 = t2;
						t2 = tmp;
					}
					if (t1 > tMin) {
						tMin = t1;
					}
					if (t2 < tMax) {
						tMax = t2;
					}
					if (tMin > tMax) {
						return OptionalDouble.empty();
					}
				}
			}
			return OptionalDouble.of(tMin);
		}

		public double worldHalfExtentY() {
			return Math.abs(axisX.y) * hx + Math.abs(axisY.y) * hy + Math.abs(axisZ.y) * hz;
		}

		public double topSurfaceYAt(double wx, double wz) {
			double halfY = worldHalfExtentY();
			if (Math.abs(axisY.y) > 0.45f) {
				double s = axisY.y >= 0.0f ? 1.0 : -1.0;
				double tx = cx + axisY.x * hy * s;
				double ty = cy + axisY.y * hy * s;
				double tz = cz + axisY.z * hy * s;
				double y = ty - (axisY.x * (wx - tx) + axisY.z * (wz - tz)) / axisY.y;
				return Math.clamp(y, cy - halfY, cy + halfY);
			}
			return cy + halfY;
		}

		public double botSurfaceYAt(double wx, double wz) {
			double halfY = worldHalfExtentY();
			if (Math.abs(axisY.y) > 0.45f) {
				double s = axisY.y >= 0.0f ? -1.0 : 1.0;
				double bx = cx + axisY.x * hy * s;
				double by = cy + axisY.y * hy * s;
				double bz = cz + axisY.z * hy * s;
				double y = by - (axisY.x * (wx - bx) + axisY.z * (wz - bz)) / axisY.y;
				return Math.clamp(y, cy - halfY, cy + halfY);
			}
			return cy - halfY;
		}
	}

	private VehicleCollisionHelper() {
	}

	/**
	 * Builds the primary hull-envelope OBB matching server boarding reach ({@code Y in [0, 2.4]}).
	 */
	public static WorldObb buildBoardingHullObb(InterpolatedVehiclePose pose, VehicleSpec spec) {
		float[] heM = effectiveHullHalfExtentsM(spec);
		return hullLocalBoxToWorld(pose, 0.0f, 1.2f, 0.0f, heM[0], 1.2f, heM[2]);
	}

	/**
	 * Builds the chassis hull OBB matching {@code QaTelemetryCollector.isCameraInsideVehicleObb}.
	 */
	public static WorldObb buildChassisHullObb(InterpolatedVehiclePose pose, VehicleSpec spec) {
		float[] heM = effectiveHullHalfExtentsM(spec);
		float hy = heM[1];
		return hullLocalBoxToWorld(pose, 0.0f, hy + 0.15f, 0.0f, heM[0], hy, heM[2]);
	}

	/**
	 * Computes a tight turret-envelope OBB in the turret yaw bone's frame from all turret-mounted armor plates.
	 */
	public static Optional<WorldObb> buildTurretEnvelopeObb(
		InterpolatedVehiclePose pose,
		VehicleSpec spec,
		boolean turretDetached
	) {
		if (turretDetached) {
			return Optional.empty();
		}
		String yawBone = spec.turret().yawBone();
		Matrix4f turretMat = pose.hullBones().get(yawBone);
		if (turretMat == null || Math.abs(turretMat.determinant()) < 1e-8f) {
			return Optional.empty();
		}
		Matrix4f invTurret = new Matrix4f(turretMat).invert();
		String pitchBone = spec.turret().pitchBone();

		float minX = Float.POSITIVE_INFINITY, minY = Float.POSITIVE_INFINITY, minZ = Float.POSITIVE_INFINITY;
		float maxX = Float.NEGATIVE_INFINITY, maxY = Float.NEGATIVE_INFINITY, maxZ = Float.NEGATIVE_INFINITY;
		boolean found = false;

		Matrix4f relMat = new Matrix4f();
		Vector3f corner = new Vector3f();
		Quaternionf plateRot = new Quaternionf();

		for (ArmorPlateDef plate : spec.armorPlates()) {
			String pb = plate.parentBone();
			if (isHullBone(pb, spec) || pb.equals(pitchBone)) {
				continue;
			}
			Matrix4f plateBoneMat = pose.hullBones().get(pb);
			if (plateBoneMat == null) {
				continue;
			}
			invTurret.mul(plateBoneMat, relMat);
			float[] c = plate.center();
			float[] he = plate.halfExtents();
			float[] rot = plate.rotationDeg();
			boolean hasRot = rot[0] != 0.0f || rot[1] != 0.0f || rot[2] != 0.0f;
			if (hasRot) {
				plateRot.identity().rotationZYX(
					(float) Math.toRadians(rot[2]),
					(float) Math.toRadians(rot[1]),
					(float) Math.toRadians(rot[0])
				);
			}
			for (int mask = 0; mask < 8; mask++) {
				float sx = ((mask & 1) == 0 ? -1.0f : 1.0f) * he[0];
				float sy = ((mask & 2) == 0 ? -1.0f : 1.0f) * he[1];
				float sz = ((mask & 4) == 0 ? -1.0f : 1.0f) * he[2];
				corner.set(sx, sy, sz);
				if (hasRot) {
					plateRot.transform(corner);
				}
				corner.add(c[0], c[1], c[2]);
				relMat.transformPosition(corner);
				minX = Math.min(minX, corner.x);
				minY = Math.min(minY, corner.y);
				minZ = Math.min(minZ, corner.z);
				maxX = Math.max(maxX, corner.x);
				maxY = Math.max(maxY, corner.y);
				maxZ = Math.max(maxZ, corner.z);
				found = true;
			}
		}

		if (!found) {
			return Optional.empty();
		}
		float[] centerGeo = {0.5f * (minX + maxX), 0.5f * (minY + maxY), 0.5f * (minZ + maxZ)};
		float[] halfGeo = {0.5f * (maxX - minX), 0.5f * (maxY - minY), 0.5f * (maxZ - minZ)};
		return Optional.of(boneGeoBoxToWorld(pose, turretMat, centerGeo, halfGeo, null));
	}

	/**
	 * Builds the stepped walkable hull OBBs (front glacis, mid hull/tracks, rear engine deck),
	 * turret envelope OBB, and main cannon barrel OBB for solid player-vs-tank walking collision.
	 */
	public static List<WorldObb> buildSolidCollisionObbs(
		InterpolatedVehiclePose pose,
		VehicleSpec spec,
		boolean turretDetached
	) {
		return buildSolidCollisionObbs(pose, spec, null, turretDetached);
	}

	/**
	 * Builds the stepped walkable hull OBBs (proportionally scaled from hull height),
	 * turret envelope OBB, and continuous main cannon barrel OBB starting at the barrel bone pivot.
	 */
	public static List<WorldObb> buildSolidCollisionObbs(
		InterpolatedVehiclePose pose,
		VehicleSpec spec,
		GeoModel geo,
		boolean turretDetached
	) {
		float[] heM = effectiveHullHalfExtentsM(spec);
		float hx = heM[0];
		float hy = heM[1];
		float hz = heM[2];
		float hullBaseTop = 2.0f * hy + 0.15f;

		List<WorldObb> obbs = new ArrayList<>(8);

		// Dynamic stepped hull deck heights proportional to spec hull height (matching server vehicle_plugin.rs).
		float zFrontSplit = -0.60f * hz;
		float zRearSplit = 0.53f * hz;

		float frontTop = hullBaseTop * 0.72f;
		float midTop = hullBaseTop * 0.88f;
		float rearTop = hullBaseTop * 1.02f;
		float fenderLedgeTop = Math.min(0.95f, frontTop - 0.10f);
		float fenderPad = spec.tracksLeft() != null ? 0.24f : 0.10f;

		obbs.add(hullBoxZRange(pose, hx + fenderPad, 0.10f, fenderLedgeTop, -(hz + fenderPad), hz + fenderPad));
		obbs.add(hullBoxZRange(pose, hx, 0.10f, frontTop, -hz, zFrontSplit));
		obbs.add(hullBoxZRange(pose, hx, 0.10f, midTop, zFrontSplit - 0.05f, zRearSplit + 0.05f));
		obbs.add(hullBoxZRange(pose, hx, 0.10f, rearTop, zRearSplit, hz));

		if (spec.tracksLeft() == null && spec.wheeled() != null) {
			for (ArmorPlateDef plate : spec.armorPlates()) {
				String pb = plate.parentBone();
				if (!("cab".equals(pb) || "hood".equals(pb) || "equipment_deck".equals(pb))) {
					continue;
				}
				float[] plateHe = plate.halfExtents();
				if (Math.min(plateHe[0], Math.min(plateHe[1], plateHe[2])) < 2.0f) {
					continue;
				}
				Matrix4f boneMat = pose.hullBones().get(pb);
				if (boneMat != null) {
					obbs.add(boneGeoBoxToWorld(pose, boneMat, plate.center(), plateHe, plate.rotationDeg()));
				}
			}
		}

		buildTurretEnvelopeObb(pose, spec, turretDetached).ifPresent(obbs::add);

		if (!turretDetached) {
			buildMainBarrelObb(pose, spec, geo).ifPresent(obbs::add);
		}
		return obbs;
	}

	/**
	 * Builds tight visual-surface OBBs for shell casing collision using actual oriented armor plates
	 * plus an inset lower hull core and main barrel (no oversized walkable fender air-pads,
	 * no inflated engine-deck ceiling, and no giant enclosing turret air-box).
	 */
	public static List<WorldObb> buildCasingCollisionObbs(
		InterpolatedVehiclePose pose,
		VehicleSpec spec,
		GeoModel geo,
		boolean turretDetached
	) {
		List<ArmorPlateDef> plates = spec.armorPlates();
		if (plates == null || plates.isEmpty()) {
			return buildSolidCollisionObbs(pose, spec, geo, turretDetached);
		}
		List<WorldObb> obbs = new ArrayList<>(plates.size() + 3);
		float[] heM = effectiveHullHalfExtentsM(spec);
		float hullBaseTop = 2.0f * heM[1] + 0.15f;
		// Inset inner chassis core strictly underneath visual deck plates so small cartridges cannot slip into hollow seams.
		obbs.add(hullBoxZRange(
			pose,
			heM[0] * 0.92f,
			0.12f,
			Math.max(0.40f, hullBaseTop * 0.72f),
			-heM[2] * 0.94f,
			heM[2] * 0.94f
		));
		for (ArmorPlateDef plate : plates) {
			String id = plate.id();
			if (id != null && id.contains("belly")) {
				continue;
			}
			String pb = plate.parentBone();
			if (turretDetached && !isHullBone(pb, spec)) {
				continue;
			}
			Matrix4f boneMat = pose.hullBones().get(pb);
			if (boneMat == null) {
				continue;
			}
			float[] he = plate.halfExtents();
			if (he[0] <= 0.1f || he[1] <= 0.1f || he[2] <= 0.1f) {
				continue;
			}
			obbs.add(boneGeoBoxToWorld(pose, boneMat, plate.center(), he, plate.rotationDeg()));
		}
		if (!turretDetached) {
			buildMainBarrelObb(pose, spec, geo).ifPresent(obbs::add);
		}
		return obbs;
	}

	/**
	 * Tests whether a world point lies inside the vehicle's hull OBB, turret envelope OBB,
	 * wheeled tires (when trackless), or any individual armor plate OBB (each inflated by {@code marginM}).
	 */
	public static boolean isPointInsideVehicle(
		double px, double py, double pz,
		InterpolatedVehiclePose pose,
		VehicleSpec spec,
		boolean turretDetached,
		float marginM
	) {
		if (buildChassisHullObb(pose, spec).containsPoint(px, py, pz, marginM)) {
			return true;
		}
		Optional<WorldObb> turretObb = buildTurretEnvelopeObb(pose, spec, turretDetached);
		if (turretObb.isPresent() && turretObb.get().containsPoint(px, py, pz, marginM)) {
			return true;
		}
		if (spec.tracksLeft() == null && spec.wheeled() != null) {
			for (WheelDef wheel : spec.wheeled().wheels()) {
				Matrix4f wheelMat = pose.hullBones().get(wheel.bone());
				if (wheelMat == null) {
					continue;
				}
				float[] halfGeo = {Math.abs(wheel.widthU()) * 0.5f, Math.abs(wheel.radiusU()), Math.abs(wheel.radiusU())};
				WorldObb wheelObb = boneGeoBoxToWorld(pose, wheelMat, wheel.center(), halfGeo, null);
				if (wheelObb.containsPoint(px, py, pz, marginM)) {
					return true;
				}
			}
		}
		for (ArmorPlateDef plate : spec.armorPlates()) {
			if (turretDetached && !isHullBone(plate.parentBone(), spec)) {
				continue;
			}
			Matrix4f boneMat = pose.hullBones().get(plate.parentBone());
			if (boneMat == null) {
				continue;
			}
			WorldObb plateObb = boneGeoBoxToWorld(pose, boneMat, plate.center(), plate.halfExtents(), plate.rotationDeg());
			if (plateObb.containsPoint(px, py, pz, marginM)) {
				return true;
			}
		}
		return false;
	}

	/**
	 * Pushes a camera point cleanly outside the inflated hull, turret, wheel, and armor-plate OBBs.
	 * Strongly favors lifting upward (+Y) above the turret roof when above mid-hull height.
	 */
	public static double[] pushPointOutsideVehicle(
		double px, double py, double pz,
		InterpolatedVehiclePose pose,
		VehicleSpec spec,
		boolean turretDetached,
		float marginM
	) {
		List<WorldObb> volumes = new ArrayList<>(spec.armorPlates().size() + 8);
		volumes.add(buildChassisHullObb(pose, spec));
		buildTurretEnvelopeObb(pose, spec, turretDetached).ifPresent(volumes::add);
		if (spec.tracksLeft() == null && spec.wheeled() != null) {
			for (WheelDef wheel : spec.wheeled().wheels()) {
				Matrix4f wheelMat = pose.hullBones().get(wheel.bone());
				if (wheelMat != null) {
					float[] halfGeo = {Math.abs(wheel.widthU()) * 0.5f, Math.abs(wheel.radiusU()), Math.abs(wheel.radiusU())};
					volumes.add(boneGeoBoxToWorld(pose, wheelMat, wheel.center(), halfGeo, null));
				}
			}
		}
		for (ArmorPlateDef plate : spec.armorPlates()) {
			if (turretDetached && !isHullBone(plate.parentBone(), spec)) {
				continue;
			}
			Matrix4f boneMat = pose.hullBones().get(plate.parentBone());
			if (boneMat != null) {
				volumes.add(boneGeoBoxToWorld(pose, boneMat, plate.center(), plate.halfExtents(), plate.rotationDeg()));
			}
		}

		double cx = px;
		double cy = py;
		double cz = pz;
		for (int pass = 0; pass < 4; pass++) {
			boolean moved = false;
			for (WorldObb obb : volumes) {
				if (!obb.containsPoint(cx, cy, cz, marginM)) {
					continue;
				}
				double rx = cx - obb.cx();
				double ry = cy - obb.cy();
				double rz = cz - obb.cz();
				double lx = rx * obb.axisX().x + ry * obb.axisX().y + rz * obb.axisX().z;
				double ly = rx * obb.axisY().x + ry * obb.axisY().y + rz * obb.axisY().z;
				double lz = rx * obb.axisZ().x + ry * obb.axisZ().y + rz * obb.axisZ().z;

				double ex = (double) obb.hx() + marginM + 0.04;
				double ey = (double) obb.hy() + marginM + 0.04;
				double ez = (double) obb.hz() + marginM + 0.04;

				double penX = ex - Math.abs(lx);
				double penUpY = ey - ly;
				double penZ = ez - Math.abs(lz);

				// Prefer lifting straight out the top face if it isn't hugely deeper than horizontal pushout.
				if (obb.axisY().y > 0.5f && penUpY > 0.0 && penUpY <= Math.min(penX, penZ) + 0.8) {
					cx += obb.axisY().x * penUpY;
					cy += obb.axisY().y * penUpY;
					cz += obb.axisY().z * penUpY;
				} else if (penX <= penZ) {
					double sign = lx >= 0.0 ? 1.0 : -1.0;
					cx += obb.axisX().x * sign * penX;
					cy += obb.axisX().y * sign * penX;
					cz += obb.axisX().z * sign * penX;
				} else {
					double sign = lz >= 0.0 ? 1.0 : -1.0;
					cx += obb.axisZ().x * sign * penZ;
					cy += obb.axisZ().y * sign * penZ;
					cz += obb.axisZ().z * sign * penZ;
				}
				moved = true;
			}
			if (!moved) {
				break;
			}
		}
		return new double[] {cx, cy, cz};
	}

	/**
	 * Casts center + 8 corner rays of a {@code +-boxMarginM} padded box from the orbit pivot along
	 * {@code (backDirX, backDirY, backDirZ)} and returns the minimum safe spring-arm distance after
	 * subtracting {@code pullbackM}. Measuring each hit from its own shifted ray origin avoids the
	 * vanilla {@code Camera.getMaxZoom} diagonal overestimate that clips into walls at oblique pitch.
	 */
	public static float computeSafeSpringArmDistance(
		double pivotX, double pivotY, double pivotZ,
		double backDirX, double backDirY, double backDirZ,
		float desiredDistM,
		float boxMarginM,
		float pullbackM,
		RayHitDistance rayCaster
	) {
		if (!Float.isFinite(desiredDistM) || desiredDistM <= 0.0f || rayCaster == null) {
			return Math.max(0.0f, Float.isFinite(desiredDistM) ? desiredDistM : 0.0f);
		}
		double dirLenSq = backDirX * backDirX + backDirY * backDirY + backDirZ * backDirZ;
		if (!Double.isFinite(dirLenSq) || dirLenSq < 1e-8) {
			return desiredDistM;
		}
		double invLen = 1.0 / Math.sqrt(dirLenSq);
		double dx = backDirX * invLen;
		double dy = backDirY * invLen;
		double dz = backDirZ * invLen;

		double margin = Math.max(0.0, boxMarginM);
		double pull = Math.max(0.0, pullbackM);
		double castDist = desiredDistM + pull;
		double minSafe = desiredDistM;

		// Index -1 = center ray; indices 0..7 = 8 corners of padded box.
		for (int i = -1; i < 8; i++) {
			double ox = i < 0 ? 0.0 : (((i & 1) == 0 ? -1.0 : 1.0) * margin);
			double oy = i < 0 ? 0.0 : ((((i >> 1) & 1) == 0 ? -1.0 : 1.0) * margin);
			double oz = i < 0 ? 0.0 : ((((i >> 2) & 1) == 0 ? -1.0 : 1.0) * margin);
			double sx = pivotX + ox;
			double sy = pivotY + oy;
			double sz = pivotZ + oz;
			double ex = sx + dx * castDist;
			double ey = sy + dy * castDist;
			double ez = sz + dz * castDist;
			double hitDist = rayCaster.cast(sx, sy, sz, ex, ey, ez);
			if (Double.isFinite(hitDist) && hitDist >= 0.0) {
				double safe = Math.max(0.0, hitDist - pull);
				if (safe < minSafe) {
					minSafe = safe;
				}
			}
		}
		return (float) Math.clamp(minSafe, 0.0, desiredDistM);
	}

	public record CabDoorHit(boolean leftSide, double hitDistM, double[] anchorWorld) {
	}

	/**
	 * Builds the live world-space OBB for an open cab door bone ({@code "door_left"} or {@code "door_right"})
	 * directly from its transformed {@code .geo.json} cube geometry.
	 */
	public static Optional<WorldObb> buildOpenCabDoorObb(
		InterpolatedVehiclePose pose,
		GeoModel geo,
		String boneName
	) {
		return buildCabDoorObb(pose, geo, boneName, false);
	}

	public static Optional<WorldObb> buildCabDoorObb(
		InterpolatedVehiclePose pose,
		GeoModel geo,
		String boneName,
		boolean useClosedCabFrame
	) {
		if (pose == null || geo == null || boneName == null) {
			return Optional.empty();
		}
		Matrix4f boneMat = useClosedCabFrame ? pose.hullBones().get("cab") : pose.hullBones().get(boneName);
		GeoBone bone = geo.findBone(boneName).orElse(null);
		if (boneMat == null || bone == null || bone.quads().isEmpty()) {
			return Optional.empty();
		}
		float minX = Float.POSITIVE_INFINITY, minY = Float.POSITIVE_INFINITY, minZ = Float.POSITIVE_INFINITY;
		float maxX = Float.NEGATIVE_INFINITY, maxY = Float.NEGATIVE_INFINITY, maxZ = Float.NEGATIVE_INFINITY;
		for (BakedQuad q : bone.quads()) {
			BakedVertex[] verts = q.vertices();
			for (int i = 0; i < verts.length; i++) {
				BakedVertex v = verts[i];
				minX = Math.min(minX, v.x());
				minY = Math.min(minY, v.y());
				minZ = Math.min(minZ, v.z());
				maxX = Math.max(maxX, v.x());
				maxY = Math.max(maxY, v.y());
				maxZ = Math.max(maxZ, v.z());
			}
		}
		if (!Float.isFinite(minX) || !Float.isFinite(maxX)) {
			return Optional.empty();
		}
		float[] centerGeo = {0.5f * (minX + maxX), 0.5f * (minY + maxY), 0.5f * (minZ + maxZ)};
		float[] halfGeo = {
			Math.max(1.2f, 0.5f * (maxX - minX)),
			Math.max(1.0f, 0.5f * (maxY - minY)),
			Math.max(1.0f, 0.5f * (maxZ - minZ))
		};
		return Optional.of(boneGeoBoxToWorld(pose, boneMat, centerGeo, halfGeo, null));
	}

	/**
	 * Strict proximity and look-ray check against the player's side cab door ({@code door_left}/{@code door_right})
	 * or open cab doorway frame within {@code maxDoorReachM} (never matches from the rear rocket pod or far away).
	 */
	public static Optional<CabDoorHit> rayIntersectCabDoor(
		double eyeX, double eyeY, double eyeZ,
		double dirX, double dirY, double dirZ,
		VehicleClientEntity vehicle,
		VehicleAssets va,
		long frameTimeNs,
		double maxDoorReachM
	) {
		if (vehicle == null || va == null || vehicle.isKnockedOut()
			|| !Double.isFinite(maxDoorReachM) || maxDoorReachM <= 0.0) {
			return Optional.empty();
		}
		double lenSq = dirX * dirX + dirY * dirY + dirZ * dirZ;
		if (!Double.isFinite(lenSq) || lenSq < 1e-8) {
			return Optional.empty();
		}
		double invLen = 1.0 / Math.sqrt(lenSq);
		double ux = dirX * invLen;
		double uy = dirY * invLen;
		double uz = dirZ * invLen;

		InterpolatedVehiclePose pose = Sector0WorldRenderer.interpolatePoseNs(vehicle, va, frameTimeNs);
		boolean leftSide = VehicleInputController.isPlayerOnLeftDoorSide(vehicle, pose, eyeX, eyeY, eyeZ);
		String doorBone = leftSide ? "door_left" : "door_right";
		WorldObb liveDoor = buildCabDoorObb(pose, va.geo(), doorBone, false).orElse(null);
		WorldObb closedFrame = buildCabDoorObb(pose, va.geo(), doorBone, true).orElse(null);
		if (liveDoor == null && closedFrame == null) {
			return Optional.empty();
		}

		boolean doorOpen = vehicle.isCabDoorOpen(leftSide);
		double liveDist = liveDoor != null ? liveDoor.surfaceDistance(eyeX, eyeY, eyeZ) : Double.POSITIVE_INFINITY;
		double frameDist = (doorOpen && closedFrame != null)
			? closedFrame.surfaceDistance(eyeX, eyeY, eyeZ)
			: Double.POSITIVE_INFINITY;
		double surfDist = Math.min(liveDist, frameDist);
		if (surfDist > maxDoorReachM) {
			return Optional.empty();
		}

		double maxRay = maxDoorReachM + 0.65;
		WorldObb anchorObb = (doorOpen && closedFrame != null) ? closedFrame : (liveDoor != null ? liveDoor : closedFrame);
		double[] anchor = {anchorObb.cx(), anchorObb.cy() + 0.06, anchorObb.cz()};

		// 1. Strict forward ray against live door panel or open doorway frame.
		double strictHit = Double.POSITIVE_INFINITY;
		if (liveDoor != null) {
			OptionalDouble h = liveDoor.rayIntersect(eyeX, eyeY, eyeZ, ux, uy, uz, 0.0f, maxRay);
			if (h.isPresent()) {
				strictHit = Math.min(strictHit, h.getAsDouble());
			}
		}
		if (doorOpen && closedFrame != null) {
			OptionalDouble h = closedFrame.rayIntersect(eyeX, eyeY, eyeZ, ux, uy, uz, 0.0f, maxRay);
			if (h.isPresent()) {
				strictHit = Math.min(strictHit, h.getAsDouble());
			}
		}
		if (Double.isFinite(strictHit)) {
			return Optional.of(new CabDoorHit(leftSide, strictHit, anchor));
		}

		// 2. Tight grace inflate (+0.32 m) only when actively looking toward the door (dot >= 0.50).
		WorldObb nearest = frameDist < liveDist ? closedFrame : (liveDoor != null ? liveDoor : closedFrame);
		double[] targetPt = surfDist > 1e-4
			? nearest.closestPoint(eyeX, eyeY, eyeZ)
			: new double[] {nearest.cx(), nearest.cy(), nearest.cz()};
		double toX = targetPt[0] - eyeX;
		double toY = targetPt[1] - eyeY;
		double toZ = targetPt[2] - eyeZ;
		double toLenSq = toX * toX + toY * toY + toZ * toZ;
		double forwardDot = toLenSq > 1e-8
			? (ux * toX + uy * toY + uz * toZ) / Math.sqrt(toLenSq)
			: -1.0;
		if (forwardDot < CAB_DOOR_MIN_FORWARD_DOT) {
			return Optional.empty();
		}

		double graceHit = Double.POSITIVE_INFINITY;
		if (liveDoor != null) {
			OptionalDouble h = liveDoor.rayIntersect(eyeX, eyeY, eyeZ, ux, uy, uz, 0.32f, maxRay);
			if (h.isPresent()) {
				graceHit = Math.min(graceHit, h.getAsDouble());
			}
		}
		if (doorOpen && closedFrame != null) {
			OptionalDouble h = closedFrame.rayIntersect(eyeX, eyeY, eyeZ, ux, uy, uz, 0.32f, maxRay);
			if (h.isPresent()) {
				graceHit = Math.min(graceHit, h.getAsDouble());
			}
		}
		if (!Double.isFinite(graceHit)) {
			return Optional.empty();
		}
		return Optional.of(new CabDoorHit(leftSide, Math.max(graceHit, surfDist), anchor));
	}

	/**
	 * Computes the exact 3D world-space hit point where the player's crosshair intersects the targeted vehicle's
	 * cab door (if cabbed) or hull/turret OBB, falling back to {@link #computeInteractionAnchorWorld}.
	 */
	public static Optional<double[]> computeLookHitPointWorld(
		double eyeX, double eyeY, double eyeZ,
		double dirX, double dirY, double dirZ,
		VehicleClientEntity vehicle,
		VehicleAssets va,
		InterpolatedVehiclePose pose,
		boolean leftSide,
		long frameTimeNs
	) {
		double lenSq = dirX * dirX + dirY * dirY + dirZ * dirZ;
		if (vehicle != null && va != null && Double.isFinite(lenSq) && lenSq > 1e-8) {
			double invLen = 1.0 / Math.sqrt(lenSq);
			double ux = dirX * invLen;
			double uy = dirY * invLen;
			double uz = dirZ * invLen;
			if (VehicleInputController.hasCabDoors(va)) {
				Optional<CabDoorHit> hit = rayIntersectCabDoor(
					eyeX, eyeY, eyeZ, ux, uy, uz, vehicle, va, frameTimeNs, CAB_DOOR_REACH_M
				);
				if (hit.isPresent()) {
					double d = hit.get().hitDistM();
					return Optional.of(new double[] {eyeX + ux * d, eyeY + uy * d, eyeZ + uz * d});
				}
			} else {
				OptionalDouble hit = rayIntersectVehicleObb(
					eyeX, eyeY, eyeZ, ux, uy, uz, vehicle, va, frameTimeNs, ENTER_SURFACE_REACH_M
				);
				if (hit.isPresent()) {
					double d = hit.getAsDouble();
					return Optional.of(new double[] {eyeX + ux * d, eyeY + uy * d, eyeZ + uz * d});
				}
			}
		}
		return computeInteractionAnchorWorld(vehicle, va, pose, leftSide, eyeX, eyeY, eyeZ);
	}

	/**
	 * Computes the 3D world-space anchor for the vehicle interaction callout bubble (door handle/doorway for
	 * cabbed vehicles; nearest hull surface point at eye height for non-cab armor).
	 */
	public static Optional<double[]> computeInteractionAnchorWorld(
		VehicleClientEntity vehicle,
		VehicleAssets va,
		InterpolatedVehiclePose pose,
		boolean leftSide,
		double eyeX, double eyeY, double eyeZ
	) {
		if (vehicle == null || va == null || pose == null) {
			return Optional.empty();
		}
		if (VehicleInputController.hasCabDoors(va)) {
			String doorBone = leftSide ? "door_left" : "door_right";
			boolean open = vehicle.isCabDoorOpen(leftSide);
			WorldObb doorObb = buildCabDoorObb(pose, va.geo(), doorBone, open)
				.or(() -> buildCabDoorObb(pose, va.geo(), doorBone, !open))
				.orElse(null);
			if (doorObb != null) {
				return Optional.of(new double[] {doorObb.cx(), doorObb.cy() + 0.08, doorObb.cz()});
			}
		}
		WorldObb hullObb = buildBoardingHullObb(pose, va.spec());
		double[] pt = hullObb.closestPoint(eyeX, eyeY, eyeZ);
		return Optional.of(new double[] {pt[0], Math.max(pt[1], hullObb.cy() + 0.15), pt[2]});
	}

	/**
	 * Raycasts from {@code (ox, oy, oz)} along {@code (dx, dy, dz)} up to {@code maxDist} against all Sector-0
	 * vehicles other than {@code excludeVehicleId} (hull, turret, and wheeled cab/hood plates) and returns the
	 * nearest hit distance for 3rd-person aim &amp; LRF target convergence.
	 */
	public static OptionalDouble raycastOtherVehicleDistance(
		double ox, double oy, double oz,
		double dx, double dy, double dz,
		double maxDist,
		int excludeVehicleId,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		long frameTimeNs
	) {
		if (worldState == null || assets == null || !Double.isFinite(maxDist) || maxDist <= 0.0) {
			return OptionalDouble.empty();
		}
		double lenSq = dx * dx + dy * dy + dz * dz;
		if (!Double.isFinite(lenSq) || lenSq < 1e-8) {
			return OptionalDouble.empty();
		}
		double invLen = 1.0 / Math.sqrt(lenSq);
		double ux = dx * invLen;
		double uy = dy * invLen;
		double uz = dz * invLen;

		double bestT = maxDist;
		boolean hitAny = false;
		for (VehicleClientEntity veh : worldState.vehicles()) {
			if (veh.vehicleId() == excludeVehicleId) {
				continue;
			}
			double[] vp = veh.currState().pos();
			double px = vp[0] - ox;
			double py = vp[1] + 1.4 - oy;
			double pz = vp[2] - oz;
			double proj = Math.clamp(px * ux + py * uy + pz * uz, 0.0, bestT);
			double cx = px - ux * proj;
			double cy = py - uy * proj;
			double cz = pz - uz * proj;
			if (cx * cx + cy * cy + cz * cz > 64.0) {
				continue;
			}
			VehicleAssets va;
			try {
				va = assets.get(veh.specId());
			} catch (RuntimeException ex) {
				continue;
			}
			InterpolatedVehiclePose pose = Sector0WorldRenderer.interpolatePoseNs(veh, va, frameTimeNs);
			OptionalDouble hullHit = buildChassisHullObb(pose, va.spec()).rayIntersect(ox, oy, oz, ux, uy, uz, 0.0f, bestT);
			if (hullHit.isPresent() && hullHit.getAsDouble() > 0.0 && hullHit.getAsDouble() < bestT) {
				bestT = hullHit.getAsDouble();
				hitAny = true;
			}
			Optional<WorldObb> turretObb = buildTurretEnvelopeObb(pose, va.spec(), veh.isTurretDetached());
			if (turretObb.isPresent()) {
				OptionalDouble turretHit = turretObb.get().rayIntersect(ox, oy, oz, ux, uy, uz, 0.0f, bestT);
				if (turretHit.isPresent() && turretHit.getAsDouble() > 0.0 && turretHit.getAsDouble() < bestT) {
					bestT = turretHit.getAsDouble();
					hitAny = true;
				}
			}
			if (va.spec().tracksLeft() == null && va.spec().wheeled() != null) {
				for (ArmorPlateDef plate : va.spec().armorPlates()) {
					String pb = plate.parentBone();
					if (!("cab".equals(pb) || "hood".equals(pb) || "equipment_deck".equals(pb))) {
						continue;
					}
					Matrix4f boneMat = pose.hullBones().get(pb);
					if (boneMat == null) {
						continue;
					}
					OptionalDouble plateHit = boneGeoBoxToWorld(pose, boneMat, plate.center(), plate.halfExtents(), plate.rotationDeg())
						.rayIntersect(ox, oy, oz, ux, uy, uz, 0.0f, bestT);
					if (plateHit.isPresent() && plateHit.getAsDouble() > 0.0 && plateHit.getAsDouble() < bestT) {
						bestT = plateHit.getAsDouble();
						hitAny = true;
					}
				}
			}
		}
		return hitAny ? OptionalDouble.of(bestT) : OptionalDouble.empty();
	}

	/**
	 * Tests whether the world segment from {@code (x0,y0,z0)} to {@code (x1,y1,z1)} is blocked by
	 * any live or wrecked vehicle's solid hull or turret OBB (used to occlude remote player nametags).
	 */
	public static boolean isSegmentOccludedByVehicle(
		double x0, double y0, double z0,
		double x1, double y1, double z1,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		long frameTimeNs
	) {
		double dx = x1 - x0;
		double dy = y1 - y0;
		double dz = z1 - z0;
		double distSq = dx * dx + dy * dy + dz * dz;
		if (!Double.isFinite(distSq) || distSq < 0.0625) {
			return false;
		}
		double dist = Math.sqrt(distSq);
		double ux = dx / dist;
		double uy = dy / dist;
		double uz = dz / dist;
		double maxT = dist - 0.10;
		if (maxT <= 0.15) {
			return false;
		}

		for (VehicleClientEntity veh : worldState.vehicles()) {
			double[] vp = veh.currState().pos();
			// Point-to-segment broadphase reject (vehicles fit inside 8m sphere).
			double px = vp[0] - x0;
			double py = vp[1] + 1.4 - y0;
			double pz = vp[2] - z0;
			double proj = Math.clamp(px * ux + py * uy + pz * uz, 0.0, dist);
			double cx = px - ux * proj;
			double cy = py - uy * proj;
			double cz = pz - uz * proj;
			if (cx * cx + cy * cy + cz * cz > 64.0) {
				continue;
			}
			VehicleAssets va;
			try {
				va = assets.get(veh.specId());
			} catch (RuntimeException ex) {
				continue;
			}
			InterpolatedVehiclePose pose = Sector0WorldRenderer.interpolatePoseNs(veh, va, frameTimeNs);
			WorldObb hullObb = buildChassisHullObb(pose, va.spec());
			OptionalDouble hitHull = hullObb.rayIntersect(x0, y0, z0, ux, uy, uz, 0.0f, maxT);
			if (hitHull.isPresent() && hitHull.getAsDouble() > 0.15) {
				return true;
			}
			Optional<WorldObb> turretObb = buildTurretEnvelopeObb(pose, va.spec(), veh.isTurretDetached());
			if (turretObb.isPresent()) {
				OptionalDouble hitTurret = turretObb.get().rayIntersect(x0, y0, z0, ux, uy, uz, 0.0f, maxT);
				if (hitTurret.isPresent() && hitTurret.getAsDouble() > 0.15) {
					return true;
				}
			}
		}
		return false;
	}

	/**
	 * Tests whether an unseated player's crosshair ray targets a vehicle within {@code maxSurfaceDistM}
	 * ({@code <= 3.5 m}) of the hull/turret OBB surface. Requires either a strict forward ray hit on
	 * the uninflated hull/turret OBB OR a forward look dot-product {@code >= 0.45} toward the nearest
	 * hull/turret point (never allows blind back-turned proximity boarding).
	 */
	public static OptionalDouble rayIntersectVehicleObb(
		double eyeX, double eyeY, double eyeZ,
		double dirX, double dirY, double dirZ,
		VehicleClientEntity vehicle,
		VehicleAssets va,
		long frameTimeNs,
		double maxSurfaceDistM
	) {
		if (vehicle == null || va == null || vehicle.isKnockedOut()) {
			return OptionalDouble.empty();
		}
		double lenSq = dirX * dirX + dirY * dirY + dirZ * dirZ;
		if (!Double.isFinite(lenSq) || lenSq < 1e-8) {
			return OptionalDouble.empty();
		}
		double invLen = 1.0 / Math.sqrt(lenSq);
		double ux = dirX * invLen;
		double uy = dirY * invLen;
		double uz = dirZ * invLen;

		InterpolatedVehiclePose pose = Sector0WorldRenderer.interpolatePoseNs(vehicle, va, frameTimeNs);
		WorldObb hullObb = buildBoardingHullObb(pose, va.spec());
		Optional<WorldObb> turretObb = buildTurretEnvelopeObb(pose, va.spec(), vehicle.isTurretDetached());

		double hullDist = hullObb.surfaceDistance(eyeX, eyeY, eyeZ);
		double turretDist = turretObb.isPresent()
			? turretObb.get().surfaceDistance(eyeX, eyeY, eyeZ)
			: Double.POSITIVE_INFINITY;
		double surfDist = Math.min(hullDist, turretDist);
		if (surfDist > maxSurfaceDistM) {
			return OptionalDouble.empty();
		}

		double maxRay = maxSurfaceDistM + 1.5;

		// 1. Direct forward crosshair intersection with uninflated hull or turret OBB.
		if (surfDist > 1e-4) {
			OptionalDouble strictHull = hullObb.rayIntersect(eyeX, eyeY, eyeZ, ux, uy, uz, 0.0f, maxRay);
			OptionalDouble strictTurret = turretObb.isPresent()
				? turretObb.get().rayIntersect(eyeX, eyeY, eyeZ, ux, uy, uz, 0.0f, maxRay)
				: OptionalDouble.empty();
			if (strictHull.isPresent() && strictTurret.isPresent()) {
				return OptionalDouble.of(Math.min(strictHull.getAsDouble(), strictTurret.getAsDouble()));
			}
			if (strictHull.isPresent()) {
				return strictHull;
			}
			if (strictTurret.isPresent()) {
				return strictTurret;
			}
		}

		// 2. Inflated grace hit / close-range facing check: strictly requires forward look dot >= 0.45.
		WorldObb nearestObb = turretDist < hullDist ? turretObb.get() : hullObb;
		double[] targetPt = surfDist > 1e-4
			? nearestObb.closestPoint(eyeX, eyeY, eyeZ)
			: new double[] {nearestObb.cx(), nearestObb.cy(), nearestObb.cz()};
		double toX = targetPt[0] - eyeX;
		double toY = targetPt[1] - eyeY;
		double toZ = targetPt[2] - eyeZ;
		double toLenSq = toX * toX + toY * toY + toZ * toZ;
		double forwardDot = toLenSq > 1e-8
			? (ux * toX + uy * toY + uz * toZ) / Math.sqrt(toLenSq)
			: -1.0;
		if (forwardDot < ENTER_MIN_FORWARD_DOT) {
			return OptionalDouble.empty();
		}

		OptionalDouble hitHull = hullObb.rayIntersect(eyeX, eyeY, eyeZ, ux, uy, uz, ENTER_OBB_INFLATE_M, maxRay);
		OptionalDouble hitTurret = turretObb.isPresent()
			? turretObb.get().rayIntersect(eyeX, eyeY, eyeZ, ux, uy, uz, ENTER_OBB_INFLATE_M, maxRay)
			: OptionalDouble.empty();
		OptionalDouble hit = (hitHull.isPresent() && hitTurret.isPresent())
			? OptionalDouble.of(Math.min(hitHull.getAsDouble(), hitTurret.getAsDouble()))
			: (hitHull.isPresent() ? hitHull : hitTurret);
		if (hit.isEmpty()) {
			return OptionalDouble.empty();
		}
		return OptionalDouble.of(Math.max(hit.getAsDouble(), surfDist));
	}

	/**
	 * Finds the closest non-knocked-out vehicle targeted by the player's crosshair within
	 * {@link #ENTER_SURFACE_REACH_M} and clear of solid-block occlusion.
	 */
	public static Optional<VehicleClientEntity> findLookTargetVehicle(
		double eyeX, double eyeY, double eyeZ,
		double dirX, double dirY, double dirZ,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		long frameTimeNs,
		OcclusionCheck occlusionCheck
	) {
		if (!Double.isFinite(eyeX) || !Double.isFinite(eyeY) || !Double.isFinite(eyeZ)) {
			return Optional.empty();
		}
		VehicleClientEntity best = null;
		double bestHitDist = Double.POSITIVE_INFINITY;
		for (VehicleClientEntity veh : worldState.vehicles()) {
			if (veh.isKnockedOut()) {
				continue;
			}
			double[] pos = veh.currState().pos();
			double dx = eyeX - pos[0];
			double dy = eyeY - pos[1];
			double dz = eyeZ - pos[2];
			if (dx * dx + dy * dy + dz * dz > VEHICLE_BROADPHASE_RADIUS_M * VEHICLE_BROADPHASE_RADIUS_M) {
				continue;
			}
			VehicleAssets va;
			try {
				va = assets.get(veh.specId());
			} catch (RuntimeException ex) {
				continue;
			}
			double hitDist;
			if (VehicleInputController.hasCabDoors(va)) {
				Optional<CabDoorHit> doorHit = rayIntersectCabDoor(
					eyeX, eyeY, eyeZ, dirX, dirY, dirZ, veh, va, frameTimeNs, CAB_DOOR_REACH_M
				);
				if (doorHit.isEmpty()) {
					continue;
				}
				hitDist = doorHit.get().hitDistM();
			} else {
				OptionalDouble hitOpt = rayIntersectVehicleObb(
					eyeX, eyeY, eyeZ, dirX, dirY, dirZ, veh, va, frameTimeNs, ENTER_SURFACE_REACH_M
				);
				if (hitOpt.isEmpty()) {
					continue;
				}
				hitDist = hitOpt.getAsDouble();
			}
			if (hitDist >= bestHitDist) {
				continue;
			}
			if (occlusionCheck != null && hitDist > 0.15 && occlusionCheck.isOccluded(hitDist)) {
				continue;
			}
			bestHitDist = hitDist;
			best = veh;
		}
		return Optional.ofNullable(best);
	}

	/**
	 * Resolves an unseated player AABB movement delta {@code (mx, my, mz)} against all nearby live vehicles.
	 * Supports standing/walking on top of hull glacis, engine deck, and turret roof (with {@code maxUpStep}
	 * climb-up) while solidly blocking horizontal passage through hull/tracks/turret sides.
	 */
	public static double[] resolvePlayerMovement(
		double minX, double minY, double minZ,
		double maxX, double maxY, double maxZ,
		double mx, double my, double mz,
		float maxUpStep,
		boolean onGround,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		long frameTimeNs
	) {
		double curCx = 0.5 * (minX + maxX);
		double curCy = 0.5 * (minY + maxY);
		double curCz = 0.5 * (minZ + maxZ);

		List<WorldObb> obbs = null;
		boolean bumpedOpenDoor = false;
		for (VehicleClientEntity veh : worldState.vehicles()) {
			double[] vp = veh.currState().pos();
			double ddx = curCx - vp[0];
			double ddy = curCy - vp[1];
			double ddz = curCz - vp[2];
			if (ddx * ddx + ddy * ddy + ddz * ddz > VEHICLE_BROADPHASE_RADIUS_M * VEHICLE_BROADPHASE_RADIUS_M) {
				continue;
			}
			VehicleAssets va;
			try {
				va = assets.get(veh.specId());
			} catch (RuntimeException ex) {
				continue;
			}
			InterpolatedVehiclePose pose = Sector0WorldRenderer.interpolatePoseNs(veh, va, frameTimeNs);
			if (obbs == null) {
				obbs = new ArrayList<>(6);
			}
			obbs.addAll(buildSolidCollisionObbs(pose, va.spec(), va.geo(), veh.isTurretDetached()));
			if (veh.leftDoorProgress() > OPEN_CAB_DOOR_MIN_PROGRESS
				&& resolveOpenCabDoorBump(veh, pose, va.geo(), "door_left", true, minX, minY, minZ, maxX, maxY, maxZ, mx, my, mz)) {
				bumpedOpenDoor = true;
			}
			if (veh.rightDoorProgress() > OPEN_CAB_DOOR_MIN_PROGRESS
				&& resolveOpenCabDoorBump(veh, pose, va.geo(), "door_right", false, minX, minY, minZ, maxX, maxY, maxZ, mx, my, mz)) {
				bumpedOpenDoor = true;
			}
		}
		if (obbs == null || obbs.isEmpty()) {
			return new double[] {mx, my, mz};
		}
		double[] resolved = resolvePlayerMovementAgainstObbs(minX, minY, minZ, maxX, maxY, maxZ, mx, my, mz, maxUpStep, onGround, obbs);
		if (bumpedOpenDoor) {
			// Light yielding resistance when shouldering an open swinging cab door (never snags the player).
			resolved[0] *= DOOR_BUMP_YIELD_FACTOR;
			resolved[2] *= DOOR_BUMP_YIELD_FACTOR;
		}
		return resolved;
	}

	private static boolean resolveOpenCabDoorBump(
		VehicleClientEntity veh,
		InterpolatedVehiclePose pose,
		GeoModel geo,
		String boneName,
		boolean leftSide,
		double minX, double minY, double minZ,
		double maxX, double maxY, double maxZ,
		double mx, double my, double mz
	) {
		Optional<WorldObb> doorOpt = buildOpenCabDoorObb(pose, geo, boneName);
		if (doorOpt.isEmpty()) {
			return false;
		}
		GeoBone doorBone = geo.findBone(boneName).orElse(null);
		if (doorBone == null) {
			return false;
		}
		WorldObb doorObb = doorOpt.get();
		double pxHalf = 0.5 * (maxX - minX);
		double pzHalf = 0.5 * (maxZ - minZ);
		double targetCx = 0.5 * (minX + maxX) + mx;
		double targetCz = 0.5 * (minZ + maxZ) + mz;
		double footY = minY + my;
		double headY = maxY + my;
		double topY = doorObb.topSurfaceYAt(targetCx, targetCz);
		double botY = doorObb.botSurfaceYAt(targetCx, targetCz);
		if (footY >= topY - 0.02 || headY <= botY + 0.02) {
			return false;
		}
		double midY = 0.5 * (footY + headY);
		double rx = targetCx - doorObb.cx();
		double ry = midY - doorObb.cy();
		double rz = targetCz - doorObb.cz();
		double lx = rx * doorObb.axisX().x + ry * doorObb.axisX().y + rz * doorObb.axisX().z;
		double lz = rx * doorObb.axisZ().x + ry * doorObb.axisZ().y + rz * doorObb.axisZ().z;
		double ex = (double) doorObb.hx() + Math.abs(doorObb.axisX().x) * pxHalf + Math.abs(doorObb.axisX().z) * pzHalf;
		double ez = (double) doorObb.hz() + Math.abs(doorObb.axisZ().x) * pxHalf + Math.abs(doorObb.axisZ().z) * pzHalf;
		if (ex - Math.abs(lx) <= 1e-4 || ez - Math.abs(lz) <= 1e-4) {
			return false;
		}

		double[] hingeWorld = pose.toWorldPoint(boneName, doorBone.pivot(), 1.5f);
		double[] contact = doorObb.closestPoint(targetCx, midY, targetCz);
		Vector3f lever = new Vector3f(
			(float) (contact[0] - hingeWorld[0]),
			(float) (contact[1] - hingeWorld[1]),
			(float) (contact[2] - hingeWorld[2])
		);
		Vector3f hullUp = pose.chassisRot().transform(new Vector3f(0.0f, 1.0f, 0.0f)).normalize();
		float sideSign = leftSide ? -1.0f : 1.0f;

		double moveHoriz = Math.hypot(mx, mz);
		Vector3f pushVec;
		float gain;
		if (moveHoriz > 1e-4) {
			pushVec = new Vector3f((float) mx, 0.0f, (float) mz);
			gain = DOOR_BUMP_IMPULSE_GAIN;
		} else {
			double dxAway = doorObb.cx() - targetCx;
			double dzAway = doorObb.cz() - targetCz;
			double lenAway = Math.hypot(dxAway, dzAway);
			if (lenAway < 1e-4) {
				return false;
			}
			pushVec = new Vector3f((float) (dxAway / lenAway * 0.06), 0.0f, (float) (dzAway / lenAway * 0.06));
			gain = DOOR_BUMP_IMPULSE_GAIN * 0.5f;
		}
		float tauOpen = sideSign * lever.cross(pushVec, new Vector3f()).dot(hullUp);
		float impulse = Math.clamp(tauOpen * gain, -DOOR_BUMP_MAX_IMPULSE_RAD_S, DOOR_BUMP_MAX_IMPULSE_RAD_S);
		if (Math.abs(impulse) > 0.05f) {
			veh.applyCabDoorImpulse(leftSide, impulse);
			return true;
		}
		return false;
	}

	/**
	 * Pure-math player AABB vs OBB list movement solver (directly unit-testable).
	 */
	public static double[] resolvePlayerMovementAgainstObbs(
		double minX, double minY, double minZ,
		double maxX, double maxY, double maxZ,
		double mx, double my, double mz,
		float maxUpStep,
		boolean onGround,
		List<WorldObb> obbs
	) {
		double pxHalf = 0.5 * (maxX - minX);
		double pyHeight = maxY - minY;
		double pzHalf = 0.5 * (maxZ - minZ);
		double curCx = 0.5 * (minX + maxX);
		double curCz = 0.5 * (minZ + maxZ);

		// 1) Resolve vertical movement (landing on glacis / hull / engine deck / turret roof, or ceiling head bump).
		//    Branch strictly on intended vertical direction (my) so upward snap on one OBB never flips later OBBs into ceiling checks.
		double dy = my;
		boolean supportedOnDeck = false;
		if (my <= 0.0) {
			double bestFloorY = Double.NaN;
			for (WorldObb obb : obbs) {
				if (!overlapsHorizontal(obb, curCx, minY, curCz, pxHalf, pzHalf, 1e-4)) {
					continue;
				}
				double topY = obb.topSurfaceYAt(curCx, curCz);
				if (minY >= topY - 0.10 && minY + my <= topY) {
					if (Double.isNaN(bestFloorY) || topY > bestFloorY) {
						bestFloorY = topY;
					}
				}
			}
			if (!Double.isNaN(bestFloorY)) {
				double snapDy = bestFloorY - minY;
				dy = Math.abs(snapDy) < 1e-5 ? 0.0 : snapDy;
				supportedOnDeck = true;
			}
		} else {
			for (WorldObb obb : obbs) {
				if (!overlapsHorizontal(obb, curCx, maxY, curCz, pxHalf, pzHalf, 1e-4)) {
					continue;
				}
				double botY = obb.botSurfaceYAt(curCx, curCz);
				if (maxY <= botY + 0.08 && maxY + dy > botY) {
					dy = Math.min(dy, botY - maxY);
				}
			}
		}

		double newMinY = minY + dy;
		double newMaxY = newMinY + pyHeight;

		// 2) Resolve horizontal movement against OBB sides using exact rotated-axis MTV.
		double[] flatPos = resolveHorizontal(curCx, curCz, curCx + mx, curCz + mz, newMinY, newMaxY, pxHalf, pzHalf, obbs);
		double dx = flatPos[0] - curCx;
		double dz = flatPos[1] - curCz;

		// Clamp pushout magnitude when standing still inside a moving vehicle to avoid teleport jitter.
		if (mx == 0.0 && mz == 0.0) {
			double pushLen = Math.hypot(dx, dz);
			if (pushLen > MAX_PUSHOUT_PER_TICK_M) {
				double scale = MAX_PUSHOUT_PER_TICK_M / pushLen;
				dx *= scale;
				dz *= scale;
			}
		}

		// 3) Step-up onto walkable hull/deck ledges within maxUpStep only when the candidate ledge
		//    produces a genuinely collision-free, supported landing with real forward progress
		//    (pushing into a tall turret wall never lifts Y by even 1 mm).
		boolean steppedUp = false;
		boolean horizBlocked = Math.abs(dx - mx) > 1e-4 || Math.abs(dz - mz) > 1e-4;
		boolean landedOrOnGround = onGround || supportedOnDeck || (my < 0.0 && dy > my + 1e-5);
		if (horizBlocked && landedOrOnGround && maxUpStep > 0.0f && (mx != 0.0 || mz != 0.0)) {
			double targetX = curCx + mx;
			double targetZ = curCz + mz;
			double flatProgress = dx * mx + dz * mz;
			double minGain = Math.max(1e-3, 0.15 * (mx * mx + mz * mz));

			double bestStepTop = Double.NaN;
			double bestStepDx = dx;
			double bestStepDz = dz;
			for (WorldObb obb : obbs) {
				double topY = obb.topSurfaceYAt(targetX, targetZ);
				double stepDelta = topY - newMinY;
				if (stepDelta <= 0.001 || stepDelta > (double) maxUpStep + 0.02) {
					continue;
				}
				if (!overlapsHorizontal(obb, targetX, topY, targetZ, pxHalf, pzHalf, 0.0)) {
					continue;
				}
				double[] stepPos = resolveHorizontal(
					curCx, curCz, targetX, targetZ, topY, topY + pyHeight, pxHalf, pzHalf, obbs
				);
				if (!isHorizontallyClear(stepPos[0], stepPos[1], topY, topY + pyHeight, pxHalf, pzHalf, obbs)) {
					continue;
				}
				if (!overlapsHorizontal(obb, stepPos[0], topY, stepPos[1], pxHalf, pzHalf, 1e-4)) {
					continue;
				}
				double stepDx = stepPos[0] - curCx;
				double stepDz = stepPos[1] - curCz;
				double stepProgress = stepDx * mx + stepDz * mz;
				if (stepProgress > flatProgress + minGain && (Double.isNaN(bestStepTop) || topY > bestStepTop)) {
					bestStepTop = topY;
					bestStepDx = stepDx;
					bestStepDz = stepDz;
				}
			}
			if (!Double.isNaN(bestStepTop)) {
				dx = bestStepDx;
				dy = bestStepTop - minY;
				dz = bestStepDz;
				steppedUp = true;
			}
		}

		// 4) Track gentle hull slope after horizontal motion without snapping across step seams.
		if (!steppedUp && supportedOnDeck && my <= 0.0 && (Math.abs(dx) > 1e-5 || Math.abs(dz) > 1e-5)) {
			double finalX = curCx + dx;
			double finalZ = curCz + dz;
			double slopeFloorY = Double.NaN;
			for (WorldObb obb : obbs) {
				if (!overlapsHorizontal(obb, finalX, newMinY, finalZ, pxHalf, pzHalf, 1e-4)) {
					continue;
				}
				double topY = obb.topSurfaceYAt(finalX, finalZ);
				if (Math.abs(topY - newMinY) <= 0.06) {
					if (Double.isNaN(slopeFloorY) || topY > slopeFloorY) {
						slopeFloorY = topY;
					}
				}
			}
			if (!Double.isNaN(slopeFloorY)) {
				double slopeDy = slopeFloorY - minY;
				dy = Math.abs(slopeDy) < 1e-5 ? 0.0 : slopeDy;
			}
		}

		return new double[] {dx, dy, dz};
	}

	private static boolean overlapsHorizontal(
		WorldObb obb,
		double px, double py, double pz,
		double pxHalf, double pzHalf,
		double shrink
	) {
		double rx = px - obb.cx();
		double ry = py - obb.cy();
		double rz = pz - obb.cz();
		double lx = rx * obb.axisX().x + ry * obb.axisX().y + rz * obb.axisX().z;
		double lz = rx * obb.axisZ().x + ry * obb.axisZ().y + rz * obb.axisZ().z;
		double ex = (double) obb.hx() + Math.abs(obb.axisX().x) * pxHalf + Math.abs(obb.axisX().z) * pzHalf - shrink;
		double ez = (double) obb.hz() + Math.abs(obb.axisZ().x) * pxHalf + Math.abs(obb.axisZ().z) * pzHalf - shrink;
		return Math.abs(lx) < ex && Math.abs(lz) < ez;
	}

	private static boolean isHorizontallyClear(
		double x, double z,
		double footY, double headY,
		double pxHalf, double pzHalf,
		List<WorldObb> obbs
	) {
		double midY = 0.5 * (footY + headY);
		for (WorldObb obb : obbs) {
			double topY = obb.topSurfaceYAt(x, z);
			double botY = obb.botSurfaceYAt(x, z);
			if (footY >= topY - 0.04 || headY <= botY + 0.03) {
				continue;
			}
			double rx = x - obb.cx();
			double ry = midY - obb.cy();
			double rz = z - obb.cz();
			double lx = rx * obb.axisX().x + ry * obb.axisX().y + rz * obb.axisX().z;
			double lz = rx * obb.axisZ().x + ry * obb.axisZ().y + rz * obb.axisZ().z;
			double ex = (double) obb.hx() + Math.abs(obb.axisX().x) * pxHalf + Math.abs(obb.axisX().z) * pzHalf;
			double ez = (double) obb.hz() + Math.abs(obb.axisZ().x) * pxHalf + Math.abs(obb.axisZ().z) * pzHalf;
			if (ex - Math.abs(lx) > 2e-4 && ez - Math.abs(lz) > 2e-4) {
				return false;
			}
		}
		return true;
	}

	private static double[] resolveHorizontal(
		double startX, double startZ,
		double targetX, double targetZ,
		double footY, double headY,
		double pxHalf, double pzHalf,
		List<WorldObb> obbs
	) {
		double tx = targetX;
		double tz = targetZ;
		double midY = 0.5 * (footY + headY);

		for (int pass = 0; pass < 3; pass++) {
			boolean adjusted = false;
			for (WorldObb obb : obbs) {
				double topY = obb.topSurfaceYAt(tx, tz);
				double botY = obb.botSurfaceYAt(tx, tz);
				if (footY >= topY - 0.04 || headY <= botY + 0.03) {
					continue;
				}
				double rx = tx - obb.cx();
				double ry = midY - obb.cy();
				double rz = tz - obb.cz();
				double lx = rx * obb.axisX().x + ry * obb.axisX().y + rz * obb.axisX().z;
				double lz = rx * obb.axisZ().x + ry * obb.axisZ().y + rz * obb.axisZ().z;

				double ex = (double) obb.hx() + Math.abs(obb.axisX().x) * pxHalf + Math.abs(obb.axisX().z) * pzHalf;
				double ez = (double) obb.hz() + Math.abs(obb.axisZ().x) * pxHalf + Math.abs(obb.axisZ().z) * pzHalf;

				double ox = ex - Math.abs(lx);
				double oz = ez - Math.abs(lz);
				if (ox <= 1e-5 || oz <= 1e-5) {
					continue;
				}

				if (ox <= oz) {
					double refL = lx;
					if (Math.abs(refL) < 1e-6) {
						double srx = startX - obb.cx();
						double srz = startZ - obb.cz();
						refL = srx * obb.axisX().x + ry * obb.axisX().y + srz * obb.axisX().z;
					}
					double sign = refL >= 0.0 ? 1.0 : -1.0;
					double hLen = Math.hypot(obb.axisX().x, obb.axisX().z);
					if (hLen > 1e-5) {
						double push = ox + 1e-4;
						tx += (obb.axisX().x / hLen) * sign * push;
						tz += (obb.axisX().z / hLen) * sign * push;
						adjusted = true;
					}
				} else {
					double refL = lz;
					if (Math.abs(refL) < 1e-6) {
						double srx = startX - obb.cx();
						double srz = startZ - obb.cz();
						refL = srx * obb.axisZ().x + ry * obb.axisZ().y + srz * obb.axisZ().z;
					}
					double sign = refL >= 0.0 ? 1.0 : -1.0;
					double hLen = Math.hypot(obb.axisZ().x, obb.axisZ().z);
					if (hLen > 1e-5) {
						double push = oz + 1e-4;
						tx += (obb.axisZ().x / hLen) * sign * push;
						tz += (obb.axisZ().z / hLen) * sign * push;
						adjusted = true;
					}
				}
			}
			if (!adjusted) {
				break;
			}
		}
		return new double[] {tx, tz};
	}

	private static Optional<WorldObb> buildMainBarrelObb(
		InterpolatedVehiclePose pose,
		VehicleSpec spec,
		GeoModel geo
	) {
		WeaponDef cannon = null;
		for (WeaponDef w : spec.weapons()) {
			if (w.role().hasBarrelRecoil()) {
				cannon = w;
				break;
			}
		}
		if (cannon == null) {
			return Optional.empty();
		}
		Matrix4f barrelMat = pose.hullBones().get(cannon.parentBone());
		if (barrelMat == null) {
			return Optional.empty();
		}
		float[] muzzle = cannon.muzzlePos();
		float startZ = -28.0f;
		if (geo != null) {
			var bone = geo.findBone(cannon.parentBone());
			if (bone.isPresent()) {
				startZ = bone.get().pivot()[2];
			}
		}
		float cz = 0.5f * (startZ + muzzle[2]);
		float hz = Math.max(4.0f, 0.5f * Math.abs(muzzle[2] - startZ));
		float radiusU = 0.16f * Math.max(spec.unitsPerMeter(), 1.0f);
		return Optional.of(boneGeoBoxToWorld(
			pose,
			barrelMat,
			new float[] {muzzle[0], muzzle[1], cz},
			new float[] {radiusU, radiusU, hz},
			null
		));
	}

	private static WorldObb hullBoxZRange(
		InterpolatedVehiclePose pose,
		float hx,
		float minY, float maxY,
		float minZ, float maxZ
	) {
		float cy = 0.5f * (minY + maxY);
		float hy = 0.5f * Math.max(0.05f, maxY - minY);
		float cz = 0.5f * (minZ + maxZ);
		float hz = 0.5f * Math.max(0.05f, maxZ - minZ);
		return hullLocalBoxToWorld(pose, 0.0f, cy, cz, hx, hy, hz);
	}

	private static WorldObb hullLocalBoxToWorld(
		InterpolatedVehiclePose pose,
		float cx, float cy, float cz,
		float hx, float hy, float hz
	) {
		Quaternionf rot = pose.chassisRot();
		Vector3f centerOff = rot.transform(new Vector3f(cx, cy, cz));
		Vector3f ax = rot.transform(new Vector3f(1.0f, 0.0f, 0.0f)).normalize();
		Vector3f ay = rot.transform(new Vector3f(0.0f, 1.0f, 0.0f)).normalize();
		Vector3f az = rot.transform(new Vector3f(0.0f, 0.0f, 1.0f)).normalize();
		return new WorldObb(
			pose.x() + centerOff.x,
			pose.y() + centerOff.y,
			pose.z() + centerOff.z,
			ax, ay, az,
			hx, hy, hz
		);
	}

	public static WorldObb boneGeoBoxToWorld(
		InterpolatedVehiclePose pose,
		Matrix4f boneHullMat,
		float[] centerGeo,
		float[] halfGeo,
		float[] rotDeg
	) {
		Quaternionf chassisRot = pose.chassisRot();
		Vector3f localCenter = boneHullMat.transformPosition(new Vector3f(centerGeo[0], centerGeo[1], centerGeo[2]));
		Vector3f worldOff = chassisRot.transform(localCenter, new Vector3f());

		Vector3f gx = new Vector3f(1.0f, 0.0f, 0.0f);
		Vector3f gy = new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f gz = new Vector3f(0.0f, 0.0f, 1.0f);
		if (rotDeg != null && (rotDeg[0] != 0.0f || rotDeg[1] != 0.0f || rotDeg[2] != 0.0f)) {
			Quaternionf plateRot = new Quaternionf().rotationZYX(
				(float) Math.toRadians(rotDeg[2]),
				(float) Math.toRadians(rotDeg[1]),
				(float) Math.toRadians(rotDeg[0])
			);
			plateRot.transform(gx);
			plateRot.transform(gy);
			plateRot.transform(gz);
		}

		boneHullMat.transformDirection(gx);
		boneHullMat.transformDirection(gy);
		boneHullMat.transformDirection(gz);

		float scaleX = gx.length();
		float scaleY = gy.length();
		float scaleZ = gz.length();
		if (scaleX > 1e-8f) gx.div(scaleX); else gx.set(1.0f, 0.0f, 0.0f);
		if (scaleY > 1e-8f) gy.div(scaleY); else gy.set(0.0f, 1.0f, 0.0f);
		if (scaleZ > 1e-8f) gz.div(scaleZ); else gz.set(0.0f, 0.0f, 1.0f);

		chassisRot.transform(gx).normalize();
		chassisRot.transform(gy).normalize();
		chassisRot.transform(gz).normalize();

		return new WorldObb(
			pose.x() + worldOff.x,
			pose.y() + worldOff.y,
			pose.z() + worldOff.z,
			gx, gy, gz,
			halfGeo[0] * scaleX,
			halfGeo[1] * scaleY,
			halfGeo[2] * scaleZ
		);
	}

	private static float[] effectiveHullHalfExtentsM(VehicleSpec spec) {
		float invU = 1.0f / Math.max(spec.unitsPerMeter(), 1.0f);
		float[] he = spec.mobility().hullHalfExtentsU();
		float hx = he[0] * invU;
		float hy = he[1] * invU;
		float hz = he[2] * invU;
		if (spec.tracksLeft() == null && spec.wheeled() != null) {
			for (WheelDef w : spec.wheeled().wheels()) {
				float[] c = w.center();
				float wheelMaxX = (Math.abs(c[0]) + Math.abs(w.widthU()) * 0.5f) * invU;
				float wheelHalfY = (c[1] + Math.abs(w.radiusU())) * 0.5f * invU;
				float wheelMaxZ = (Math.abs(c[2]) + Math.abs(w.radiusU())) * invU;
				if (Float.isFinite(wheelMaxX)) {
					hx = Math.max(hx, wheelMaxX);
				}
				if (Float.isFinite(wheelHalfY)) {
					hy = Math.max(hy, wheelHalfY);
				}
				if (Float.isFinite(wheelMaxZ)) {
					hz = Math.max(hz, wheelMaxZ);
				}
			}
		}
		return new float[] {hx, hy, hz};
	}

	private static boolean isHullBone(String bone, VehicleSpec spec) {
		if (bone == null) {
			return true;
		}
		if ("hull_body".equals(bone)
			|| "glacis_upper".equals(bone)
			|| "glacis_lower".equals(bone)
			|| "skirt_left".equals(bone)
			|| "skirt_right".equals(bone)
			|| "engine_deck".equals(bone)
			|| "hull_rear".equals(bone)
			|| "hull".equals(bone)
			|| "tracks_left".equals(bone)
			|| "tracks_right".equals(bone)
			|| "spade_rear".equals(bone)
			|| "chassis_frame".equals(bone)
			|| "cab".equals(bone)
			|| "hood".equals(bone)
			|| "equipment_deck".equals(bone)
			|| "cab_shield_left".equals(bone)
			|| "cab_shield_right".equals(bone)
			|| "outrigger_left".equals(bone)
			|| "outrigger_right".equals(bone)
			|| "fuel_tanks".equals(bone)
			|| "wheels".equals(bone)) {
			return true;
		}
		if (spec.wheeled() != null) {
			if (bone.equals(spec.wheeled().rootBone())) {
				return true;
			}
			for (WheelDef w : spec.wheeled().wheels()) {
				if (bone.equals(w.bone())) {
					return true;
				}
			}
		}
		return false;
	}
}
