package com.sector0.client.audio;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.audio.UavAcousticPhysics.AcousticPropagationResult;
import com.sector0.client.uav.UavAssetRegistry;
import java.util.Map;
import net.minecraft.sounds.SoundSource;
import org.junit.jupiter.api.Test;

final class UavAcousticPhysicsTest {

	private static final Map<String, Double> ALL_UAV_MAX_RANGES = Map.of(
		UavAssetRegistry.ID_SHAHED_136, 1000.0,
		UavAssetRegistry.ID_LANCET_3, 520.0,
		UavAssetRegistry.ID_RQ20_PUMA, 360.0,
		UavAssetRegistry.ID_FPV_QUAD_10, 260.0,
		UavAssetRegistry.ID_MAVIC_3T, 180.0
	);

	@Test
	void sphericalSpreadingBeatsLinearAndCompensatedVolumeNeverExceedsOneAcrossAllUavs() {
		for (var entry : ALL_UAV_MAX_RANGES.entrySet()) {
			String specId = entry.getKey();
			double maxRange = entry.getValue();

			// Verify 1/r spherical spreading beats vanilla linear rolloff.
			if (UavAssetRegistry.ID_SHAHED_136.equals(specId)) {
				AcousticPropagationResult near = UavAcousticPhysics.computeSample(
					specId, 20.0, maxRange, 20.0, 0.0, 0.0, 0.0f, 0.0f, 30.0, 0, false, 7, 1.0
				);
				AcousticPropagationResult far = UavAcousticPhysics.computeSample(
					specId, 300.0, maxRange, 300.0, 0.0, 0.0, 0.0f, 0.0f, 30.0, 0, false, 7, 1.0
				);
				assertTrue(
					far.physicalGain() < 0.35f * near.physicalGain(),
					specId + " physicalGain(300m)=" + far.physicalGain()
						+ " must be < 0.35 * physicalGain(20m)=" + near.physicalGain()
				);
			} else {
				AcousticPropagationResult near = UavAcousticPhysics.computeSample(
					specId, 10.0, maxRange, 10.0, 0.0, 0.0, 0.0f, 0.0f, 30.0, 0, false, 7, 1.0
				);
				AcousticPropagationResult far = UavAcousticPhysics.computeSample(
					specId, 100.0, maxRange, 100.0, 0.0, 0.0, 0.0f, 0.0f, 30.0, 0, false, 7, 1.0
				);
				assertTrue(
					far.physicalGain() < 0.35f * near.physicalGain(),
					specId + " physicalGain(100m)=" + far.physicalGain()
						+ " must be < 0.35 * physicalGain(10m)=" + near.physicalGain()
				);
			}

			// Sweep d = 0 .. maxRange including 0.999 * maxRange and exact maxRange:
			// monotonic decay of physicalGain to 0.0f and strictly bounded compensatedVolume in [0, 1].
			double[] sampleFracs = {
				0.0, 0.005, 0.02, 0.05, 0.10, 0.25, 0.50, 0.70, 0.78, 0.85, 0.92, 0.96, 0.985, 0.999, 1.0, 1.05
			};
			float prevPhysical = Float.POSITIVE_INFINITY;
			for (double frac : sampleFracs) {
				double d = frac * maxRange;
				AcousticPropagationResult r = UavAcousticPhysics.computeSample(
					specId, d, maxRange, d, 0.0, 0.0, 0.0f, 0.0f, 30.0, 0, false, 42, 3.5
				);
				assertTrue(Float.isFinite(r.compensatedVolume()), specId + " NaN/Inf compensatedVolume at frac=" + frac);
				assertTrue(Float.isFinite(r.lowPassGainHf()), specId + " NaN/Inf lowPassGainHf at frac=" + frac);
				assertTrue(Float.isFinite(r.physicalGain()), specId + " NaN/Inf physicalGain at frac=" + frac);
				assertTrue(
					r.compensatedVolume() >= 0.0f && r.compensatedVolume() <= 1.0f,
					specId + " compensatedVolume out of [0,1] at d=" + d + ": " + r.compensatedVolume()
				);
				assertTrue(
					r.physicalGain() >= 0.0f && r.physicalGain() <= 1.0f,
					specId + " physicalGain out of [0,1] at d=" + d + ": " + r.physicalGain()
				);
				assertTrue(
					r.physicalGain() <= prevPhysical + 1e-6f,
					specId + " physicalGain must decay monotonically at frac=" + frac
						+ ": " + r.physicalGain() + " > " + prevPhysical
				);
				prevPhysical = r.physicalGain();
				if (frac >= 1.0) {
					assertEquals(0.0f, r.physicalGain(), 1e-6f, specId + " must reach 0 at maxRange");
					assertEquals(0.0f, r.compensatedVolume(), 1e-6f, specId + " compensated must reach 0 at maxRange");
				}
			}

			// Verify OpenAL linear attenuation product closely reproduces physicalGain in the main audible envelope.
			double midD = 0.50 * maxRange;
			AcousticPropagationResult mid = UavAcousticPhysics.computeSample(
				specId, midD, maxRange, midD, 0.0, 0.0, 0.0f, 0.0f, 30.0, 0, false, 42, 3.5
			);
			float openAlLinear = (float) Math.max(0.0, 1.0 - midD / maxRange);
			assertEquals(
				mid.physicalGain(),
				mid.compensatedVolume() * openAlLinear,
				1e-4f,
				specId + " OpenAL linear compensation must reconstruct exact physicalGain"
			);
		}

		// Non-finite input guard: zero NaN/Inf.
		AcousticPropagationResult bad = UavAcousticPhysics.computeSample(
			UavAssetRegistry.ID_FPV_QUAD_10, Double.NaN, 260.0, Double.NaN, 0.0, 0.0,
			Float.NaN, Float.POSITIVE_INFINITY, Double.NaN, -3, false, 1, Double.NaN
		);
		assertEquals(0.0f, bad.compensatedVolume(), 1e-6f);
		assertEquals(0.0f, bad.physicalGain(), 1e-6f);
		assertTrue(Float.isFinite(bad.lowPassGainHf()));
	}

	@Test
	void atmosphericAbsorptionAndVoxelOcclusionDropLowPassGainHf() {
		// ISO 9613-1 distance HF absorption across all 5 UAV specs.
		record FarCheck(String specId, double farDist, double maxRange, float expectedMin, float expectedMax) {}
		FarCheck[] checks = {
			new FarCheck(UavAssetRegistry.ID_SHAHED_136, 850.0, 1000.0, 0.12f, 0.18f),
			new FarCheck(UavAssetRegistry.ID_FPV_QUAD_10, 230.0, 260.0, 0.15f, 0.22f),
			new FarCheck(UavAssetRegistry.ID_LANCET_3, 450.0, 520.0, 0.17f, 0.24f),
			new FarCheck(UavAssetRegistry.ID_RQ20_PUMA, 320.0, 360.0, 0.19f, 0.25f),
			new FarCheck(UavAssetRegistry.ID_MAVIC_3T, 160.0, 180.0, 0.19f, 0.25f)
		};
		for (FarCheck c : checks) {
			AcousticPropagationResult near = UavAcousticPhysics.computeSample(
				c.specId(), 5.0, c.maxRange(), 5.0, 0.0, 0.0, 0.0f, 0.0f, 20.0, 0, false, 11, 2.0
			);
			AcousticPropagationResult far = UavAcousticPhysics.computeSample(
				c.specId(), c.farDist(), c.maxRange(), c.farDist(), 0.0, 0.0, 0.0f, 0.0f, 20.0, 0, false, 11, 2.0
			);
			assertTrue(near.lowPassGainHf() >= 0.94f, c.specId() + " near gainHf should be ~1.0, was " + near.lowPassGainHf());
			assertTrue(
				far.lowPassGainHf() >= c.expectedMin() && far.lowPassGainHf() <= c.expectedMax(),
				c.specId() + " far gainHf out of expected range: " + far.lowPassGainHf()
			);
			assertTrue(far.lowPassGainHf() < near.lowPassGainHf());
		}

		// 3D Voxel / terrain occlusion (2 solid blocks & 6 solid blocks).
		AcousticPropagationResult open = UavAcousticPhysics.computeSample(
			UavAssetRegistry.ID_FPV_QUAD_10, 25.0, 260.0, 25.0, 0.0, 0.0, 0.0f, 0.0f, 20.0, 0, false, 5, 1.0
		);
		AcousticPropagationResult wall2 = UavAcousticPhysics.computeSample(
			UavAssetRegistry.ID_FPV_QUAD_10, 25.0, 260.0, 25.0, 0.0, 0.0, 0.0f, 0.0f, 20.0, 2, false, 5, 1.0
		);
		AcousticPropagationResult hill6 = UavAcousticPhysics.computeSample(
			UavAssetRegistry.ID_FPV_QUAD_10, 25.0, 260.0, 25.0, 0.0, 0.0, 0.0f, 0.0f, 20.0, 6, false, 5, 1.0
		);
		assertTrue(
			wall2.physicalGain() <= 0.55f * open.physicalGain(),
			"2 solid blocks must attenuate volume to <= 0.55x: ratio=" + (wall2.physicalGain() / open.physicalGain())
		);
		assertTrue(
			wall2.lowPassGainHf() <= 0.32f,
			"2 solid blocks must drop lowPassGainHf <= 0.32f, was " + wall2.lowPassGainHf()
		);
		assertTrue(
			hill6.lowPassGainHf() <= 0.15f && hill6.lowPassGainHf() >= 0.08f,
			"6 solid blocks must drop lowPassGainHf to [0.08, 0.15], was " + hill6.lowPassGainHf()
		);
		assertTrue(hill6.physicalGain() < wall2.physicalGain());

		// Enclosed armored cabin LPF + volume attenuation.
		AcousticPropagationResult cabin = UavAcousticPhysics.computeSample(
			UavAssetRegistry.ID_SHAHED_136, 40.0, 1000.0, 40.0, 0.0, 0.0, 0.0f, 0.0f, 30.0, 0, true, 9, 1.0
		);
		AcousticPropagationResult exterior = UavAcousticPhysics.computeSample(
			UavAssetRegistry.ID_SHAHED_136, 40.0, 1000.0, 40.0, 0.0, 0.0, 0.0f, 0.0f, 30.0, 0, false, 9, 1.0
		);
		assertTrue(cabin.lowPassGainHf() <= 0.38f, "enclosed cabin gainHf must be <= 0.38f, was " + cabin.lowPassGainHf());
		assertEquals(0.35f, cabin.physicalGain() / exterior.physicalGain(), 0.01f, "enclosed cabin volume factor must be 0.35x");
	}

	@Test
	void directivityGroundReflectionAndWindScintillationBehavePhysically() {
		// 1) Multirotor downward wash: louder below rotor plane (dyToListener < 0) than directly above (dyToListener > 0).
		for (String rotorSpec : new String[] {UavAssetRegistry.ID_FPV_QUAD_10, UavAssetRegistry.ID_MAVIC_3T}) {
			double maxRange = ALL_UAV_MAX_RANGES.get(rotorSpec);
			AcousticPropagationResult below = UavAcousticPhysics.computeSample(
				rotorSpec, 30.0, maxRange, 0.0, -30.0, 0.0, 0.0f, 0.0f, 30.0, 0, false, 3, 1.0
			);
			AcousticPropagationResult side = UavAcousticPhysics.computeSample(
				rotorSpec, 30.0, maxRange, 30.0, 0.0, 0.0, 0.0f, 0.0f, 30.0, 0, false, 3, 1.0
			);
			AcousticPropagationResult above = UavAcousticPhysics.computeSample(
				rotorSpec, 30.0, maxRange, 0.0, 30.0, 0.0, 0.0f, 0.0f, 30.0, 0, false, 3, 1.0
			);
			assertTrue(below.physicalGain() > side.physicalGain(), rotorSpec + " must be louder directly below than side");
			assertTrue(side.physicalGain() > above.physicalGain(), rotorSpec + " must be louder at side than directly above");
			assertTrue(below.physicalGain() / above.physicalGain() > 1.30f, rotorSpec + " below/above ratio should exceed 1.3x");
		}

		// 2) Pusher fixed-wings: forward nose (-Z at yaw=0, pitch=0) quieter than broadside and aft (+Z).
		for (String fwSpec : new String[] {
			UavAssetRegistry.ID_SHAHED_136, UavAssetRegistry.ID_LANCET_3, UavAssetRegistry.ID_RQ20_PUMA
		}) {
			double maxRange = ALL_UAV_MAX_RANGES.get(fwSpec);
			AcousticPropagationResult headOn = UavAcousticPhysics.computeSample(
				fwSpec, 60.0, maxRange, 0.0, 0.0, -60.0, 0.0f, 0.0f, 40.0, 0, false, 4, 2.0
			);
			AcousticPropagationResult broadside = UavAcousticPhysics.computeSample(
				fwSpec, 60.0, maxRange, 60.0, 0.0, 0.0, 0.0f, 0.0f, 40.0, 0, false, 4, 2.0
			);
			AcousticPropagationResult aft = UavAcousticPhysics.computeSample(
				fwSpec, 60.0, maxRange, 0.0, 0.0, 60.0, 0.0f, 0.0f, 40.0, 0, false, 4, 2.0
			);
			assertTrue(aft.physicalGain() > broadside.physicalGain(), fwSpec + " aft exhaust must be louder than broadside");
			assertTrue(broadside.physicalGain() > headOn.physicalGain(), fwSpec + " broadside must be louder than head-on nose");
		}

		// 3) Low-AGL (< 8 m) ground reflection warmth boost.
		AcousticPropagationResult lowAgl = UavAcousticPhysics.computeSample(
			UavAssetRegistry.ID_FPV_QUAD_10, 30.0, 260.0, 30.0, 0.0, 0.0, 0.0f, 0.0f, 1.5, 0, false, 2, 1.0
		);
		AcousticPropagationResult highAgl = UavAcousticPhysics.computeSample(
			UavAssetRegistry.ID_FPV_QUAD_10, 30.0, 260.0, 30.0, 0.0, 0.0, 0.0f, 0.0f, 20.0, 0, false, 2, 1.0
		);
		float aglRatio = lowAgl.physicalGain() / highAgl.physicalGain();
		assertTrue(aglRatio > 1.05f && aglRatio <= 1.13f, "low-AGL boost should be +5%..+12%, was " + aglRatio);

		// 4) Distant atmospheric wind scintillation: inactive at <= 35 m, organic & strictly bounded >= 0.78x at > 35 m.
		AcousticPropagationResult closeT0 = UavAcousticPhysics.computeSample(
			UavAssetRegistry.ID_SHAHED_136, 30.0, 1000.0, 30.0, 0.0, 0.0, 0.0f, 0.0f, 40.0, 0, false, 99, 0.0
		);
		AcousticPropagationResult closeT1 = UavAcousticPhysics.computeSample(
			UavAssetRegistry.ID_SHAHED_136, 30.0, 1000.0, 30.0, 0.0, 0.0, 0.0f, 0.0f, 40.0, 0, false, 99, 2.7
		);
		assertEquals(closeT0.physicalGain(), closeT1.physicalGain(), 1e-6f, "wind scintillation must not waver at <= 35 m");

		float minGain = Float.POSITIVE_INFINITY;
		float maxGain = Float.NEGATIVE_INFINITY;
		for (int i = 0; i < 200; i++) {
			double t = i * 0.1;
			AcousticPropagationResult r = UavAcousticPhysics.computeSample(
				UavAssetRegistry.ID_SHAHED_136, 250.0, 1000.0, 250.0, 0.0, 0.0, 0.0f, 0.0f, 50.0, 0, false, 99, t
			);
			assertTrue(Float.isFinite(r.physicalGain()) && r.physicalGain() > 0.0f);
			minGain = Math.min(minGain, r.physicalGain());
			maxGain = Math.max(maxGain, r.physicalGain());
		}
		float meanGain = 0.5f * (minGain + maxGain);
		assertTrue(maxGain > minGain * 1.12f, "distant wind scintillation must produce clear organic modulation");
		assertTrue(minGain >= 0.78f * meanGain, "wind scintillation must stay strictly bounded >= 0.78x");
	}

	@Test
	void retardedLoopSoundSmoothlyTracksLowPassGainHfWithinBounds() {
		// Default 8-arg constructor starts at un-muffled 1.0f.
		RetardedLoopSound loop = new RetardedLoopSound(
			Sector0AudioEngine.UAV_FPV_SCREAM_LOOP, SoundSource.PLAYERS, 10.0, 70.0, 20.0, 0.5f, 1.0f, false
		);
		assertEquals(1.0f, loop.lowPassGainHf(), 1e-6f);
		assertEquals(1.0f, loop.targetLowPassGainHf(), 1e-6f);

		// Target clamps below minimum to 0.08f and interpolates smoothly (LOWPASS_LERP = 0.30f).
		loop.updateTarget(10.0, 70.0, 20.0, 0.5f, 1.0f, 0.01f);
		assertEquals(0.08f, loop.targetLowPassGainHf(), 1e-6f);
		float prev = loop.lowPassGainHf();
		for (int i = 0; i < 12; i++) {
			loop.tick();
			float cur = loop.lowPassGainHf();
			assertTrue(cur < prev, "lowPassGainHf must smoothly decrease toward target on tick " + i);
			assertTrue(cur >= 0.08f && cur <= 1.0f);
			prev = cur;
		}
		assertTrue(loop.lowPassGainHf() < 0.12f, "lowPassGainHf should converge near 0.08f after 12 ticks");

		// Upper bound clamping & NaN safety.
		loop.updateTarget(10.0, 70.0, 20.0, 0.5f, 1.0f, 2.5f);
		assertEquals(1.0f, loop.targetLowPassGainHf(), 1e-6f);
		loop.updateTarget(10.0, 70.0, 20.0, 0.5f, 1.0f, Float.NaN);
		assertEquals(1.0f, loop.targetLowPassGainHf(), 1e-6f);

		// 9-arg constructor initializes lowPassGainHf directly (avoiding brief un-muffled chirp on start).
		RetardedLoopSound muffled = new RetardedLoopSound(
			Sector0AudioEngine.UAV_SHAHED_ENGINE_LOOP, SoundSource.PLAYERS, 100.0, 90.0, 100.0, 0.3f, 1.0f, false, 0.22f
		);
		assertEquals(0.22f, muffled.lowPassGainHf(), 1e-6f);
		assertEquals(0.22f, muffled.targetLowPassGainHf(), 1e-6f);
	}

	@Test
	void acousticOcclusionRaymarchDetectsNearWallAndCapsThickTerrainAtEight() {
		// Clear air returns 0.
		assertEquals(
			0,
			Sector0AudioEngine.countAcousticOcclusionBlocks((x, y, z) -> false, 0.5, 65.5, 0.5, 400.5, 120.5, 0.5)
		);

		// 1-block concrete wall 3 m away from listener even when drone is 500 m distant must still be caught!
		int nearWallHits = Sector0AudioEngine.countAcousticOcclusionBlocks(
			(x, y, z) -> x == 3, 0.5, 65.5, 0.5, 500.5, 65.5, 0.5
		);
		assertTrue(nearWallHits >= 1, "near 1-block wall at x=3 must be detected even at 500 m range, got " + nearWallHits);

		// Solid blocks strictly inside endpoint 0.8 m margins are ignored.
		int endpointOnly = Sector0AudioEngine.countAcousticOcclusionBlocks(
			(x, y, z) -> x == 0 || x == 20, 0.5, 65.5, 0.5, 20.5, 65.5, 0.5
		);
		assertEquals(0, endpointOnly, "blocks within 0.8 m of endpoints must be skipped");

		// Thick mountain/hill caps cleanly at 8 distinct solid blocks.
		int mountainHits = Sector0AudioEngine.countAcousticOcclusionBlocks(
			(x, y, z) -> x >= 5 && x <= 40, 0.5, 65.5, 0.5, 100.5, 65.5, 0.5
		);
		assertEquals(8, mountainHits, "thick terrain occlusion must cap cleanly at 8 blocks");
	}
}
