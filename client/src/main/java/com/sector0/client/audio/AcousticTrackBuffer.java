package com.sector0.client.audio;

/**
 * Fixed-capacity (128 slots = 6.4 s at 20 Hz) zero-allocation trajectory ring buffer
 * solving wave-retarded emission time ({@code c = 343.0 m/s}) and exact subsonic Doppler shift.
 */
public final class AcousticTrackBuffer {
	public static final int CAPACITY = 128;
	public static final float SPEED_OF_SOUND_MPS = 343.0f;
	public static final float MIN_DOPPLER = 0.55f;
	public static final float MAX_DOPPLER = 1.85f;
	public static final float MIN_SOURCE_DENOM_RATIO = 0.15f;

	private static final int MAX_FIXED_POINT_ITERS = 3;
	private static final double CONVERGENCE_EPS_S = 1.0e-4;

	public record EmissionSolution(
		double emissionTimeSec,
		double x,
		double y,
		double z,
		float vx,
		float vy,
		float vz,
		float dopplerRatio,
		double distanceM,
		boolean valid
	) {
		public static final EmissionSolution INVALID = new EmissionSolution(
			0.0, 0.0, 0.0, 0.0, 0.0f, 0.0f, 0.0f, 1.0f, 0.0, false
		);
	}

	private final double[] timeS = new double[CAPACITY];
	private final double[] posX = new double[CAPACITY];
	private final double[] posY = new double[CAPACITY];
	private final double[] posZ = new double[CAPACITY];
	private final double[] velX = new double[CAPACITY];
	private final double[] velY = new double[CAPACITY];
	private final double[] velZ = new double[CAPACITY];
	private final double[] scratch = new double[6];

	private int head;
	private int size;

	public AcousticTrackBuffer() {
	}

	public void recordSample(double tSec, double x, double y, double z, double vx, double vy, double vz) {
		if (!Double.isFinite(tSec)
			|| !Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)
			|| !Double.isFinite(vx) || !Double.isFinite(vy) || !Double.isFinite(vz)) {
			return;
		}
		if (size > 0) {
			int lastIdx = physicalIndex(size - 1);
			double lastT = timeS[lastIdx];
			if (tSec < lastT - 1.0e-6) {
				clear();
			} else if (tSec <= lastT + 1.0e-6) {
				timeS[lastIdx] = tSec;
				posX[lastIdx] = x;
				posY[lastIdx] = y;
				posZ[lastIdx] = z;
				velX[lastIdx] = vx;
				velY[lastIdx] = vy;
				velZ[lastIdx] = vz;
				return;
			}
		}
		int writeIdx;
		if (size < CAPACITY) {
			writeIdx = physicalIndex(size);
			size++;
		} else {
			writeIdx = head;
			head = (head + 1) % CAPACITY;
		}
		timeS[writeIdx] = tSec;
		posX[writeIdx] = x;
		posY[writeIdx] = y;
		posZ[writeIdx] = z;
		velX[writeIdx] = vx;
		velY[writeIdx] = vy;
		velZ[writeIdx] = vz;
	}

	public int size() {
		return size;
	}

	public void clear() {
		head = 0;
		size = 0;
	}

	public boolean sampleAt(double tQuery, double[] outPosVel6) {
		if (size == 0 || !Double.isFinite(tQuery) || outPosVel6 == null || outPosVel6.length < 6) {
			return false;
		}
		int firstIdx = head;
		if (size == 1 || tQuery <= timeS[firstIdx]) {
			copySlot(firstIdx, outPosVel6);
			return true;
		}
		int lastIdx = physicalIndex(size - 1);
		if (tQuery >= timeS[lastIdx]) {
			copySlot(lastIdx, outPosVel6);
			return true;
		}
		int lo = 0;
		int hi = size - 1;
		while (hi - lo > 1) {
			int mid = (lo + hi) >>> 1;
			double tm = timeS[physicalIndex(mid)];
			if (tm <= tQuery) {
				lo = mid;
			} else {
				hi = mid;
			}
		}
		int idxA = physicalIndex(lo);
		int idxB = physicalIndex(hi);
		double ta = timeS[idxA];
		double tb = timeS[idxB];
		double span = tb - ta;
		double u = span > 1.0e-9 ? Math.clamp((tQuery - ta) / span, 0.0, 1.0) : 0.0;
		outPosVel6[0] = posX[idxA] + (posX[idxB] - posX[idxA]) * u;
		outPosVel6[1] = posY[idxA] + (posY[idxB] - posY[idxA]) * u;
		outPosVel6[2] = posZ[idxA] + (posZ[idxB] - posZ[idxA]) * u;
		outPosVel6[3] = velX[idxA] + (velX[idxB] - velX[idxA]) * u;
		outPosVel6[4] = velY[idxA] + (velY[idxB] - velY[idxA]) * u;
		outPosVel6[5] = velZ[idxA] + (velZ[idxB] - velZ[idxA]) * u;
		return true;
	}

	public EmissionSolution solveRetardedEmission(double nowSec, double lx, double ly, double lz) {
		return solveRetardedEmission(nowSec, lx, ly, lz, 0.0, 0.0, 0.0);
	}

	public EmissionSolution solveRetardedEmission(
		double nowSec,
		double lx, double ly, double lz,
		double lvx, double lvy, double lvz
	) {
		if (size == 0
			|| !Double.isFinite(nowSec)
			|| !Double.isFinite(lx) || !Double.isFinite(ly) || !Double.isFinite(lz)
			|| !Double.isFinite(lvx) || !Double.isFinite(lvy) || !Double.isFinite(lvz)) {
			return EmissionSolution.INVALID;
		}

		if (!sampleAt(nowSec, scratch)) {
			return EmissionSolution.INVALID;
		}
		double d = dist3(lx - scratch[0], ly - scratch[1], lz - scratch[2]);
		double tEmit = nowSec - d / SPEED_OF_SOUND_MPS;

		for (int iter = 0; iter < MAX_FIXED_POINT_ITERS; iter++) {
			if (!sampleAt(tEmit, scratch)) {
				return EmissionSolution.INVALID;
			}
			d = dist3(lx - scratch[0], ly - scratch[1], lz - scratch[2]);
			double nextT = nowSec - d / SPEED_OF_SOUND_MPS;
			double delta = Math.abs(nextT - tEmit);
			tEmit = nextT;
			if (delta < CONVERGENCE_EPS_S) {
				break;
			}
		}

		if (!sampleAt(tEmit, scratch)) {
			return EmissionSolution.INVALID;
		}
		double rx = lx - scratch[0];
		double ry = ly - scratch[1];
		double rz = lz - scratch[2];
		double finalDist = dist3(rx, ry, rz);
		float doppler = 1.0f;
		if (finalDist > 1.0e-5) {
			double invD = 1.0 / finalDist;
			double ux = rx * invD;
			double uy = ry * invD;
			double uz = rz * invD;
			double vrs = scratch[3] * ux + scratch[4] * uy + scratch[5] * uz;
			double vro = lvx * ux + lvy * uy + lvz * uz;
			double denom = Math.max(SPEED_OF_SOUND_MPS - vrs, MIN_SOURCE_DENOM_RATIO * SPEED_OF_SOUND_MPS);
			double raw = (SPEED_OF_SOUND_MPS - vro) / denom;
			if (Double.isFinite(raw)) {
				doppler = (float) Math.clamp(raw, MIN_DOPPLER, MAX_DOPPLER);
			}
		}

		return new EmissionSolution(
			tEmit,
			scratch[0], scratch[1], scratch[2],
			(float) scratch[3], (float) scratch[4], (float) scratch[5],
			doppler,
			finalDist,
			true
		);
	}

	private int physicalIndex(int logicalIndex) {
		return (head + logicalIndex) % CAPACITY;
	}

	private void copySlot(int physIdx, double[] out) {
		out[0] = posX[physIdx];
		out[1] = posY[physIdx];
		out[2] = posZ[physIdx];
		out[3] = velX[physIdx];
		out[4] = velY[physIdx];
		out[5] = velZ[physIdx];
	}

	private static double dist3(double dx, double dy, double dz) {
		return Math.sqrt(dx * dx + dy * dy + dz * dz);
	}
}
