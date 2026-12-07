package com.sector0.client.audio;

import com.sector0.client.vfx.ConcussionController;
import net.minecraft.client.sounds.SoundManager;
import net.minecraft.sounds.SoundSource;

/**
 * Modulates the non-positional {@code abrams.concussion_ring} tinnitus loop and computes
 * world-audio ducking gain from {@link ConcussionController}, with strict enclosed-armor cutoff.
 */
public final class ConcussionAudioMixer {
	public static final float TINNITUS_THRESHOLD = 0.08f;
	public static final long START_COOLDOWN_MS = 750L;

	private VehicleLoopSound tinnitusLoop;
	private long lastStartMs = Long.MIN_VALUE;
	private float currentTinnitusVolume;
	private float currentWorldDuckGain = 1.0f;

	public static float computeTinnitusVolume(ConcussionController concussion, boolean seatEnclosed) {
		if (seatEnclosed || concussion == null || concussion.intensity() <= TINNITUS_THRESHOLD) {
			return 0.0f;
		}
		return concussion.tinnitusGain();
	}

	public static float computeTinnitusPitch(float concussionIntensity) {
		float c = Float.isFinite(concussionIntensity) ? Math.clamp(concussionIntensity, 0.0f, 1.0f) : 0.0f;
		return 0.96f + 0.08f * c;
	}

	public static float computeWorldDuckGain(ConcussionController concussion, boolean seatEnclosed) {
		if (seatEnclosed || concussion == null) {
			return 1.0f;
		}
		return concussion.worldDuckGain();
	}

	public void tick(
		SoundManager soundManager,
		ConcussionController concussion,
		boolean seatEnclosed,
		long nowMs
	) {
		currentWorldDuckGain = computeWorldDuckGain(concussion, seatEnclosed);
		float targetVol = computeTinnitusVolume(concussion, seatEnclosed);
		currentTinnitusVolume = targetVol;

		if (targetVol <= 0.005f) {
			stopLoop(soundManager);
			return;
		}
		if (soundManager == null) {
			return;
		}

		float targetPitch = computeTinnitusPitch(concussion.intensity());
		if (tinnitusLoop == null || tinnitusLoop.isStopped() || !soundManager.isActive(tinnitusLoop)) {
			if (lastStartMs != Long.MIN_VALUE && nowMs - lastStartMs < START_COOLDOWN_MS) {
				return;
			}
			float startVol = Math.min(targetVol, 0.08f);
			VehicleLoopSound created = new VehicleLoopSound(
				Sector0AudioEngine.CONCUSSION_RING,
				SoundSource.PLAYERS,
				0.0, 0.0, 0.0,
				startVol,
				targetPitch,
				true
			);
			created.updateTarget(0.0, 0.0, 0.0, targetVol, targetPitch, true);
			soundManager.play(created);
			tinnitusLoop = created;
			lastStartMs = nowMs;
			return;
		}

		tinnitusLoop.updateTarget(0.0, 0.0, 0.0, targetVol, targetPitch, true);
	}

	public float worldDuckGain() {
		return currentWorldDuckGain;
	}

	public float activeTinnitusVolume() {
		return currentTinnitusVolume;
	}

	public void clear(SoundManager soundManager) {
		stopLoop(soundManager);
		lastStartMs = Long.MIN_VALUE;
		currentTinnitusVolume = 0.0f;
		currentWorldDuckGain = 1.0f;
	}

	private void stopLoop(SoundManager soundManager) {
		if (tinnitusLoop != null) {
			tinnitusLoop.stopLoop();
			if (soundManager != null) {
				soundManager.stop(tinnitusLoop);
			}
			tinnitusLoop = null;
		}
	}
}
