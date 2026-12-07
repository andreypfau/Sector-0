package com.sector0.client.vfx;

import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.input.CameraShakeController;
import com.sector0.client.state.ClientWorldState.ActiveProjectile;
import java.util.Collection;
import java.util.HashSet;
import java.util.Iterator;
import java.util.LinkedHashSet;
import java.util.Optional;
import java.util.Set;
import net.minecraft.client.Minecraft;

/**
 * Detects supersonic large-caliber ({@code >= 40 mm}, {@code > 343 m/s}) projectile flybys
 * passing within {@code < 10.0 m} of the listener (at most once per projectile ID), triggering
 * the N-wave ballistic crack audio and a brief camera micro-flinch.
 */
public final class SupersonicCrackSolver {
	public static final float SPEED_OF_SOUND_MPS = 343.0f;
	public static final float MIN_CALIBER_MM = 40.0f;
	public static final double MAX_PASS_DISTANCE_M = 10.0;
	public static final float FLINCH_TRAUMA_EXPOSED = 0.08f;
	public static final float FLINCH_TRAUMA_ENCLOSED = 0.02f;

	private static final int MAX_TRACKED_IDS = 1024;
	private static final SupersonicCrackSolver SHARED = new SupersonicCrackSolver();

	public record CrackEvent(
		int projectileId,
		double emitX,
		double emitY,
		double emitZ,
		float closestDistanceM,
		float volume,
		float pitch,
		float flinchTrauma
	) {
	}

	private final LinkedHashSet<Integer> triggeredIds = new LinkedHashSet<>();

	public SupersonicCrackSolver() {
	}

	public static SupersonicCrackSolver shared() {
		return SHARED;
	}

	public Optional<CrackEvent> evaluateSegment(
		int projectileId,
		double prevX, double prevY, double prevZ,
		double currX, double currY, double currZ,
		float speedMps,
		float caliberMm,
		double listenerX, double listenerY, double listenerZ,
		boolean seatEnclosed
	) {
		return evaluateSegment(
			projectileId,
			prevX, prevY, prevZ,
			currX, currY, currZ,
			speedMps, caliberMm,
			listenerX, listenerY, listenerZ,
			seatEnclosed, null
		);
	}

	public Optional<CrackEvent> evaluateSegment(
		int projectileId,
		double prevX, double prevY, double prevZ,
		double currX, double currY, double currZ,
		float speedMps,
		float caliberMm,
		double listenerX, double listenerY, double listenerZ,
		boolean seatEnclosed,
		CameraShakeController shakeController
	) {
		if (!Float.isFinite(speedMps) || speedMps <= SPEED_OF_SOUND_MPS) {
			return Optional.empty();
		}
		if (!Float.isFinite(caliberMm) || caliberMm < MIN_CALIBER_MM) {
			return Optional.empty();
		}
		if (!Double.isFinite(prevX) || !Double.isFinite(prevY) || !Double.isFinite(prevZ)
			|| !Double.isFinite(currX) || !Double.isFinite(currY) || !Double.isFinite(currZ)
			|| !Double.isFinite(listenerX) || !Double.isFinite(listenerY) || !Double.isFinite(listenerZ)) {
			return Optional.empty();
		}
		if (triggeredIds.contains(projectileId)) {
			return Optional.empty();
		}

		double dx = currX - prevX;
		double dy = currY - prevY;
		double dz = currZ - prevZ;
		double segLenSq = dx * dx + dy * dy + dz * dz;
		if (segLenSq < 1e-8) {
			return Optional.empty();
		}

		double t = ((listenerX - prevX) * dx + (listenerY - prevY) * dy + (listenerZ - prevZ) * dz) / segLenSq;
		t = Math.clamp(t, 0.0, 1.0);
		double cx = prevX + t * dx;
		double cy = prevY + t * dy;
		double cz = prevZ + t * dz;

		double lx = listenerX - cx;
		double ly = listenerY - cy;
		double lz = listenerZ - cz;
		double distM = Math.sqrt(lx * lx + ly * ly + lz * lz);
		if (!Double.isFinite(distM) || distM >= MAX_PASS_DISTANCE_M) {
			return Optional.empty();
		}

		recordTriggered(projectileId);

		// Shift acoustic origin slightly rearward along the Mach-cone tangent on the trajectory.
		double segLen = Math.sqrt(segLenSq);
		double mach = speedMps / (double) SPEED_OF_SOUND_MPS;
		double backDist = Math.min(distM / Math.sqrt(Math.max(mach * mach - 1.0, 0.25)), segLen);
		double invLen = 1.0 / segLen;
		double emitX = cx - dx * invLen * backDist;
		double emitY = cy - dy * invLen * backDist;
		double emitZ = cz - dz * invLen * backDist;

		float distFactor = Math.clamp(1.0f - (float) (distM / MAX_PASS_DISTANCE_M), 0.0f, 1.0f);
		float caliberScale = 0.65f + 0.35f * Math.min(caliberMm / 120.0f, 1.25f);
		float volume = Math.clamp(
			caliberScale * (0.45f + 0.55f * (float) Math.pow(distFactor, 0.65)),
			0.25f,
			1.35f
		) * (seatEnclosed ? 0.30f : 1.0f);
		float pitch = Math.clamp(1.04f - 0.18f * Math.min(caliberMm / 120.0f, 1.2f), 0.78f, 1.12f);
		float flinchTrauma = seatEnclosed ? FLINCH_TRAUMA_ENCLOSED : FLINCH_TRAUMA_EXPOSED;

		if (shakeController != null) {
			shakeController.addTrauma(flinchTrauma);
		}
		return Optional.of(new CrackEvent(
			projectileId, emitX, emitY, emitZ, (float) distM, volume, pitch, flinchTrauma
		));
	}

	/**
	 * Scans active client projectiles each tick, playing {@code ballistics.supersonic_crack}
	 * and adding micro-flinch trauma for any passing supersonic {@code >= 40mm} round.
	 */
	public int processProjectiles(
		Collection<ActiveProjectile> projectiles,
		int localVehicleId,
		double listenerX, double listenerY, double listenerZ,
		boolean seatEnclosed,
		CameraShakeController shakeController,
		Sector0AudioEngine audioEngine,
		Minecraft client
	) {
		if (projectiles == null || projectiles.isEmpty()) {
			triggeredIds.clear();
			return 0;
		}
		Set<Integer> activeIds = new HashSet<>(projectiles.size());
		int fired = 0;
		for (ActiveProjectile proj : projectiles) {
			int pid = proj.projectileId();
			activeIds.add(pid);
			if (localVehicleId != Integer.MIN_VALUE && proj.ownerVehicleId() == localVehicleId) {
				continue;
			}
			float[] vel = proj.velocity();
			float speedMps = (float) Math.sqrt(vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]);
			Optional<CrackEvent> crackOpt = evaluateSegment(
				pid,
				proj.prevX(), proj.prevY(), proj.prevZ(),
				proj.x(), proj.y(), proj.z(),
				speedMps,
				proj.caliberMm(),
				listenerX, listenerY, listenerZ,
				seatEnclosed,
				shakeController
			);
			if (crackOpt.isPresent()) {
				CrackEvent crack = crackOpt.get();
				if (audioEngine != null) {
					audioEngine.playSupersonicCrack(client, crack.emitX(), crack.emitY(), crack.emitZ(), crack.volume(), crack.pitch());
				}
				fired++;
			}
		}
		triggeredIds.retainAll(activeIds);
		return fired;
	}

	public boolean hasTriggered(int projectileId) {
		return triggeredIds.contains(projectileId);
	}

	public void clear() {
		triggeredIds.clear();
	}

	public void reset() {
		triggeredIds.clear();
	}

	private void recordTriggered(int projectileId) {
		if (!triggeredIds.contains(projectileId) && triggeredIds.size() >= MAX_TRACKED_IDS) {
			Iterator<Integer> it = triggeredIds.iterator();
			if (it.hasNext()) {
				it.next();
				it.remove();
			}
		}
		triggeredIds.add(projectileId);
	}
}
