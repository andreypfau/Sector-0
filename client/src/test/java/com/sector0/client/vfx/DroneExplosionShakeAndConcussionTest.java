package com.sector0.client.vfx;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.audio.ConcussionAudioMixer;
import com.sector0.client.audio.ConcussionAudioMixer.TinnitusTarget;
import com.sector0.client.input.CameraShakeController;
import com.sector0.client.input.CameraShakeController.ShakeOffset;
import com.sector0.client.protocol.Sector0Messages.BlastWaveEvent;
import org.junit.jupiter.api.Test;

final class DroneExplosionShakeAndConcussionTest {

	@Test
	void shahedDetonationTriggersStage1SeismicShock() {
		BlastWaveScheduler scheduler = new BlastWaveScheduler();
		CameraShakeController shake = new CameraShakeController();
		ConcussionController concussion = new ConcussionController();

		// 45 kg Shahed-136 warhead 40 m away: seismic delay ~0.025 s, air blast delay ~0.117 s.
		BlastWaveEvent shahed = new BlastWaveEvent(
			new double[] {40.0, 64.0, 0.0},
			45.0f,
			new float[] {0.0f, 1.0f, 0.0f},
			0.0f,
			BlastWaveEvent.SOURCE_SHAHED_DETONATION,
			600.0f,
			700
		);
		scheduler.enqueue(shahed, 0.0, 64.0, 0.0);
		assertEquals(1, scheduler.pendingCount());

		// After 0.04 s: Stage-1 seismic ground shock must arrive ahead of the air shockwave.
		int arrivedEarly = scheduler.tick(0.04f, 0.0, 64.0, 0.0, false, shake, concussion);
		assertEquals(0, arrivedEarly, "air blast at 40 m must not arrive by 0.04 s");
		assertEquals(1, scheduler.pendingCount());
		assertEquals(0.0f, shake.trauma(), 1e-6f, "seismic shock must not modify air-blast trauma");
		assertEquals(0.0f, concussion.intensity(), 1e-6f, "seismic shock must not induce concussion");

		ShakeOffset seismicFrame = shake.sample(0.01f);
		assertTrue(
			Math.abs(seismicFrame.pitchDeg()) > 0.35f,
			"Shahed detonation at 40 m must trigger Stage-1 seismic jolt > 0.35 deg, got " + seismicFrame.pitchDeg()
		);

		// After another 0.10 s (total 0.14 s): air wave arrives with strong trauma and concussion.
		int arrivedAir = scheduler.tick(0.10f, 0.0, 64.0, 0.0, false, shake, concussion);
		assertEquals(1, arrivedAir, "air blast at 40 m must arrive by 0.14 s");
		assertEquals(0, scheduler.pendingCount());
		assertTrue(shake.trauma() > 0.35f, "Shahed air blast at 40 m must apply substantial trauma");
		assertTrue(concussion.intensity() > 0.30f, "Shahed air blast at 40 m must induce concussion");
	}

	@Test
	void nearbyFpvAndVogExplosionsProduceVisibleCameraKickAndTremor() {
		// 1) VOG-17 (0.02 kg TNT) at 5 m: overpressure ~3.7 kPa -> peak combined pitch/roll >= 1.2 deg.
		float vogP = BlastWaveScheduler.computeOverpressureKpa(
			5.0, 0.02f, new float[] {0f, 1f, 0f}, 0.0f, BlastWaveEvent.SOURCE_GRENADE_BLAST, new float[] {-1f, 0f, 0f}
		);
		assertTrue(vogP > 3.0f && vogP < 4.5f, "expected VOG-17 @ 5 m around 3.7 kPa, got " + vogP);

		CameraShakeController vogShake = new CameraShakeController();
		vogShake.onBlastWaveArrival(vogP, 5.0f, new float[] {-1f, 0f, 0f}, 0.0f, false, BlastWaveEvent.SOURCE_GRENADE_BLAST);
		float vogPeak = samplePeakCombinedPitchRoll(vogShake, false);
		assertTrue(
			vogPeak >= 1.2f && vogPeak <= 12.0f,
			"VOG-17 at 5 m must produce punchy bounded shake in [1.2, 12.0] deg, got " + vogPeak
		);

		// Front-facing VOG-17 at 5 m (blast ahead of camera) must also exceed 1.2 deg.
		CameraShakeController vogFront = new CameraShakeController();
		vogFront.onBlastWaveArrival(vogP, 5.0f, new float[] {0f, 0f, -1f}, 0.0f, false, BlastWaveEvent.SOURCE_GRENADE_BLAST);
		float vogFrontPeak = samplePeakCombinedPitchRoll(vogFront, false);
		assertTrue(
			vogFrontPeak >= 1.2f,
			"front-aspect VOG-17 at 5 m must produce >= 1.2 deg peak combined pitch/roll, got " + vogFrontPeak
		);

		// 2) FPV OG-7V (0.28 kg TNT) at 10 m: overpressure ~7.0 kPa -> peak combined pitch/roll >= 1.2 deg.
		float fpvP = BlastWaveScheduler.computeOverpressureKpa(
			10.0, 0.28f, new float[] {0f, 1f, 0f}, 0.0f, BlastWaveEvent.SOURCE_EXPLOSION, new float[] {-1f, 0f, 0f}
		);
		assertTrue(fpvP > 6.0f && fpvP < 8.0f, "expected FPV OG-7V @ 10 m around 7.0 kPa, got " + fpvP);

		CameraShakeController fpvShake = new CameraShakeController();
		fpvShake.onBlastWaveArrival(fpvP, 10.0f, new float[] {-1f, 0f, 0f}, 0.0f, false, BlastWaveEvent.SOURCE_EXPLOSION);
		float fpvPeak = samplePeakCombinedPitchRoll(fpvShake, false);
		assertTrue(
			fpvPeak >= 1.2f && fpvPeak <= 14.0f,
			"FPV OG-7V at 10 m must produce punchy bounded shake in [1.2, 14.0] deg, got " + fpvPeak
		);
		assertTrue(fpvPeak > vogPeak, "FPV OG-7V at 10 m (~7 kPa) should hit harder than VOG-17 at 5 m (~3.7 kPa)");

		// 3) Distant weak explosion (P < 1.0 kPa at 80 m) must NOT be over-shaken.
		CameraShakeController distantShake = new CameraShakeController();
		distantShake.onBlastWaveArrival(0.6f, 80.0f, new float[] {-1f, 0f, 0f}, 0.0f, false, BlastWaveEvent.SOURCE_EXPLOSION);
		float distantPeak = samplePeakCombinedPitchRoll(distantShake, false);
		assertTrue(distantPeak < 0.75f, "distant weak blast (0.6 kPa @ 80 m) must stay subtle, got " + distantPeak);

		// 4) sampleOperatorBlastOverlay: idle returns ZERO, nearby blast returns >= 1.2 deg, decays cleanly to ZERO.
		CameraShakeController overlayShake = new CameraShakeController();
		assertEquals(ShakeOffset.ZERO, overlayShake.sampleOperatorBlastOverlay(0.016f));

		overlayShake.onBlastWaveArrival(fpvP, 10.0f, new float[] {-1f, 0f, 0f}, 0.0f, false, BlastWaveEvent.SOURCE_EXPLOSION);
		float overlayPeak = samplePeakCombinedPitchRoll(overlayShake, true);
		assertTrue(
			overlayPeak >= 1.2f,
			"UAV operator blast overlay must expose >= 1.2 deg shock for nearby FPV blast, got " + overlayPeak
		);
		for (int i = 0; i < 60; i++) {
			overlayShake.sampleOperatorBlastOverlay(0.05f);
		}
		assertEquals(
			ShakeOffset.ZERO,
			overlayShake.sampleOperatorBlastOverlay(0.05f),
			"operator blast overlay must decay cleanly back to ZERO"
		);
	}

	@Test
	void firstMildBlastFromZeroTriggersOnsetTinnitusWithoutHeavyBlur() {
		assertEquals(0.85f, ConcussionController.MILD_ONSET_MIN_KPA, 1e-6f);
		assertEquals(0.0f, ConcussionController.mildOnsetFromOverpressure(Float.NaN), 1e-6f);
		assertEquals(0.0f, ConcussionController.mildOnsetFromOverpressure(0.84f), 1e-6f);
		assertEquals(0.0f, ConcussionController.mildOnsetFromOverpressure(0.85f), 1e-6f);
		assertEquals(0.5f, ConcussionController.mildOnsetFromOverpressure(1.825f), 0.02f);
		assertEquals(1.0f, ConcussionController.mildOnsetFromOverpressure(2.8f), 1e-6f);
		assertEquals(1.0f, ConcussionController.mildOnsetFromOverpressure(10.0f), 1e-6f);

		ConcussionController conc = new ConcussionController();
		assertFalse(conc.isMildOnsetActive());
		assertEquals(0.0f, conc.mildOnsetIntensity(), 1e-6f);
		assertEquals(0.0f, conc.consumeOnsetTinnitusStrength(), 1e-6f);

		// Enclosed armor remains 100% immune to mild onset.
		conc.applyBlast(1.5f, true, 1.0f, 0.0f, 0.0f);
		assertFalse(conc.isMildOnsetActive());
		assertEquals(0.0f, conc.consumeOnsetTinnitusStrength(), 1e-6f);

		// First mild 1.5 kPa blast from zero concussion triggers onset tinnitus without heavy blur/flash.
		conc.applyBlast(1.5f, false, 1.0f, 0.0f, 0.0f);
		assertTrue(conc.isMildOnsetActive(), "1.5 kPa blast must activate mild concussion onset");
		assertTrue(conc.mildOnsetIntensity() >= 0.25f, "expected mildOnsetIntensity >= 0.25, got " + conc.mildOnsetIntensity());
		float pulse = conc.consumeOnsetTinnitusStrength();
		assertTrue(
			pulse >= 0.18f && pulse <= 0.40f,
			"first mild blast from zero must emit onset tinnitus pulse in [0.18, 0.40], got " + pulse
		);
		assertEquals(0.0f, conc.consumeOnsetTinnitusStrength(), 1e-6f, "onset pulse must be consumed once");
		assertEquals(0.0f, conc.intensity(), 1e-6f, "1.5 kPa mild blast must keep heavy visual concussion intensity at 0.0");
		assertEquals(0.0f, conc.flash(), 1e-6f, "1.5 kPa mild blast must not trigger heavy blast flash");
		assertFalse(conc.isActive(), "1.5 kPa mild blast must not activate heavy visual shell-shock post-effect");

		// Immediate second 1.5 kPa blast while still active must NOT re-fire clean-onset tinnitus pulse.
		conc.applyBlast(1.5f, false, 1.0f, 0.0f, 0.0f);
		assertTrue(conc.isMildOnsetActive());
		assertEquals(
			0.0f,
			conc.consumeOnsetTinnitusStrength(),
			1e-6f,
			"subsequent blast while already mildly concussed must not re-fire clean-onset pulse"
		);

		// Decays cleanly back to exact 0.0f after 6 s.
		for (int i = 0; i < 120; i++) {
			conc.tick(0.05f);
		}
		assertEquals(0.0f, conc.mildOnsetIntensity(), 1e-6f, "mild onset must decay to 0.0 after 6 s");
		assertFalse(conc.isMildOnsetActive());

		// After returning to zero, a new mild blast triggers clean onset again; reset() clears immediately.
		conc.applyBlast(1.5f, false, 1.0f, 0.0f, 0.0f);
		assertTrue(conc.isMildOnsetActive());
		conc.reset();
		assertFalse(conc.isMildOnsetActive());
		assertEquals(0.0f, conc.mildOnsetIntensity(), 1e-6f);
		assertEquals(0.0f, conc.consumeOnsetTinnitusStrength(), 1e-6f);
	}

	@Test
	void strongBlastFromZeroTriggersBothOnsetCueAndFullConcussion() {
		ConcussionController conc = new ConcussionController();
		conc.applyBlast(10.0f, false, 1.0f, 0.0f, 0.0f);

		float onsetPulse = conc.consumeOnsetTinnitusStrength();
		assertTrue(onsetPulse > 0.30f, "strong 10 kPa blast from zero must emit onset pulse > 0.30, got " + onsetPulse);
		assertTrue(conc.intensity() > 0.30f, "strong 10 kPa blast must trigger full concussion > 0.30, got " + conc.intensity());
		assertTrue(conc.isMildOnsetActive());
		assertTrue(conc.isActive());
	}

	@Test
	void concussionAudioMixerProducesSubtleCleanRingForMildOnsetAndStopsOnDecay() {
		// 1) Pure-Java target calculation: mild onset with intensity == 0 plays subtle high pitch 1.08f ring in [0.18, 0.38].
		TinnitusTarget onsetTarget = ConcussionAudioMixer.computeTinnitusTarget(0.0f, 0.333f, 0.273f);
		assertEquals(1.08f, onsetTarget.pitch(), 1e-5f, "mild onset tinnitus must play at clean 1.08f pitch");
		assertTrue(
			onsetTarget.volume() >= 0.18f && onsetTarget.volume() <= 0.38f,
			"mild onset tinnitus volume must lie in [0.18, 0.38], got " + onsetTarget.volume()
		);

		// 2) Returns exact 0.0f once mildOnsetIntensity == 0 (or below stop threshold) with no pulse.
		TinnitusTarget decayedTarget = ConcussionAudioMixer.computeTinnitusTarget(0.0f, 0.0f, 0.0f);
		assertEquals(0.0f, decayedTarget.volume(), 1e-6f);
		assertEquals(0.0f, ConcussionAudioMixer.computeTinnitusTarget(0.0f, 0.009f, 0.0f).volume(), 1e-6f);

		// 3) Smoothly hands off to full tinnitus loop volume & pitch when intensity > 0.08f.
		TinnitusTarget fullTarget = ConcussionAudioMixer.computeTinnitusTarget(0.60f, 1.0f, 0.0f);
		assertTrue(fullTarget.volume() > 0.50f, "full concussion intensity 0.60 must drive strong tinnitus > 0.50, got " + fullTarget.volume());
		assertEquals(ConcussionAudioMixer.computeTinnitusPitch(0.60f), fullTarget.pitch(), 1e-5f);

		// 4) Stateful mixer ticks cleanly through mild onset and stops to 0.0f when decayed.
		ConcussionController conc = new ConcussionController();
		ConcussionAudioMixer mixer = new ConcussionAudioMixer();
		conc.applyBlast(1.5f, false, 1.0f, 0.0f, 0.0f);

		mixer.tick(null, conc, false, 1000L);
		assertTrue(
			mixer.activeTinnitusVolume() >= 0.18f && mixer.activeTinnitusVolume() <= 0.38f,
			"initial mild onset mixer volume must lie in [0.18, 0.38], got " + mixer.activeTinnitusVolume()
		);
		assertEquals(1.0f, mixer.worldDuckGain(), 1e-6f, "mild onset must not duck world audio");

		for (int i = 1; i <= 120; i++) {
			conc.tick(0.05f, false);
			mixer.tick(null, conc, false, 1000L + i * 50L);
		}
		assertEquals(0.0f, mixer.activeTinnitusVolume(), 1e-6f, "mild onset ring must stop cleanly to 0.0f on decay");
	}

	private static float samplePeakCombinedPitchRoll(CameraShakeController shake, boolean operatorOverlay) {
		float peak = 0.0f;
		for (int i = 0; i < 18; i++) {
			float dt = i == 0 ? 0.0f : 0.016f;
			ShakeOffset off = operatorOverlay ? shake.sampleOperatorBlastOverlay(dt) : shake.sample(dt);
			peak = Math.max(peak, Math.abs(off.pitchDeg()) + Math.abs(off.rollDeg()));
		}
		return peak;
	}
}
