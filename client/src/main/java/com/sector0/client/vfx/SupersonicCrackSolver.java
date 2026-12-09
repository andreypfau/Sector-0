package com.sector0.client.vfx;

import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.input.CameraShakeController;
import com.sector0.client.state.ClientWorldState.ActiveProjectile;
import com.sector0.client.state.ClientWorldState.ActiveWeaponBullet;
import com.sector0.client.weapon.WeaponShaderBridge;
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
	public static final float SMALL_ARMS_MIN_CALIBER_MM = 4.5f;
	public static final double MAX_PASS_DISTANCE_M = 10.0;
	public static final double SMALL_ARMS_CRACK_MAX_DIST_M = 12.0;
	public static final double SMALL_ARMS_NEAR_CRACK_DIST_M = 3.5;
	public static final double SMALL_ARMS_EAR_FLINCH_DIST_M = 1.35;
	public static final double SMALL_ARMS_WHIZ_MAX_DIST_M = 6.0;
	public static final float PRONE_FLINCH_SCALE = 0.55f;
	public static final float ENCLOSED_FLINCH_SCALE = 0.15f;
	public static final float FLINCH_TRAUMA_EXPOSED = 0.08f;
	public static final float FLINCH_TRAUMA_ENCLOSED = 0.02f;

	private static final int MAX_TRACKED_IDS = 1024;
	private static final SupersonicCrackSolver SHARED = new SupersonicCrackSolver();

	public enum FlybyOutcome {
		SUPERSONIC_CRACK,
		SUBSONIC_WHIZ
	}

	public record SmallArmsFlybyEvent(
		int projectileId,
		FlybyOutcome outcome,
		double emitX,
		double emitY,
		double emitZ,
		float closestDistanceM,
		float volume,
		float pitch,
		boolean nearCrack,
		float suppressionPulse,
		float flinchRollDeg,
		float flinchPitchDeg,
		float flinchTrauma,
		boolean earFlinch
	) {
	}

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
	private final LinkedHashSet<Integer> triggeredSmallArmsIds = new LinkedHashSet<>();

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
	 * Exact physical Doppler pitch ratio {@code c / (c - v_r)} where {@code v_r > 0} means approaching
	 * the listener (higher pitch) and {@code v_r < 0} means receding (lower pitch).
	 */
	public static float dopplerPitchRatio(float radialSpeedTowardListenerMps) {
		if (!Float.isFinite(radialSpeedTowardListenerMps)) {
			return 1.0f;
		}
		float clampedVr = Math.clamp(radialSpeedTowardListenerMps, -0.85f * SPEED_OF_SOUND_MPS, 0.45f * SPEED_OF_SOUND_MPS);
		return Math.clamp(SPEED_OF_SOUND_MPS / (SPEED_OF_SOUND_MPS - clampedVr), 0.55f, 1.80f);
	}

	/**
	 * Evaluates a small-arms ({@code >= 4.5 mm}) bullet segment for either:
	 * <ul>
	 *   <li>{@link FlybyOutcome#SUPERSONIC_CRACK} ({@code speed > 343 m/s}, {@code d <= 12 m}) with exact
	 *       Mach-cone tangent emit point {@code backDist = d / sqrt(M^2 - 1)}, near-miss suppression
	 *       ({@code <= 3.5 m}), prone-attenuated ({@code 0.55×}) micro-flinch, and {@code < 1.35 m} ear flinch.</li>
	 *   <li>{@link FlybyOutcome#SUBSONIC_WHIZ} ({@code speed <= 343 m/s}, {@code d <= 6 m}, e.g. {@code 5.45 УС})
	 *       with physical Doppler pitch shift and strictly ZERO crack and ZERO flinch spike.</li>
	 * </ul>
	 */
	public Optional<SmallArmsFlybyEvent> evaluateSmallArmsFlyby(
		int projectileId,
		double prevX, double prevY, double prevZ,
		double currX, double currY, double currZ,
		float speedMps,
		float caliberMm,
		double listenerX, double listenerY, double listenerZ,
		boolean prone,
		boolean seatEnclosed,
		CameraShakeController shakeController
	) {
		if (!Float.isFinite(speedMps) || speedMps <= 1.0f) {
			return Optional.empty();
		}
		if (!Float.isFinite(caliberMm) || caliberMm < SMALL_ARMS_MIN_CALIBER_MM) {
			return Optional.empty();
		}
		if (!Double.isFinite(prevX) || !Double.isFinite(prevY) || !Double.isFinite(prevZ)
			|| !Double.isFinite(currX) || !Double.isFinite(currY) || !Double.isFinite(currZ)
			|| !Double.isFinite(listenerX) || !Double.isFinite(listenerY) || !Double.isFinite(listenerZ)) {
			return Optional.empty();
		}
		if (triggeredSmallArmsIds.contains(projectileId)) {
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
		if (!Double.isFinite(distM)) {
			return Optional.empty();
		}

		double segLen = Math.sqrt(segLenSq);
		double invLen = 1.0 / segLen;
		double dirX = dx * invLen;
		double dirY = dy * invLen;
		double dirZ = dz * invLen;

		if (speedMps > SPEED_OF_SOUND_MPS) {
			if (distM > SMALL_ARMS_CRACK_MAX_DIST_M) {
				return Optional.empty();
			}
			recordSmallArmsTriggered(projectileId);

			// Exact Mach-cone tangent emission point perpendicular-rearward along flight trajectory.
			double mach = speedMps / (double) SPEED_OF_SOUND_MPS;
			double backDist = distM / Math.sqrt(Math.max(mach * mach - 1.0, 1e-4));
			double emitX = cx - dirX * backDist;
			double emitY = cy - dirY * backDist;
			double emitZ = cz - dirZ * backDist;

			boolean nearCrack = distM <= SMALL_ARMS_NEAR_CRACK_DIST_M;
			float distFactor = Math.clamp(1.0f - (float) (distM / SMALL_ARMS_CRACK_MAX_DIST_M), 0.0f, 1.0f);
			float vol = Math.clamp(0.45f + 0.70f * (float) Math.pow(distFactor, 0.60), 0.25f, 1.25f)
				* (seatEnclosed ? 0.30f : 1.0f);
			float pitch = Math.clamp(0.94f + 0.16f * distFactor, 0.88f, 1.15f);

			float suppressionPulse = 0.0f;
			float flinchRollDeg = 0.0f;
			float flinchPitchDeg = 0.0f;
			float flinchTrauma = 0.0f;
			boolean earFlinch = false;

			if (nearCrack) {
				float prox = Math.clamp(1.0f - (float) (distM / SMALL_ARMS_NEAR_CRACK_DIST_M), 0.0f, 1.0f);
				float stanceScale = seatEnclosed ? ENCLOSED_FLINCH_SCALE : (prone ? PRONE_FLINCH_SCALE : 1.0f);
				suppressionPulse = (seatEnclosed ? 0.12f : 1.0f) * (0.38f + 0.48f * prox);
				float flinchMag = (0.85f + 1.45f * prox) * stanceScale;
				// Roll away from the side the bullet passed on (sharp Tarkov-style involuntary flinch).
				double crossY = dirZ * lx - dirX * lz;
				float sideSign = crossY >= 0.0 ? 1.0f : -1.0f;
				flinchRollDeg = sideSign * flinchMag;
				flinchPitchDeg = -0.45f * flinchMag;
				flinchTrauma = (0.065f + 0.085f * prox) * stanceScale;
				earFlinch = !seatEnclosed && distM < SMALL_ARMS_EAR_FLINCH_DIST_M;
				if (shakeController != null && flinchTrauma > 0.0f) {
					shakeController.addTrauma(flinchTrauma);
					shakeController.addFlinchKick(flinchPitchDeg, sideSign * flinchMag * 0.32f, flinchRollDeg, 0.26f);
				}
			}

			return Optional.of(new SmallArmsFlybyEvent(
				projectileId,
				FlybyOutcome.SUPERSONIC_CRACK,
				emitX, emitY, emitZ,
				(float) distM,
				vol,
				pitch,
				nearCrack,
				suppressionPulse,
				flinchRollDeg,
				flinchPitchDeg,
				flinchTrauma,
				earFlinch
			));
		}

		// Subsonic bullet (<= 343 m/s, e.g. 5.45 US 303 m/s): ONLY quiet aerodynamic Doppler whiz within 6 m!
		if (distM > SMALL_ARMS_WHIZ_MAX_DIST_M) {
			return Optional.empty();
		}
		recordSmallArmsTriggered(projectileId);

		// Compute radial velocity toward listener at segment start -> midpoint for realistic Doppler pitch.
		double fromStartX = listenerX - prevX;
		double fromStartY = listenerY - prevY;
		double fromStartZ = listenerZ - prevZ;
		double fromStartLen = Math.sqrt(fromStartX * fromStartX + fromStartY * fromStartY + fromStartZ * fromStartZ);
		float radialSpeed = 0.0f;
		if (fromStartLen > 1e-4) {
			radialSpeed = (float) ((dirX * fromStartX + dirY * fromStartY + dirZ * fromStartZ) / fromStartLen) * speedMps;
		}
		float pitch = dopplerPitchRatio(radialSpeed);
		float distFactor = Math.clamp(1.0f - (float) (distM / SMALL_ARMS_WHIZ_MAX_DIST_M), 0.0f, 1.0f);
		float vol = Math.clamp(0.22f + 0.42f * distFactor, 0.12f, 0.65f) * (seatEnclosed ? 0.25f : 1.0f);
		float mildSupp = (distM <= SMALL_ARMS_NEAR_CRACK_DIST_M && !seatEnclosed) ? (0.06f * distFactor) : 0.0f;

		return Optional.of(new SmallArmsFlybyEvent(
			projectileId,
			FlybyOutcome.SUBSONIC_WHIZ,
			cx, cy, cz,
			(float) distM,
			vol,
			pitch,
			false,
			mildSupp,
			0.0f,
			0.0f,
			0.0f,
			false
		));
	}

	/**
	 * Scans active client small-arms bullets each tick, playing supersonic crack or subsonic Doppler whiz,
	 * pulsing {@link WeaponShaderBridge#addSuppressionPulse(float)}, and adding micro-flinch trauma.
	 */
	public int processSmallArmsBullets(
		Collection<ActiveWeaponBullet> bullets,
		int localPlayerEntityId,
		double listenerX, double listenerY, double listenerZ,
		boolean prone,
		boolean seatEnclosed,
		CameraShakeController shakeController,
		Sector0AudioEngine audioEngine,
		Minecraft client
	) {
		return processSmallArmsBullets(
			bullets, java.util.List.of(), localPlayerEntityId,
			listenerX, listenerY, listenerZ, prone, seatEnclosed, shakeController, audioEngine, client
		);
	}

	/**
	 * Scans active client small-arms bullets plus short-range terminal segments (bullets that impacted on
	 * the same tick they spawned), playing supersonic crack or subsonic Doppler whiz, pulsing Tarkov
	 * suppression blur/vignette, and applying directional camera flinch.
	 */
	public int processSmallArmsBullets(
		Collection<ActiveWeaponBullet> bullets,
		Collection<ActiveWeaponBullet> terminalBullets,
		int localPlayerEntityId,
		double listenerX, double listenerY, double listenerZ,
		boolean prone,
		boolean seatEnclosed,
		CameraShakeController shakeController,
		Sector0AudioEngine audioEngine,
		Minecraft client
	) {
		boolean noActive = bullets == null || bullets.isEmpty();
		boolean noTerm = terminalBullets == null || terminalBullets.isEmpty();
		if (noActive && noTerm) {
			triggeredSmallArmsIds.clear();
			return 0;
		}
		Set<Integer> activeIds = new HashSet<>((bullets != null ? bullets.size() : 0) + (terminalBullets != null ? terminalBullets.size() : 0));
		int fired = 0;
		if (!noActive) {
			for (ActiveWeaponBullet b : bullets) {
				fired += evaluateAndDispatchBullet(
					b, activeIds, localPlayerEntityId,
					listenerX, listenerY, listenerZ, prone, seatEnclosed, shakeController, audioEngine, client
				);
			}
		}
		if (!noTerm) {
			for (ActiveWeaponBullet b : terminalBullets) {
				fired += evaluateAndDispatchBullet(
					b, activeIds, localPlayerEntityId,
					listenerX, listenerY, listenerZ, prone, seatEnclosed, shakeController, audioEngine, client
				);
			}
		}
		triggeredSmallArmsIds.retainAll(activeIds);
		return fired;
	}

	private int evaluateAndDispatchBullet(
		ActiveWeaponBullet b,
		Set<Integer> activeIds,
		int localPlayerEntityId,
		double listenerX, double listenerY, double listenerZ,
		boolean prone,
		boolean seatEnclosed,
		CameraShakeController shakeController,
		Sector0AudioEngine audioEngine,
		Minecraft client
	) {
		int bid = b.bulletId();
		activeIds.add(bid);
		if (localPlayerEntityId != Integer.MIN_VALUE && b.shooterEntityId() == localPlayerEntityId && !b.hasBounced()) {
			return 0;
		}
		Optional<SmallArmsFlybyEvent> evOpt = evaluateSmallArmsFlyby(
			bid,
			b.prevX(), b.prevY(), b.prevZ(),
			b.x(), b.y(), b.z(),
			b.speedMps(),
			b.caliberMm(),
			listenerX, listenerY, listenerZ,
			prone,
			seatEnclosed,
			shakeController
		);
		if (evOpt.isPresent()) {
			SmallArmsFlybyEvent ev = evOpt.get();
			if (ev.suppressionPulse() > 0.0f) {
				WeaponShaderBridge.addSuppressionPulse(ev.suppressionPulse());
				// Channel 4 reflexive weapon flinch strictly for supersonic cracks (zero flinch on subsonic 5.45 US)
				if (ev.outcome() == FlybyOutcome.SUPERSONIC_CRACK && ev.suppressionPulse() > 0.05f) {
					float sideSign = 1.0f;
					if (client != null && client.player != null) {
						double dx = ev.emitX() - listenerX;
						double dz = ev.emitZ() - listenerZ;
						double yawRad = Math.toRadians(client.player.getYRot());
						double rightX = -Math.cos(yawRad);
						double rightZ = -Math.sin(yawRad);
						// Bullet to the right -> flinch weapon left (-1.0f), and vice versa
						sideSign = (dx * rightX + dz * rightZ) >= 0.0 ? -1.0f : 1.0f;
					}
					com.sector0.client.Sector0ClientMod.weaponClientState().physics()
						.triggerFlybyFlinch(sideSign, Math.clamp(ev.suppressionPulse(), 0.25f, 1.0f));
				}
			}
			if (audioEngine != null) {
				audioEngine.playSmallArmsFlyby(client, ev);
			}
			return 1;
		}
		return 0;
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
		triggeredSmallArmsIds.clear();
	}

	public void reset() {
		triggeredIds.clear();
		triggeredSmallArmsIds.clear();
	}

	private void recordSmallArmsTriggered(int projectileId) {
		if (!triggeredSmallArmsIds.contains(projectileId) && triggeredSmallArmsIds.size() >= MAX_TRACKED_IDS) {
			Iterator<Integer> it = triggeredSmallArmsIds.iterator();
			if (it.hasNext()) {
				it.next();
				it.remove();
			}
		}
		triggeredSmallArmsIds.add(projectileId);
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
