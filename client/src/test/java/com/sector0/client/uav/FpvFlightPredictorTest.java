package com.sector0.client.uav;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.mojang.blaze3d.vertex.VertexConsumer;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.FiberFilamentSync;
import com.sector0.client.protocol.Sector0Messages.FpvLinkTelemetry;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.UavSpawn;
import com.sector0.client.protocol.Sector0Messages.UavStateBatch;
import com.sector0.client.protocol.Sector0Messages.UavStateEntry;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.radio.RadioOpenAlMixer;
import com.sector0.client.radio.RadioUdpClient;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.render.Sector0ShaderConfig;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.UavClientEntity;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.state.VehicleClientEntity;
import java.util.List;
import java.util.concurrent.atomic.AtomicInteger;
import net.minecraft.resources.Identifier;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

class FpvFlightPredictorTest {
	@Test
	void bfRateMatchesReferenceModValues() {
		assertEquals(0.0f, FpvFlightPredictor.bfRate(0.0f, 1.15f, 0.67f, 0.0f), 1e-6f);

		float rateQuarter = FpvFlightPredictor.bfRate(0.25f, 1.15f, 0.67f, 0.0f);
		assertTrue(
			rateQuarter >= 68.5f && rateQuarter <= 69.6f,
			"bfRate(0.25, 1.15, 0.67, 0) expected ~69.07 deg/s, got " + rateQuarter
		);

		float rateFull = FpvFlightPredictor.bfRate(1.0f, 1.15f, 0.67f, 0.0f);
		assertTrue(
			rateFull >= 696.0f && rateFull <= 698.0f,
			"bfRate(1.0, 1.15, 0.67, 0) expected ~696.97 deg/s, got " + rateFull
		);

		assertEquals(-rateFull, FpvFlightPredictor.bfRate(-1.0f, 1.15f, 0.67f, 0.0f), 1e-4f);
		assertEquals(0.0f, FpvFlightPredictor.bfRate(Float.NaN, 1.15f, 0.67f, 0.0f), 1e-6f);
	}

	@Test
	void stickyThrottleRampsAndHoldsOnRelease() {
		FpvFlightPredictor predictor = new FpvFlightPredictor();
		predictor.resetForFpvAttach(new Quaternionf(), false, FpvFlightPredictor.REFERENCE_MASS_KG);
		assertEquals(0.45f, predictor.throttle01(), 1e-5f);
		assertEquals(-0.10f, predictor.getLeftStickY(), 1e-4f);

		// Hold W for 0.5 s in 16 ms frames -> +0.20 throttle (0.40/s).
		for (int i = 0; i < 25; i++) {
			predictor.stepAcro(0.02f, true, false, false, false, false, null);
		}
		float heldThrottle = predictor.throttle01();
		assertEquals(0.65f, heldThrottle, 1e-3f, "holding W for 0.5s must advance throttle by +0.20");
		assertEquals(heldThrottle * 2.0f - 1.0f, predictor.getLeftStickY(), 1e-4f);

		// Release W for 0.5 s -> sticky throttle holds exact value!
		for (int i = 0; i < 25; i++) {
			predictor.stepAcro(0.02f, false, false, false, false, false, null);
		}
		assertEquals(heldThrottle, predictor.throttle01(), 1e-5f, "releasing W must hold exact throttle");

		// Hold A for 0.25 s -> yaw ramps toward -1 at 2.0/s (-0.50).
		for (int i = 0; i < 25; i++) {
			predictor.stepAcro(0.01f, false, false, true, false, false, null);
		}
		assertEquals(-0.50f, predictor.getLeftStickX(), 1e-3f, "holding A for 0.25s must ramp yaw to -0.50 at 2.0/s");

		// Release A for 0.10 s -> yaw decays back toward 0 at 3.5/s (-0.50 + 0.35 = -0.15).
		for (int i = 0; i < 10; i++) {
			predictor.stepAcro(0.01f, false, false, false, false, false, null);
		}
		assertEquals(-0.15f, predictor.getLeftStickX(), 1e-3f, "releasing A for 0.10s must decay yaw by 0.35 at 3.5/s");

		// Release A for another 0.10 s -> clamps cleanly at 0.0 without crossing sign.
		for (int i = 0; i < 10; i++) {
			predictor.stepAcro(0.01f, false, false, false, false, false, null);
		}
		assertEquals(0.0f, predictor.getLeftStickX(), 1e-5f);
	}

	@Test
	void angularLpfPreventsInstantSnap() {
		FpvFlightPredictor predictor = new FpvFlightPredictor();
		predictor.resetForFpvAttach(new Quaternionf(), false, FpvFlightPredictor.REFERENCE_MASS_KG);
		float targetRate = FpvFlightPredictor.bfRate(1.0f, 1.15f, 0.67f, 0.0f);

		// Frame 1: sudden full mouse roll step over 16 ms -> must reach < 40% of target rate.
		predictor.accumulateMouseDelta(15.0f, 0.0f);
		predictor.stepAcro(0.016f, false, false, false, false, false, null);
		float frame1Rate = predictor.smoothRollRateDegS();
		assertTrue(
			frame1Rate > targetRate * 0.20f && frame1Rate < targetRate * 0.40f,
			"frame 1 roll rate after 16 ms LPF should be < 40% of target (" + targetRate + "), got " + frame1Rate
		);

		// Continued full roll input converges smoothly and monotonically toward target without overshoot.
		float prevRate = frame1Rate;
		for (int frame = 0; frame < 30; frame++) {
			predictor.accumulateMouseDelta(15.0f, 0.0f);
			predictor.stepAcro(0.016f, false, false, false, false, false, null);
			float curRate = predictor.smoothRollRateDegS();
			assertTrue(curRate >= prevRate - 1e-4f, "LPF step response must be monotonic");
			assertTrue(curRate <= targetRate + 1e-3f, "LPF step response must never overshoot target");
			prevRate = curRate;
		}
		assertTrue(
			prevRate > targetRate * 0.98f,
			"after 480 ms (12*tau), smoothRollRate should converge near target, got " + prevRate
		);
	}

	@Test
	void mavicYawScalesWithZoom() {
		ClientWorldState world = new ClientWorldState();
		world.setLocalPlayerEntityId(101);
		world.apply(new UavSpawn(
			71, 0, 101, 1, UavAssetRegistry.ID_MAVIC_3T, "", Sector0Flags.UAV_FLAG_OPERATOR_LIVE,
			new double[] {0.0, 110.0, 0.0}, new float[3], 0.0f, 0.0f, 0.0f, 0, 0.0f, List.of(), new double[3]
		), 100L, 100_000_000L);

		UavCameraState cam1x = new UavCameraState();
		cam1x.onServerMessage(telemetryFor(71, 2), world);
		assertEquals(1.0f, cam1x.currentZoomFactor(), 1e-4f);
		float yawStart1x = cam1x.predictedMavicYawRad();
		float pitchStart1x = cam1x.camTiltDeg();
		cam1x.consumeMouseDelta(6.0, 6.0);
		float yawDelta1x = Math.abs(cam1x.targetMavicYawRad() - yawStart1x);
		float pitchDelta1x = Math.abs(cam1x.camTiltDeg() - pitchStart1x);
		var axes1x = cam1x.sampleAndConsumePilotAxes(world.activeUav(71).orElseThrow(), false, false, false, false, false, false, 0.05f);

		UavCameraState cam28x = new UavCameraState();
		cam28x.onServerMessage(telemetryFor(71, 2), world);
		cam28x.cycleZoom();
		cam28x.cycleZoom();
		cam28x.cycleZoom();
		assertEquals(28.0f, cam28x.targetZoomFactor(), 1e-4f);
		// Verify smooth log-space zoom ramp (no 1-frame snap) before settling at 28x.
		cam28x.stepZoomSmoothing(0.05f);
		float midZoom = cam28x.currentZoomFactor();
		assertTrue(midZoom > 1.5f && midZoom < 20.0f, "drone zoom must glide smoothly instead of snapping, got " + midZoom);
		for (int i = 0; i < 60; i++) {
			cam28x.stepZoomSmoothing(0.05f);
		}
		assertEquals(28.0f, cam28x.currentZoomFactor(), 1e-3f);
		float yawStart28x = cam28x.predictedMavicYawRad();
		float pitchStart28x = cam28x.camTiltDeg();
		cam28x.consumeMouseDelta(6.0, 6.0);
		float yawDelta28x = Math.abs(cam28x.targetMavicYawRad() - yawStart28x);
		float pitchDelta28x = Math.abs(cam28x.camTiltDeg() - pitchStart28x);
		var axes28x = cam28x.sampleAndConsumePilotAxes(world.activeUav(71).orElseThrow(), false, false, false, false, false, false, 0.05f);

		assertTrue(yawDelta1x > 0.01f && pitchDelta1x > 0.5f, "1x mouse delta must move both Mavic yaw and gimbal pitch");
		assertEquals(yawDelta1x / 28.0f, yawDelta28x, 1e-4f, "28x Mavic local yaw delta must be exact 1/28 of 1x");
		assertEquals(pitchDelta1x / 28.0f, pitchDelta28x, 1e-4f, "28x Mavic gimbal pitch delta must be exact 1/28 of 1x");
		assertEquals(axes1x.yaw() / 28.0f, axes28x.yaw(), 1e-4f, "28x Mavic yaw control axis must be exact 1/28 of 1x");
	}

	@Test
	void uavClientEntityClockAnchoringEliminatesJitter() {
		ClientWorldState world = new ClientWorldState();
		long spawnNs = 1_000_000_000L;
		world.apply(new UavSpawn(
			88, 0, 101, 1, UavAssetRegistry.ID_FPV_QUAD_10, "", Sector0Flags.UAV_FLAG_OPERATOR_LIVE,
			new double[] {0.0, 80.0, 0.0}, new float[] {20.0f, 0.0f, 0.0f},
			0.0f, 0.0f, 0.0f, 0, 0.0f, List.of(), new double[3]
		), 1000L, spawnNs);

		// Consecutive server ticks (100, 101, 102) moving +1.0 m/tick arrive with severe TCP jitter: 5 ms then 95 ms.
		long t100 = 1_050_000_000L;
		long t101 = t100 + 5_000_000L;   // 5 ms arrival gap (bunched packet)
		long t102 = t101 + 95_000_000L;  // 95 ms arrival gap (delayed packet)

		UavClientEntity entity = world.activeUav(88).orElseThrow();
		entity.applyState(100, entryAt(88, 10.0), t100);
		entity.applyState(101, entryAt(88, 11.0), t101);
		entity.applyState(102, entryAt(88, 12.0), t102);

		// Sample across the interpolated timeline at uniform 20 ms frame intervals (behind the 85 ms jitter buffer).
		double[] xs = new double[5];
		for (int i = 0; i < xs.length; i++) {
			long frameNs = t100 + VehicleClientEntity.JITTER_BUFFER_NS + (i + 1) * 18_000_000L;
			var bracket = entity.sampleAtFrameNs(frameNs);
			xs[i] = InterpolationMath.lerp(bracket.prev().pos()[0], bracket.next().pos()[0], bracket.alpha());
		}

		// Positions must be strictly monotonic and evenly spaced (~0.36 m per 18 ms), with zero clamping stalls.
		for (int i = 1; i < xs.length; i++) {
			double step = xs[i] - xs[i - 1];
			assertTrue(step > 0.25 && step < 0.50,
				"expected smooth ~0.36 m step per 18 ms frame without jitter stall, got step=" + step + " at i=" + i);
		}
	}

	@Test
	void signalBridgeOmitsCinemaWhenUavFeedActive() {
		ShaderTier prevTier = Sector0ShaderConfig.tier();
		try {
			Sector0ShaderConfig.setTier(ShaderTier.HIGH);
			Identifier cinemaHigh = Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "cinema_high");
			Identifier uavSignal = UavSignalShaderBridge.UAV_SIGNAL_POST_EFFECT_ID;
			Identifier flir = UavSignalShaderBridge.FLIR_POST_EFFECT_ID;

			// On foot (no UAV feed): cinema_high still runs normally.
			List<Identifier> onFoot = UavSignalShaderBridge.resolveLivePostEffects(
				null, false, false, false, false, false, false, false, false
			);
			assertTrue(onFoot.contains(cinemaHigh), "cinema_high should run on foot when tier=HIGH");
			assertFalse(onFoot.contains(uavSignal));

			// Active EO UAV feed: cinema_* MUST be omitted so only uav_signal runs.
			List<Identifier> uavEo = UavSignalShaderBridge.resolveLivePostEffects(
				null, false, false, false, false, false, true, false, false
			);
			assertEquals(List.of(uavSignal), uavEo, "resolveLivePostEffects must omit cinema_* during EO UAV feed");

			// Active FLIR UAV feed: flir + uav_signal only, no cinema_*.
			List<Identifier> uavFlir = UavSignalShaderBridge.resolveLivePostEffects(
				null, false, false, false, false, false, true, true, false
			);
			assertEquals(List.of(flir, uavSignal), uavFlir, "resolveLivePostEffects must omit cinema_* during FLIR UAV feed");
		} finally {
			Sector0ShaderConfig.setTier(prevTier);
		}
	}

	@Test
	void groundedFpvDefaultsToAcroAndAutoArmsOnThrottleRamp() {
		ClientWorldState world = new ClientWorldState();
		world.setLocalPlayerEntityId(101);
		world.apply(new UavSpawn(
			91, 0, 101, 1, UavAssetRegistry.ID_FPV_QUAD_10, "", Sector0Flags.UAV_FLAG_OPERATOR_LIVE,
			new double[] {0.0, 64.0, 0.0}, new float[3], 0.0f, 0.0f, 0.0f, 0, 0.0f, List.of(), new double[3]
		), 100L, 100_000_000L);
		world.apply(new UavStateBatch(1, List.of(new UavStateEntry(
			91, new double[] {0.0, 64.0, 0.0}, new float[3], 0f, 0f, 0f, 0f, 0f, 0f,
			(float) Math.toRadians(25.0), 0f, UavFlightPhase.GROUNDED_IDLE, Sector0Flags.UAV_FLAG_OPERATOR_LIVE, 120f, 0
		))), 150L, 150_000_000L);

		UavCameraState cam = new UavCameraState();
		cam.onServerMessage(telemetryFor(91, 1), world);
		assertTrue(cam.isAcroMode(), "FPV_CAM must default to Mode-2 Acro");
		assertEquals(0.0f, cam.acroThrottle(), 1e-5f, "grounded FPV must start at 0% throttle");
		assertFalse(cam.isMotorsArmed(), "grounded FPV starts disarmed until N or throttle > 0.10");

		// Holding W for 0.30 s ramps throttle to 0.12 (> 0.10) -> auto-arms motors.
		UavClientEntity uav = world.activeUav(91).orElseThrow();
		for (int i = 0; i < 6; i++) {
			cam.consumeMouseDelta(12.0, -8.0);
			cam.sampleAndConsumePilotAxes(uav, true, false, false, false, false, false, 0.05f);
		}
		assertTrue(cam.acroThrottle() > 0.10f);
		assertTrue(cam.isMotorsArmed(), "ramping throttle > 0.10 while grounded must auto-arm motors");
		assertEquals(0.0f, cam.flightPredictor().smoothRollRateDegS(), 1e-5f,
			"grounded FPV must lock angular roll rate while spooling on pad");
		assertEquals(0.0f, cam.flightPredictor().smoothPitchRateDegS(), 1e-5f,
			"grounded FPV must lock angular pitch rate while spooling on pad");
		Quaternionf padRot = cam.flightPredictor().bodyOrientation(new Quaternionf());
		Vector3f padUp = padRot.transform(new Vector3f(0.0f, 1.0f, 0.0f));
		assertEquals(1.0f, padUp.y, 1e-4f, "grounded FPV body orientation must stay level on pad");

		// Releasing W and pressing N to disarm while spooling on pad must stay disarmed across frames.
		assertFalse(cam.toggleMotorsArmed(), "N while armed on pad must disarm motors");
		for (int i = 0; i < 4; i++) {
			cam.sampleAndConsumePilotAxes(uav, false, false, false, false, false, false, 0.05f);
		}
		assertFalse(cam.isMotorsArmed(), "disarming on pad must not auto-rearm when W is not held");
	}

	@Test
	void bodyLocalQuaternionIntegrationHasNoGimbalLockAtVerticalPitch() {
		FpvFlightPredictor predictor = new FpvFlightPredictor();
		// Start pitched straight up (+90 deg around X -> nose points along +Y).
		Quaternionf straightUp = new Quaternionf().rotationX((float) (Math.PI * 0.5));
		predictor.resetForFpvAttach(straightUp, false, FpvFlightPredictor.REFERENCE_MASS_KG);

		// Apply pure roll input: nose (+Y) must remain aligned along +Y while drone spins around its nose.
		for (int i = 0; i < 10; i++) {
			predictor.accumulateMouseDelta(15.0f, 0.0f);
			predictor.stepAcro(0.016f, false, false, false, false, false, null);
		}
		Vector3f nose = predictor.bodyOrientation(new Quaternionf()).transform(new Vector3f(0.0f, 0.0f, -1.0f));
		assertEquals(0.0f, nose.x, 1e-3f, "pure body-local roll while vertical must keep nose pointing straight up");
		assertEquals(1.0f, nose.y, 1e-3f);
		assertEquals(0.0f, nose.z, 1e-3f);
	}

	@Test
	void fiberFilamentRendererCachesTerrainDrapeAcrossFramesUntilNewSync() {
		FiberFilamentRenderer.clearCache();
		ClientWorldState ws = new ClientWorldState();
		ws.apply(new FiberFilamentSync(
			301, false, 24.0f,
			List.of(
				new float[] {0.0f, 64.0f, 0.0f},
				new float[] {0.0f, 64.0f, -8.0f},
				new float[] {0.0f, 68.0f, -16.0f}
			)
		), 1000L);

		AtomicInteger solidCalls = new AtomicInteger();
		SolidBlockQuery countingQuery = (bx, by, bz) -> {
			solidCalls.incrementAndGet();
			return by < 64;
		};
		NoopVertexConsumer vc = new NoopVertexConsumer();

		// Frame 1 populates cache.
		FiberFilamentRenderer.emitFilamentQuads(
			new Matrix4f(), vc, ws, new Vec3(0.0, 66.0, 4.0), countingQuery,
			0.0f, 1.0f, 0.0f, 1.0f, (float) Math.toRadians(70.0), 1080, 0.1f, false
		);
		int firstFrameCalls = solidCalls.get();
		assertTrue(firstFrameCalls > 0, "initial render must query terrain drape");

		// Subsequent frames with same FiberFilamentSync must hit cache with ZERO solidQuery calls.
		for (int f = 0; f < 5; f++) {
			FiberFilamentRenderer.emitFilamentQuads(
				new Matrix4f(), vc, ws, new Vec3(0.0, 66.0, 4.0), countingQuery,
				0.0f, 1.0f, 0.0f, 1.0f, (float) Math.toRadians(70.0), 1080, 0.1f + f * 0.016f, false
			);
		}
		assertEquals(firstFrameCalls, solidCalls.get(), "steady frames must reuse cached draped node positions");

		// New FiberFilamentSync increments syncVersion and refreshes cache once.
		ws.apply(new FiberFilamentSync(
			301, false, 32.0f,
			List.of(
				new float[] {0.0f, 64.0f, 0.0f},
				new float[] {0.0f, 64.0f, -8.0f},
				new float[] {0.0f, 64.0f, -16.0f},
				new float[] {0.0f, 70.0f, -24.0f}
			)
		), 1250L);
		FiberFilamentRenderer.emitFilamentQuads(
			new Matrix4f(), vc, ws, new Vec3(0.0, 66.0, 4.0), countingQuery,
			0.0f, 1.0f, 0.0f, 1.0f, (float) Math.toRadians(70.0), 1080, 0.3f, false
		);
		int afterSyncCalls = solidCalls.get();
		assertTrue(afterSyncCalls > firstFrameCalls, "new FiberFilamentSync must refresh terrain drape cache");
		FiberFilamentRenderer.emitFilamentQuads(
			new Matrix4f(), vc, ws, new Vec3(0.0, 66.0, 4.0), countingQuery,
			0.0f, 1.0f, 0.0f, 1.0f, (float) Math.toRadians(70.0), 1080, 0.316f, false
		);
		assertEquals(afterSyncCalls, solidCalls.get(), "next frame after sync must hit updated cache");
		FiberFilamentRenderer.clearCache();
	}

	@Test
	void radioOpenAlMixerStartsIdleAndSkipsWorkWhenNoRadioActive() {
		RadioOpenAlMixer mixer = new RadioOpenAlMixer();
		RadioClientState radioState = new RadioClientState();
		ClientWorldState worldState = new ClientWorldState();
		RadioUdpClient udpClient = new RadioUdpClient();
		assertTrue(mixer.isIdle());
		assertFalse(udpClient.hasActiveStreams());

		mixer.tick(null, radioState, worldState, null, udpClient, 1.0f);
		assertTrue(mixer.isIdle(), "idle mixer must stay idle without opening streams");
		assertFalse(mixer.hasActiveStreams());
	}

	@Test
	void acroMouseStickIsInvariantBetween60HzAnd240HzWith125HzMouse() {
		float degPerSec = 450.0f;

		// 1) 60 Hz display with mouse report every frame (7.5 deg/frame).
		FpvFlightPredictor pred60 = new FpvFlightPredictor();
		pred60.resetForFpvAttach(new Quaternionf(), false, FpvFlightPredictor.REFERENCE_MASS_KG);
		float dt60 = 1.0f / 60.0f;
		double sum60 = 0.0;
		int count60 = 0;
		for (int f = 0; f < 60; f++) {
			pred60.accumulateMouseDelta(degPerSec * dt60, 0.0f);
			pred60.stepAcro(dt60, false, false, false, false, false, null);
			if (f >= 6) { // skip initial 100 ms ramp-in
				sum60 += pred60.getRightStickX();
				count60++;
			}
		}
		double avg60 = sum60 / count60;

		// 2) 240 Hz display with 125 Hz mouse reports (~every 8 ms -> ~48% empty frames).
		FpvFlightPredictor pred240 = new FpvFlightPredictor();
		pred240.resetForFpvAttach(new Quaternionf(), false, FpvFlightPredictor.REFERENCE_MASS_KG);
		float dt240 = 1.0f / 240.0f;
		float mousePeriod = 1.0f / 125.0f;
		float nextReportTime = mousePeriod;
		double sum240 = 0.0;
		int count240 = 0;
		for (int f = 0; f < 240; f++) {
			float tEnd = (f + 1) * dt240;
			while (nextReportTime <= tEnd + 1e-6f) {
				pred240.accumulateMouseDelta(degPerSec * mousePeriod, 0.0f);
				nextReportTime += mousePeriod;
			}
			pred240.stepAcro(dt240, false, false, false, false, false, null);
			if (f >= 24) { // skip initial 100 ms ramp-in
				sum240 += pred240.getRightStickX();
				count240++;
			}
		}
		double avg240 = sum240 / count240;

		assertTrue(avg60 > 0.45 && avg60 < 0.55, "60 Hz steady 450 deg/s expected ~0.50 rollAxis, got " + avg60);
		double relDiff = Math.abs(avg240 - avg60) / avg60;
		assertTrue(
			relDiff < 0.15,
			"240 Hz / 125 Hz mouse average rollAxis (" + avg240 + ") must match 60 Hz (" + avg60 + ") within 15%, relDiff=" + relDiff
		);
	}

	@Test
	void mavicZeroDtPoseUsesPredictedYawAndSmoothPitch() {
		ClientWorldState world = new ClientWorldState();
		world.setLocalPlayerEntityId(101);
		long spawnNs = 1_000_000_000L;
		world.apply(new UavSpawn(
			73, 0, 101, 1, UavAssetRegistry.ID_MAVIC_3T, "", Sector0Flags.UAV_FLAG_OPERATOR_LIVE,
			new double[] {0.0, 110.0, 0.0}, new float[3], 0.0f, 0.0f, 0.0f, 0, 0.0f, List.of(), new double[3]
		), 1000L, spawnNs);

		UavCameraState cam = new UavCameraState();
		cam.onServerMessage(telemetryFor(73, 2), world);

		// Sweep mouse right & down and advance several render frames so local yaw/pitch glide off server values.
		cam.consumeMouseDelta(12.0, 10.0);
		long frameNs = spawnNs;
		for (int i = 0; i < 6; i++) {
			frameNs += 16_000_000L;
			cam.computeCameraPose(world, UavAssetRegistry.shared(), frameNs, 0.016f, null);
		}
		float expectedYawDeg = InterpolationMath.wrapDegrees(180.0f - (float) Math.toDegrees(cam.predictedMavicYawRad()));
		float expectedPitchDeg = -cam.flightPredictor().smoothMavicPitchDeg();
		assertTrue(Math.abs(InterpolationMath.wrapDegrees(expectedYawDeg - 180.0f)) > 3.0f,
			"predicted Mavic yaw must have moved away from server yaw 0");

		// Spot Target / pause call passes dtS = 0.0f -> MUST return predicted yaw & smooth pitch, not stale server yaw.
		UavCameraState.CameraPose zeroDtPose = cam.computeCameraPose(world, UavAssetRegistry.shared(), frameNs, 0.0f, null)
			.orElseThrow();
		assertEquals(expectedYawDeg, zeroDtPose.yawDeg(), 1e-3f, "dtS=0 pose must match predictedMavicYawRad");
		assertEquals(expectedPitchDeg, zeroDtPose.pitchDeg(), 1e-3f, "dtS=0 pose must match smoothMavicPitchDeg");
	}

	@Test
	void mavicYawControllerTracksUnbufferedCurrYawInsteadOfJitterBuffer() {
		ClientWorldState world = new ClientWorldState();
		world.setLocalPlayerEntityId(101);
		long spawnNs = 1_000_000_000L;
		world.apply(new UavSpawn(
			74, 0, 101, 1, UavAssetRegistry.ID_MAVIC_3T, "", Sector0Flags.UAV_FLAG_OPERATOR_LIVE,
			new double[] {0.0, 120.0, 0.0}, new float[3], 0.0f, 0.0f, 0.0f, 0, 0.0f, List.of(), new double[3]
		), 1000L, spawnNs);

		long t100 = 1_050_000_000L;
		world.apply(new UavStateBatch(100, List.of(new UavStateEntry(
			74, new double[] {0.0, 120.0, 0.0}, new float[3], 0.0f, 0.0f, 0.0f, 0f, 0f, 0.0f,
			(float) Math.toRadians(-25.0), 3200f, UavFlightPhase.MANUAL_HOVER_RECON,
			Sector0Flags.UAV_FLAG_OPERATOR_LIVE, 180f, 0
		))), 1050L, t100);

		UavCameraState cam = new UavCameraState();
		cam.onServerMessage(telemetryFor(74, 2), world);

		// Sweep mouse right by 20 deg -> targetMavicYawRad moves to -11 deg (-0.19199 rad).
		cam.consumeMouseDelta(20.0, 0.0);
		float targetYaw = cam.targetMavicYawRad();
		assertTrue(targetYaw < -0.15f);

		// Server tick 101 arrives already aligned with targetYaw, while 85 ms jitter-buffered sampleAtFrameNs at t100 + 85ms still sees yaw=0.
		long t101 = 1_100_000_000L;
		world.apply(new UavStateBatch(101, List.of(new UavStateEntry(
			74, new double[] {0.0, 120.0, 0.0}, new float[3], targetYaw, 0.0f, 0.0f, 0f, 0f, targetYaw,
			(float) Math.toRadians(-25.0), 3200f, UavFlightPhase.MANUAL_HOVER_RECON,
			Sector0Flags.UAV_FLAG_OPERATOR_LIVE, 180f, 0
		))), 1100L, t101);

		long delayedSampleFrameNs = t100 + VehicleClientEntity.JITTER_BUFFER_NS;
		UavClientEntity entity = world.activeUav(74).orElseThrow();
		assertEquals(0.0f, entity.sampleAtFrameNs(delayedSampleFrameNs).prev().yawRad(), 1e-4f,
			"sanity check: jitter-buffered bracket still holds old yaw=0");

		cam.computeCameraPose(world, UavAssetRegistry.shared(), delayedSampleFrameNs, 0.016f, null);
		var axes = cam.sampleAndConsumePilotAxes(entity, false, false, false, false, false, false, 0.05f);
		assertEquals(0.0f, axes.yaw(), 1e-3f,
			"Mavic yaw P-controller must close feedback against unbuffered curr.yawRad(), not delayed jitter buffer");
	}

	@Test
	void groundedMavicLocksYawAndFailsafeFpvLocksAcroAngularIntegration() {
		// 1) Grounded Mavic locks target & predicted yaw to server yaw with zero yaw stick.
		FpvFlightPredictor mavicPred = new FpvFlightPredictor();
		mavicPred.resetForMavicAttach(0.5f, -25.0f, true);
		mavicPred.consumeMavicMouseDelta(25.0f, 0.0f, 1.0f, false);
		mavicPred.stepMavic(0.016f, false, false, false, false, false, false, true, 0.5f, false, false);
		assertEquals(0.5f, mavicPred.targetMavicYawRad(), 1e-5f, "grounded Mavic must lock target yaw to server yaw");
		assertEquals(0.5f, mavicPred.predictedMavicYawRad(), 1e-5f, "grounded Mavic must lock predicted yaw to server yaw");
		assertEquals(0.0f, mavicPred.getLeftStickX(), 1e-5f, "grounded Mavic must not output yaw stick");

		// 2) FPV in FAILSAFE_RTH_OR_HOVER and BURNING_SPIRAL locks local Acro angular integration.
		ClientWorldState world = new ClientWorldState();
		world.setLocalPlayerEntityId(101);
		long t0 = 1_000_000_000L;
		world.apply(new UavSpawn(
			95, 0, 101, 1, UavAssetRegistry.ID_FPV_QUAD_10, "", Sector0Flags.UAV_FLAG_OPERATOR_LIVE,
			new double[] {0.0, 90.0, 0.0}, new float[3], 0.0f, 0.0f, 0.0f, 0, 0.0f, List.of(), new double[3]
		), 1000L, t0);
		UavCameraState cam = new UavCameraState();
		cam.onServerMessage(telemetryFor(95, 1), world);

		for (UavFlightPhase lockedPhase : new UavFlightPhase[] {UavFlightPhase.FAILSAFE_RTH_OR_HOVER, UavFlightPhase.BURNING_SPIRAL}) {
			t0 += 50_000_000L;
			world.apply(new UavStateBatch(lockedPhase == UavFlightPhase.FAILSAFE_RTH_OR_HOVER ? 10 : 11, List.of(new UavStateEntry(
				95, new double[] {0.0, 85.0, 0.0}, new float[] {0, -8, 0}, 0.0f, 0.0f, 0.0f, 0f, 0f, 0f,
				(float) Math.toRadians(25.0), 0f, lockedPhase, Sector0Flags.UAV_FLAG_OPERATOR_LIVE, 100f, 0
			))), t0 / 1_000_000L, t0);
			cam.consumeMouseDelta(15.0, 15.0);
			cam.computeCameraPose(world, UavAssetRegistry.shared(), t0 + VehicleClientEntity.JITTER_BUFFER_NS, 0.016f, null);
			assertEquals(0.0f, cam.flightPredictor().smoothRollRateDegS(), 1e-5f,
				"FPV local angular integration must be locked during " + lockedPhase);
			assertEquals(0.0f, cam.flightPredictor().smoothPitchRateDegS(), 1e-5f,
				"FPV local pitch integration must be locked during " + lockedPhase);
		}
	}

	private static final class NoopVertexConsumer implements VertexConsumer {
		@Override public VertexConsumer addVertex(float x, float y, float z) { return this; }
		@Override public VertexConsumer setColor(int r, int g, int b, int a) { return this; }
		@Override public VertexConsumer setColor(int color) { return this; }
		@Override public VertexConsumer setUv(float u, float v) { return this; }
		@Override public VertexConsumer setUv1(int u, int v) { return this; }
		@Override public VertexConsumer setUv2(int u, int v) { return this; }
		@Override public VertexConsumer setUv3(float u, float v) { return this; }
		@Override public VertexConsumer setNormal(float nx, float ny, float nz) { return this; }
		@Override public VertexConsumer setLineWidth(float width) { return this; }
	}

	private static FpvLinkTelemetry telemetryFor(int uavId, int signalMode) {
		return new FpvLinkTelemetry(
			uavId, signalMode, 1.0f, 0.0f, false, 0.0f, 1800.0f, 0.0f,
			0.95f, 45.0f, 0.0f, 0, new double[3], 0, ""
		);
	}

	private static UavStateEntry entryAt(int uavId, double x) {
		return new UavStateEntry(
			uavId, new double[] {x, 80.0, 0.0}, new float[] {20.0f, 0.0f, 0.0f},
			0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, (float) Math.toRadians(25.0),
			4200.0f, UavFlightPhase.MANUAL_FPV_FLIGHT, Sector0Flags.UAV_FLAG_OPERATOR_LIVE, 120.0f, 0
		);
	}
}
