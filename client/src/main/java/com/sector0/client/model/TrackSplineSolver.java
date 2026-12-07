package com.sector0.client.model;

import com.sector0.client.model.VehicleSpec.TrackSideDef;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import java.util.Objects;

/**
 * Closed-loop conforming track polyline solver.
 * Exact port of {@code crates/sector0_vehicle_physics/src/tracks.rs}.
 */
public final class TrackSplineSolver {
	private static final int SPROCKET_STEPS = 6;
	private static final int UPPER_STEPS = 8;
	private static final int IDLER_STEPS = 7;
	private static final int MAX_TRACK_LINKS = 4096;

	public record TrackLinkPose(float x, float y, float z, float pitchRad) {
	}

	private record ZyPoint(float z, float y) {
	}

	private TrackSplineSolver() {
	}

	public static List<TrackLinkPose> solve(TrackSideDef side, float[] wheelOffsets, float travelDistance) {
		Objects.requireNonNull(side, "side");
		float spacing = side.link().linkSpacing();
		if (!Float.isFinite(spacing) || spacing <= 1e-4f) {
			return List.of();
		}

		float[] idlerCenter = side.idlerCenter();
		float[] sprocketCenter = side.sprocketCenter();
		float trackX = Float.isFinite(idlerCenter[0]) ? idlerCenter[0] : 0.0f;
		float linkThick = side.link().size()[1];
		float halfT = Float.isFinite(linkThick) ? Math.max(linkThick, 0.0f) * 0.5f : 0.0f;

		float rIdler = sanitizeRadius(side.idlerRadius()) + halfT;
		float rSprocket = sanitizeRadius(side.sprocketRadius()) + halfT;
		float rWheel = sanitizeRadius(side.roadwheelRadius()) + halfT;

		float iz = sanitizeCoord(idlerCenter[2], -50.0f);
		float iy = sanitizeCoord(idlerCenter[1], 14.0f);
		float sz = sanitizeCoord(sprocketCenter[2], 50.0f);
		float sy = sanitizeCoord(sprocketCenter[1], 14.0f);

		// Order end drums by Z (-Z front, +Z rear) so front-sprocket hulls (e.g. PzH 2000) never X-cross.
		float frontZ;
		float frontY;
		float rFront;
		float rearZ;
		float rearY;
		float rRear;
		if (iz <= sz) {
			frontZ = iz;
			frontY = iy;
			rFront = rIdler;
			rearZ = sz;
			rearY = sy;
			rRear = rSprocket;
		} else {
			frontZ = sz;
			frontY = sy;
			rFront = rSprocket;
			rearZ = iz;
			rearY = iy;
			rRear = rIdler;
		}

		float travelUp = Float.isFinite(side.suspensionTravelUp()) ? Math.max(side.suspensionTravelUp(), 0.0f) : 0.0f;
		float travelDown = Float.isFinite(side.suspensionTravelDown()) ? Math.max(side.suspensionTravelDown(), 0.0f) : 0.0f;
		float upperSag = Float.isFinite(side.upperSag()) ? Math.max(side.upperSag(), 0.0f) : 0.0f;

		List<float[]> centers = side.roadwheelCenters();
		List<ZyPoint> wheelPts = new ArrayList<>(centers.size());
		float[] wheelOffs = new float[centers.size()];
		for (int i = 0; i < centers.size(); i++) {
			float rawOff = (wheelOffsets != null && i < wheelOffsets.length) ? wheelOffsets[i] : 0.0f;
			float off = Float.isFinite(rawOff) ? Math.clamp(rawOff, -travelDown, travelUp) : 0.0f;
			float[] c = centers.get(i);
			float wz = sanitizeCoord(c[2], 0.0f);
			float wy = sanitizeCoord(c[1], 6.0f) + off;
			wheelPts.add(new ZyPoint(wz, wy - rWheel));
			wheelOffs[i] = off;
		}
		Integer[] order = new Integer[wheelPts.size()];
		for (int i = 0; i < order.length; i++) {
			order[i] = i;
		}
		java.util.Arrays.sort(order, Comparator.comparingDouble(i -> wheelPts.get(i).z()));

		List<ZyPoint> loopPts = new ArrayList<>(centers.size() * 2 + 24);
		if (wheelPts.isEmpty()) {
			loopPts.add(new ZyPoint(frontZ, frontY - rFront));
			loopPts.add(new ZyPoint(rearZ, rearY - rRear));
		} else {
			// Insert subtle catenary sag between unsupported/drooped roadwheels (gaps, pits, airborne drops)
			// and a convex rim-wrap point across steep wheel height deltas so the belt hugs the lower wheel rim.
			float droopNormDenom = Math.max(travelDown, 1.0f);
			for (int k = 0; k < order.length; k++) {
				int idxA = order[k];
				ZyPoint ptA = wheelPts.get(idxA);
				loopPts.add(ptA);
				if (k + 1 < order.length) {
					int idxB = order[k + 1];
					ZyPoint ptB = wheelPts.get(idxB);
					float dz = ptB.z() - ptA.z();
					float dy = ptB.y() - ptA.y();
					float absDy = Math.abs(dy);
					float droopA = Math.max(-wheelOffs[idxA], 0.0f) / droopNormDenom;
					float droopB = Math.max(-wheelOffs[idxB], 0.0f) / droopNormDenom;
					float spanSag = Math.max(Math.min(droopA, droopB), 0.35f * Math.max(droopA, droopB)) * 1.35f;

					if (dz > 1e-3f && absDy > 1.0f) {
						float spanLen = (float) Math.hypot(dz, dy);
						float wrapOffsetZ = Math.min(rWheel * absDy / spanLen, dz * 0.35f);
						float sinAlpha = Math.clamp(wrapOffsetZ / rWheel, 0.0f, 0.92f);
						float wrapLiftY = Math.min(rWheel * (1.0f - (float) Math.sqrt(1.0f - sinAlpha * sinAlpha)), absDy * 0.45f);
						float effectiveSag = absDy > 2.5f
							? 0.0f
							: spanSag * Math.clamp(1.0f - absDy / Math.max(dz, 1.0f), 0.0f, 1.0f);
						if (dy < 0.0f) {
							ZyPoint wrapB = new ZyPoint(ptB.z() - wrapOffsetZ, ptB.y() + wrapLiftY);
							if (effectiveSag > 0.08f) {
								loopPts.add(new ZyPoint(
									0.5f * (ptA.z() + wrapB.z()),
									0.5f * (ptA.y() + wrapB.y()) - effectiveSag
								));
							}
							loopPts.add(wrapB);
						} else {
							ZyPoint wrapA = new ZyPoint(ptA.z() + wrapOffsetZ, ptA.y() + wrapLiftY);
							loopPts.add(wrapA);
							if (effectiveSag > 0.08f) {
								loopPts.add(new ZyPoint(
									0.5f * (wrapA.z() + ptB.z()),
									0.5f * (wrapA.y() + ptB.y()) - effectiveSag
								));
							}
						}
					} else if (spanSag > 0.08f) {
						loopPts.add(new ZyPoint(
							0.5f * (ptA.z() + ptB.z()),
							0.5f * (ptA.y() + ptB.y()) - spanSag
						));
					}
				}
			}
		}

		// Rear (+Z) drum arc: angle 0 = +Z rear, +PI/2 = +Y top, -PI/2 = -Y bottom.
		for (int step = 0; step <= SPROCKET_STEPS; step++) {
			float t = (float) step / SPROCKET_STEPS;
			double angle = -0.35 * Math.PI + t * (0.85 * Math.PI);
			loopPts.add(new ZyPoint(
				rearZ + rRear * (float) Math.cos(angle),
				rearY + rRear * (float) Math.sin(angle)
			));
		}

		// Upper return run from rear drum top to front drum top with catenary-like sag.
		float startY = rearY + rRear;
		float endY = frontY + rFront;
		for (int step = 1; step < UPPER_STEPS; step++) {
			float t = (float) step / UPPER_STEPS;
			float z = rearZ + (frontZ - rearZ) * t;
			float sag = 4.0f * t * (1.0f - t) * upperSag;
			float y = startY + (endY - startY) * t - sag;
			loopPts.add(new ZyPoint(z, y));
		}

		// Front (-Z) drum arc: +PI/2 (top) -> PI (-Z front) -> +1.35*PI (lower-front tangent).
		for (int step = 0; step <= IDLER_STEPS; step++) {
			float t = (float) step / IDLER_STEPS;
			double angle = 0.5 * Math.PI + t * (0.85 * Math.PI);
			loopPts.add(new ZyPoint(
				frontZ + rFront * (float) Math.cos(angle),
				frontY + rFront * (float) Math.sin(angle)
			));
		}

		int segCount = loopPts.size();
		if (segCount == 0) {
			return List.of();
		}

		float[] cumLen = new float[segCount + 1];
		float totalLen = 0.0f;
		for (int i = 0; i < segCount; i++) {
			ZyPoint a = loopPts.get(i);
			ZyPoint b = loopPts.get((i + 1) % segCount);
			float dz = b.z - a.z;
			float dy = b.y - a.y;
			totalLen += (float) Math.sqrt(dz * dz + dy * dy);
			cumLen[i + 1] = totalLen;
		}

		if (!Float.isFinite(totalLen) || totalLen <= 1e-4f) {
			return List.of();
		}

		int count = Math.clamp(Math.round(totalLen / spacing), 1, MAX_TRACK_LINKS);
		float actualStep = totalLen / count;
		float phase = Float.isFinite(travelDistance) ? remEuclid(travelDistance, totalLen) : 0.0f;

		List<TrackLinkPose> poses = new ArrayList<>(count);
		for (int k = 0; k < count; k++) {
			float s = remEuclid(k * actualStep + phase, totalLen);
			int idx = partitionPoint(cumLen, s, segCount);
			ZyPoint a = loopPts.get(idx);
			ZyPoint b = loopPts.get((idx + 1) % segCount);
			float s0 = cumLen[idx];
			float s1 = cumLen[idx + 1];
			float segLen = Math.max(s1 - s0, 1e-6f);
			float u = Math.clamp((s - s0) / segLen, 0.0f, 1.0f);

			float z = a.z + (b.z - a.z) * u;
			float y = a.y + (b.y - a.y) * u;
			float dz = (b.z - a.z) / segLen;
			float dy = (b.y - a.y) / segLen;
			float pitchRad = (float) Math.atan2(dy, -dz);

			poses.add(new TrackLinkPose(trackX, y, z, pitchRad));
		}
		return poses;
	}

	/**
	 * War Thunder-style severed track solver: removes the upper return run and idler/sprocket wraps
	 * to expose bare roadwheels, laying the snapped track belt flat and crumpled on the ground beneath
	 * the wheels with loose spilled front/rear ends.
	 */
	public static List<TrackLinkPose> solveBroken(TrackSideDef side, float[] wheelOffsets) {
		Objects.requireNonNull(side, "side");
		float spacing = side.link().linkSpacing();
		if (!Float.isFinite(spacing) || spacing <= 1e-4f) {
			return List.of();
		}

		float[] idlerCenter = side.idlerCenter();
		float[] sprocketCenter = side.sprocketCenter();
		float trackX = Float.isFinite(idlerCenter[0]) ? idlerCenter[0] : 0.0f;
		float linkThick = side.link().size()[1];
		float halfT = Float.isFinite(linkThick) ? Math.max(linkThick, 0.0f) * 0.5f : 0.0f;
		float rWheel = sanitizeRadius(side.roadwheelRadius()) + halfT;
		float travelUp = Float.isFinite(side.suspensionTravelUp()) ? Math.max(side.suspensionTravelUp(), 0.0f) : 0.0f;
		float travelDown = Float.isFinite(side.suspensionTravelDown()) ? Math.max(side.suspensionTravelDown(), 0.0f) : 0.0f;

		List<float[]> centers = side.roadwheelCenters();
		List<ZyPoint> wheelPts = new ArrayList<>(centers.size());
		for (int i = 0; i < centers.size(); i++) {
			float rawOff = (wheelOffsets != null && i < wheelOffsets.length) ? wheelOffsets[i] : 0.0f;
			float off = Float.isFinite(rawOff) ? Math.clamp(rawOff, -travelDown, travelUp) : 0.0f;
			float[] c = centers.get(i);
			float wz = sanitizeCoord(c[2], 0.0f);
			float wy = sanitizeCoord(c[1], 6.0f) + off;
			wheelPts.add(new ZyPoint(wz, wy - rWheel));
		}
		if (wheelPts.isEmpty()) {
			float iz = sanitizeCoord(idlerCenter[2], -50.0f);
			float sz = sanitizeCoord(sprocketCenter[2], 50.0f);
			wheelPts.add(new ZyPoint(Math.min(iz, sz), halfT));
			wheelPts.add(new ZyPoint(Math.max(iz, sz), halfT));
		} else {
			wheelPts.sort(Comparator.comparingDouble(ZyPoint::z));
		}

		ZyPoint front = wheelPts.getFirst();
		ZyPoint rear = wheelPts.getLast();
		List<ZyPoint> strip = new ArrayList<>(wheelPts.size() + 6);
		// Spilled severed front end lying ahead of the front roadwheel on the ground with slight curl.
		strip.add(new ZyPoint(front.z() - 12.0f, front.y() + 1.1f));
		strip.add(new ZyPoint(front.z() - 7.5f, front.y() + 0.15f));
		strip.addAll(wheelPts);
		// Severed rear tail unspooled & crinkled behind the rear roadwheel on the ground.
		strip.add(new ZyPoint(rear.z() + 7.5f, rear.y() + 0.2f));
		strip.add(new ZyPoint(rear.z() + 13.0f, rear.y() + 1.4f));
		strip.add(new ZyPoint(rear.z() + 17.5f, rear.y() + 0.35f));

		int segCount = strip.size() - 1;
		float[] cumLen = new float[segCount + 1];
		float totalLen = 0.0f;
		for (int i = 0; i < segCount; i++) {
			ZyPoint a = strip.get(i);
			ZyPoint b = strip.get(i + 1);
			totalLen += (float) Math.hypot(b.z - a.z, b.y - a.y);
			cumLen[i + 1] = totalLen;
		}
		if (!Float.isFinite(totalLen) || totalLen <= 1e-4f) {
			return List.of();
		}

		int count = Math.clamp(Math.round(totalLen / spacing), 1, MAX_TRACK_LINKS);
		float actualStep = count > 1 ? totalLen / (count - 1) : 0.0f;
		List<TrackLinkPose> poses = new ArrayList<>(count);
		for (int k = 0; k < count; k++) {
			float s = Math.min(k * actualStep, totalLen);
			int idx = partitionPoint(cumLen, s, segCount);
			ZyPoint a = strip.get(idx);
			ZyPoint b = strip.get(idx + 1);
			float s0 = cumLen[idx];
			float s1 = cumLen[idx + 1];
			float segLen = Math.max(s1 - s0, 1e-6f);
			float u = Math.clamp((s - s0) / segLen, 0.0f, 1.0f);

			float z = a.z + (b.z - a.z) * u;
			float y = a.y + (b.y - a.y) * u;
			float dz = (b.z - a.z) / segLen;
			float dy = (b.y - a.y) / segLen;
			float pitchRad = (float) Math.atan2(dy, -dz);
			poses.add(new TrackLinkPose(trackX, y, z, pitchRad));
		}
		return poses;
	}

	private static int partitionPoint(float[] cumLen, float s, int segCount) {
		int lo = 0;
		int hi = cumLen.length;
		while (lo < hi) {
			int mid = (lo + hi) >>> 1;
			if (cumLen[mid] <= s) {
				lo = mid + 1;
			} else {
				hi = mid;
			}
		}
		return Math.min(Math.max(lo - 1, 0), segCount - 1);
	}

	private static float remEuclid(float value, float modulus) {
		float r = value % modulus;
		if (r < 0.0f) {
			r += modulus;
		}
		return r >= modulus ? 0.0f : r;
	}

	private static float sanitizeRadius(float r) {
		return Float.isFinite(r) ? Math.max(r, 0.1f) : 0.1f;
	}

	private static float sanitizeCoord(float v, float fallback) {
		return Float.isFinite(v) ? v : fallback;
	}
}
