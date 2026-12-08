package com.sector0.client.vfx;

import com.sector0.client.input.CameraShakeController;
import com.sector0.client.protocol.Sector0Messages.BlastWaveEvent;
import java.util.ArrayDeque;
import java.util.Iterator;

/**
 * Schedules incoming {@link BlastWaveEvent} shockwaves with physical speed-of-sound propagation
 * ({@code c = 343 m/s}) and evaluates Hopkinson-Cranz / Sadovsky overpressure on arrival for
 * both on-foot and seated listeners.
 */
public final class BlastWaveScheduler {
	public static final float SPEED_OF_SOUND_MPS = 343.0f;
	public static final float SEISMIC_SPEED_MPS = 1600.0f;
	public static final float SEISMIC_MAX_RANGE_M = 75.0f;
	public static final float SEISMIC_MIN_TNT_KG = 1.5f;
	public static final float MAX_DELAY_S = 8.0f;
	public static final int MAX_QUEUED_WAVES = 64;

	private static final double MIN_BLAST_DIST_M = 0.5;
	private static final double SMALL_CHARGE_REF_KG = 0.85;
	private static final double SMALL_CHARGE_GURNEY_EXP = 0.15;

	private static final BlastWaveScheduler SHARED = new BlastWaveScheduler();

	private static final class ScheduledWave {
		final BlastWaveEvent event;
		float remainingDelayS;
		boolean seismicPending;
		float seismicDelayS;

		ScheduledWave(BlastWaveEvent event, float remainingDelayS, boolean seismicPending, float seismicDelayS) {
			this.event = event;
			this.remainingDelayS = remainingDelayS;
			this.seismicPending = seismicPending;
			this.seismicDelayS = seismicDelayS;
		}
	}

	private final ArrayDeque<ScheduledWave> queue = new ArrayDeque<>();

	public BlastWaveScheduler() {
	}

	public static BlastWaveScheduler shared() {
		return SHARED;
	}

	public static float arrivalDelaySeconds(double distM) {
		if (!Double.isFinite(distM) || distM <= 0.0) {
			return 0.0f;
		}
		return Math.clamp((float) (distM / SPEED_OF_SOUND_MPS), 0.0f, MAX_DELAY_S);
	}

	public static float seismicArrivalDelaySeconds(double distM) {
		if (!Double.isFinite(distM) || distM <= 0.0) {
			return 0.0f;
		}
		return Math.clamp((float) (distM / SEISMIC_SPEED_MPS), 0.0f, MAX_DELAY_S);
	}

	/**
	 * Computes peak incident overpressure (kPa) matching {@code crates/sector0_ballistics/src/blast_physics.rs}:
	 * Hopkinson-Cranz cube-root scaling, Sadovsky law ({@code 95/Z + 390/Z^2 + 1300/Z^3}),
	 * Gurney-Bowen small-charge attenuation ({@code W < 0.85 kg}), and directional muzzle/backblast gain.
	 */
	public static float computeOverpressureKpa(
		double distM,
		float tntEqKg,
		float[] sourceDir,
		float directivity,
		int sourceKind,
		float[] dirToListener
	) {
		if (!Double.isFinite(distM) || distM < 0.0 || !Float.isFinite(tntEqKg) || tntEqKg <= 0.0f) {
			return 0.0f;
		}
		double cbrtW = Math.cbrt(tntEqKg);
		if (!Double.isFinite(cbrtW) || cbrtW <= 1e-6) {
			return 0.0f;
		}
		double safeR = Math.max(distM, MIN_BLAST_DIST_M);
		double z = safeR / cbrtW;
		if (!Double.isFinite(z) || z <= 1e-6) {
			return 0.0f;
		}
		double z2 = z * z;
		double z3 = z2 * z;
		double sadovsky = 95.0 / z + 390.0 / z2 + 1300.0 / z3;

		double smallScale = tntEqKg < SMALL_CHARGE_REF_KG
			? Math.pow(tntEqKg / SMALL_CHARGE_REF_KG, SMALL_CHARGE_GURNEY_EXP)
			: 1.0;
		float dirMult = directionalMultiplier(sourceDir, directivity, sourceKind, dirToListener);
		double result = sadovsky * smallScale * dirMult;
		return Double.isFinite(result) && result > 0.0 ? (float) result : 0.0f;
	}

	public static float computeOverpressureKpa(
		BlastWaveEvent event,
		double listenerX,
		double listenerY,
		double listenerZ
	) {
		if (event == null || !Double.isFinite(listenerX) || !Double.isFinite(listenerY) || !Double.isFinite(listenerZ)) {
			return 0.0f;
		}
		double[] origin = event.origin();
		if (!isFiniteVec3(origin)) {
			return 0.0f;
		}
		double dx = listenerX - origin[0];
		double dy = listenerY - origin[1];
		double dz = listenerZ - origin[2];
		double dist = Math.sqrt(dx * dx + dy * dy + dz * dz);
		if (!Double.isFinite(dist)) {
			return 0.0f;
		}
		if (Float.isFinite(event.maxRadiusM()) && event.maxRadiusM() > 0.0f && dist > event.maxRadiusM()) {
			return 0.0f;
		}
		float[] dirToListener = dist > 1e-5
			? new float[] {(float) (dx / dist), (float) (dy / dist), (float) (dz / dist)}
			: new float[] {0.0f, 0.0f, 1.0f};
		return computeOverpressureKpa(dist, event.tntEqKg(), event.dir(), event.directivity(), event.sourceKind(), dirToListener);
	}

	public static float directionalMultiplier(
		float[] sourceDir,
		float directivity,
		int sourceKind,
		float[] dirToListener
	) {
		if (!Float.isFinite(directivity) || directivity <= 0.0f || sourceKind == BlastWaveEvent.SOURCE_EXPLOSION) {
			return 1.0f;
		}
		if (sourceDir == null || sourceDir.length < 3 || dirToListener == null || dirToListener.length < 3) {
			return 1.0f;
		}
		float sLen = vecLen(sourceDir[0], sourceDir[1], sourceDir[2]);
		float lLen = vecLen(dirToListener[0], dirToListener[1], dirToListener[2]);
		if (sLen < 1e-6f || lLen < 1e-6f) {
			return 1.0f;
		}
		float k = Math.clamp(directivity, 0.0f, 1.0f);
		float cosTheta = Math.clamp(
			(sourceDir[0] * dirToListener[0] + sourceDir[1] * dirToListener[1] + sourceDir[2] * dirToListener[2]) / (sLen * lLen),
			-1.0f,
			1.0f
		);
		float frontLobe = (float) Math.pow(0.5 * (1.0 + cosTheta), 1.35);
		float gain = (1.0f - k) + 1.385f * k * frontLobe;
		return Float.isFinite(gain) && gain > 0.0f ? gain : 1.0f;
	}

	public void enqueue(BlastWaveEvent event, double[] listenerPos) {
		if (listenerPos == null || listenerPos.length < 3) {
			return;
		}
		enqueue(event, listenerPos[0], listenerPos[1], listenerPos[2]);
	}

	public void enqueue(BlastWaveEvent event, double listenerX, double listenerY, double listenerZ) {
		if (event == null || !Float.isFinite(event.tntEqKg()) || event.tntEqKg() <= 0.0f) {
			return;
		}
		if (!Double.isFinite(listenerX) || !Double.isFinite(listenerY) || !Double.isFinite(listenerZ)) {
			return;
		}
		double[] origin = event.origin();
		if (!isFiniteVec3(origin)) {
			return;
		}
		double dx = listenerX - origin[0];
		double dy = listenerY - origin[1];
		double dz = listenerZ - origin[2];
		double distM = Math.sqrt(dx * dx + dy * dy + dz * dz);
		if (!Double.isFinite(distM)) {
			return;
		}
		float maxR = event.maxRadiusM();
		if (Float.isFinite(maxR) && maxR > 0.0f && distM > maxR) {
			return;
		}
		float delayS = arrivalDelaySeconds(distM);
		boolean seismicEligible = (event.sourceKind() == BlastWaveEvent.SOURCE_EXPLOSION
			|| event.sourceKind() == BlastWaveEvent.SOURCE_SHAHED_DETONATION)
			&& event.tntEqKg() >= SEISMIC_MIN_TNT_KG
			&& distM <= SEISMIC_MAX_RANGE_M;
		float seismicDelayS = seismicEligible ? seismicArrivalDelaySeconds(distM) : 0.0f;
		while (queue.size() >= MAX_QUEUED_WAVES) {
			queue.pollFirst();
		}
		queue.addLast(new ScheduledWave(event, delayS, seismicEligible, seismicDelayS));
	}

	/**
	 * Advances scheduled waves by {@code dtS} and dispatches arrived shockwaves to
	 * {@link CameraShakeController} and {@link ConcussionController}.
	 *
	 * @return number of shockwaves that arrived during this tick
	 */
	public int tick(
		float dtS,
		double listenerX,
		double listenerY,
		double listenerZ,
		boolean seatEnclosed,
		CameraShakeController shakeController,
		ConcussionController concussionController
	) {
		return tick(dtS, listenerX, listenerY, listenerZ, 0.0f, seatEnclosed, shakeController, concussionController);
	}

	public int tick(
		float dtS,
		double listenerX,
		double listenerY,
		double listenerZ,
		float listenerYawDeg,
		boolean seatEnclosed,
		CameraShakeController shakeController,
		ConcussionController concussionController
	) {
		if (queue.isEmpty() || !Float.isFinite(dtS) || dtS < 0.0f) {
			return 0;
		}
		if (!Double.isFinite(listenerX) || !Double.isFinite(listenerY) || !Double.isFinite(listenerZ)) {
			return 0;
		}
		float dt = Math.min(dtS, 1.0f);
		int arrived = 0;
		Iterator<ScheduledWave> it = queue.iterator();
		while (it.hasNext()) {
			ScheduledWave wave = it.next();
			if (wave.seismicPending) {
				wave.seismicDelayS -= dt;
				if (wave.seismicDelayS <= 1e-5f) {
					wave.seismicPending = false;
					dispatchSeismicArrival(wave.event, listenerX, listenerY, listenerZ, seatEnclosed, shakeController);
				}
			}
			wave.remainingDelayS -= dt;
			if (wave.remainingDelayS > 1e-5f) {
				continue;
			}
			it.remove();
			arrived++;
			dispatchArrival(
				wave.event, listenerX, listenerY, listenerZ, listenerYawDeg,
				seatEnclosed, shakeController, concussionController
			);
		}
		return arrived;
	}

	private static void dispatchSeismicArrival(
		BlastWaveEvent event,
		double listenerX,
		double listenerY,
		double listenerZ,
		boolean seatEnclosed,
		CameraShakeController shakeController
	) {
		if (shakeController == null) {
			return;
		}
		double[] origin = event.origin();
		double dx = listenerX - origin[0];
		double dy = listenerY - origin[1];
		double dz = listenerZ - origin[2];
		double distM = Math.sqrt(dx * dx + dy * dy + dz * dz);
		if (!Double.isFinite(distM) || distM > SEISMIC_MAX_RANGE_M) {
			return;
		}
		shakeController.onSeismicGroundShock(event.tntEqKg(), (float) distM, seatEnclosed);
	}

	private static void dispatchArrival(
		BlastWaveEvent event,
		double listenerX,
		double listenerY,
		double listenerZ,
		float listenerYawDeg,
		boolean seatEnclosed,
		CameraShakeController shakeController,
		ConcussionController concussionController
	) {
		double[] origin = event.origin();
		double dx = listenerX - origin[0];
		double dy = listenerY - origin[1];
		double dz = listenerZ - origin[2];
		double distM = Math.sqrt(dx * dx + dy * dy + dz * dz);
		if (!Double.isFinite(distM)) {
			return;
		}
		if (Float.isFinite(event.maxRadiusM()) && event.maxRadiusM() > 0.0f && distM > event.maxRadiusM()) {
			return;
		}
		float[] dirToListener = distM > 1e-5
			? new float[] {(float) (dx / distM), (float) (dy / distM), (float) (dz / distM)}
			: new float[] {0.0f, 0.0f, 1.0f};
		float overpressureKpa = computeOverpressureKpa(
			distM, event.tntEqKg(), event.dir(), event.directivity(), event.sourceKind(), dirToListener
		);
		if (overpressureKpa <= 0.0f) {
			return;
		}
		if (shakeController != null) {
			shakeController.onBlastWaveArrival(
				overpressureKpa, (float) distM, dirToListener, listenerYawDeg, seatEnclosed, event.sourceKind()
			);
		}
		if (concussionController != null) {
			concussionController.applyBlast(
				overpressureKpa, event.tntEqKg(), seatEnclosed,
				dirToListener[0], dirToListener[1], dirToListener[2]
			);
		}
	}

	public int pendingCount() {
		return queue.size();
	}

	public void clear() {
		queue.clear();
	}

	public void reset() {
		queue.clear();
	}

	private static boolean isFiniteVec3(double[] v) {
		return v != null && v.length >= 3
			&& Double.isFinite(v[0]) && Double.isFinite(v[1]) && Double.isFinite(v[2]);
	}

	private static float vecLen(float x, float y, float z) {
		if (!Float.isFinite(x) || !Float.isFinite(y) || !Float.isFinite(z)) {
			return 0.0f;
		}
		return (float) Math.sqrt(x * x + y * y + z * z);
	}
}
