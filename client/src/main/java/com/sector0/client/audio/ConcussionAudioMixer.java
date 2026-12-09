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
	public static final float MILD_ONSET_TINNITUS_PITCH = 1.08f;
	public static final float MILD_ONSET_STOP_THRESHOLD = 0.01f;
	public static final float MILD_ONSET_MIN_VOLUME = 0.18f;
	public static final float MILD_ONSET_MAX_VOLUME = 0.38f;
	public static final long START_COOLDOWN_MS = 750L;

	public record TinnitusTarget(float volume, float pitch) {
		public static final TinnitusTarget SILENT = new TinnitusTarget(0.0f, 1.0f);

		public boolean isActive() {
			return volume > 0.005f;
		}
	}

	private VehicleLoopSound tinnitusLoop;
	private long lastStartMs = Long.MIN_VALUE;
	private float currentTinnitusVolume;
	private float currentWorldDuckGain = 1.0f;
	private boolean mildOnsetArmed;
	private float mildOnsetStartGain;
	private float mildOnsetPeakRef;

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

	public static TinnitusTarget computeTinnitusTarget(
		float concussionIntensity,
		float mildOnsetIntensity,
		float onsetPulse
	) {
		float c = Float.isFinite(concussionIntensity) ? Math.clamp(concussionIntensity, 0.0f, 1.0f) : 0.0f;
		float mild = Float.isFinite(mildOnsetIntensity) ? Math.clamp(mildOnsetIntensity, 0.0f, 1.0f) : 0.0f;
		float pulse = Float.isFinite(onsetPulse) ? Math.clamp(onsetPulse, 0.0f, MILD_ONSET_MAX_VOLUME) : 0.0f;

		if (c > TINNITUS_THRESHOLD) {
			float fullVol = Math.clamp(0.85f * (float) Math.pow(c, 0.90), 0.0f, 0.85f);
			float floorVol = pulse > 0.0f
				? Math.clamp(pulse, MILD_ONSET_MIN_VOLUME, MILD_ONSET_MAX_VOLUME)
				: 0.0f;
			return new TinnitusTarget(Math.max(fullVol, floorVol), computeTinnitusPitch(c));
		}

		if (pulse > 0.0f) {
			float vol = Math.clamp(
				Math.max(pulse, MILD_ONSET_MAX_VOLUME * mild),
				MILD_ONSET_MIN_VOLUME,
				MILD_ONSET_MAX_VOLUME
			);
			return new TinnitusTarget(vol, MILD_ONSET_TINNITUS_PITCH);
		}

		if (mild > MILD_ONSET_STOP_THRESHOLD) {
			float vol = Math.clamp(MILD_ONSET_MAX_VOLUME * mild, 0.0f, MILD_ONSET_MAX_VOLUME);
			return new TinnitusTarget(vol, MILD_ONSET_TINNITUS_PITCH);
		}

		return TinnitusTarget.SILENT;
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
		if (seatEnclosed || concussion == null) {
			if (concussion != null) {
				concussion.consumeOnsetTinnitusStrength();
			}
			clearMildOnsetLatch();
			currentTinnitusVolume = 0.0f;
			stopLoop(soundManager);
			return;
		}

		// Only explosive blast concussion drives abrams.concussion_ring; acoustic mild ringing uses audio.tinnitus_mild.
		float intensity = concussion.blastConcussionIntensity();
		float mild = concussion.mildOnsetIntensity();
		float onsetPulse = concussion.consumeOnsetTinnitusStrength();

		TinnitusTarget target;
		if (intensity > TINNITUS_THRESHOLD) {
			clearMildOnsetLatch();
			target = computeTinnitusTarget(intensity, mild, onsetPulse);
		} else {
			if (onsetPulse > 0.0f) {
				mildOnsetArmed = true;
				mildOnsetStartGain = Math.clamp(onsetPulse, MILD_ONSET_MIN_VOLUME, MILD_ONSET_MAX_VOLUME);
				mildOnsetPeakRef = Math.max(mild, 0.25f);
			}
			if (mildOnsetArmed && mild > MILD_ONSET_STOP_THRESHOLD) {
				float frac = Math.clamp(mild / mildOnsetPeakRef, 0.0f, 1.0f);
				float effectiveMild = Math.clamp((mildOnsetStartGain * frac) / MILD_ONSET_MAX_VOLUME, 0.0f, 1.0f);
				target = computeTinnitusTarget(0.0f, effectiveMild, onsetPulse);
			} else {
				clearMildOnsetLatch();
				target = TinnitusTarget.SILENT;
			}
		}

		float targetVol = target.volume();
		currentTinnitusVolume = targetVol;

		if (targetVol <= 0.005f) {
			stopLoop(soundManager);
			return;
		}
		if (soundManager == null) {
			return;
		}

		float targetPitch = target.pitch();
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
		clearMildOnsetLatch();
		lastStartMs = Long.MIN_VALUE;
		currentTinnitusVolume = 0.0f;
		currentWorldDuckGain = 1.0f;
	}

	private void clearMildOnsetLatch() {
		mildOnsetArmed = false;
		mildOnsetStartGain = 0.0f;
		mildOnsetPeakRef = 0.0f;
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
