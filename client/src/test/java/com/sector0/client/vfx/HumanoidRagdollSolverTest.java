package com.sector0.client.vfx;

import static org.junit.jupiter.api.Assertions.*;

import com.sector0.client.medical.ui.MedicalDeathOverlay;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.CorpsePostMortemUpdate;
import com.sector0.client.protocol.Sector0Messages.CorpseRagdoll;
import com.sector0.client.protocol.Sector0Messages.DismembermentKind;
import com.sector0.client.protocol.Sector0Messages.MedicalRespawnRequest;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.vfx.HumanoidRagdollSolver.HeadCameraSample;
import com.sector0.client.vfx.HumanoidRagdollSolver.LimpCameraOffset;
import java.util.ArrayList;
import java.util.List;
import java.util.OptionalDouble;
import org.junit.jupiter.api.Test;

final class HumanoidRagdollSolverTest {
	private static final SolidBlockQuery FLAT_FLOOR = new SolidBlockQuery() {
		@Override
		public boolean isSolid(int x, int y, int z) {
			return y < 0;
		}

		@Override
		public OptionalDouble surfaceHeightBelow(double x, double y, double z, double maxDrop) {
			return (y >= 0.0 && y - 0.0 <= maxDrop) ? OptionalDouble.of(0.0) : OptionalDouble.empty();
		}
	};

	@Test
	void playerKnockdownHeadCameraRollClampedAndRecoversToStanding() {
		HumanoidRagdollSolver solver = new HumanoidRagdollSolver();
		int playerId = 42;

		// Trigger KnockedDown with strong lateral impulse [8, 2, 0].
		solver.syncLivePlayerPosture(
			playerId, 0.0, 0.0, 0.0, 0.0f,
			HumanoidRagdollSolver.POSTURE_KNOCKED_DOWN,
			new float[] {8.0f, 2.0f, 0.0f},
			null, false
		);
		assertTrue(solver.isPlayerInRagdoll(playerId));

		for (int i = 0; i < 30; i++) {
			solver.step(0.05f, FLAT_FLOOR, List.of());
			HeadCameraSample sample = solver.sampleHeadCamera(playerId, 1.0f).orElseThrow();
			assertTrue(Double.isFinite(sample.x()) && Double.isFinite(sample.y()) && Double.isFinite(sample.z()));
			assertTrue(Float.isFinite(sample.yawDeg()) && Float.isFinite(sample.pitchDeg()) && Float.isFinite(sample.rollDeg()));
			assertTrue(
				Math.abs(sample.rollDeg()) <= HumanoidRagdollSolver.MAX_HEAD_CAMERA_ROLL_DEG + 1e-4f,
				"head camera roll exceeded +-55 deg: " + sample.rollDeg()
			);
		}

		// Transition to GettingUp then back to Normal.
		solver.syncLivePlayerPosture(
			playerId, 2.0, 0.0, 0.0, 0.0f,
			HumanoidRagdollSolver.POSTURE_GETTING_UP,
			new float[] {0.0f, 0.0f, 0.0f},
			null, false
		);
		solver.step(0.25f, FLAT_FLOOR, List.of());
		assertTrue(solver.sampleHeadCamera(playerId, 1.0f).isPresent());

		solver.syncLivePlayerPosture(
			playerId, 2.0, 0.0, 0.0, 0.0f,
			HumanoidRagdollSolver.POSTURE_NORMAL,
			new float[] {0.0f, 0.0f, 0.0f},
			null, false
		);
		assertFalse(solver.isPlayerInRagdoll(playerId));
		assertTrue(solver.sampleHeadCamera(playerId, 1.0f).isEmpty());
	}

	@Test
	void postmortemCorpseUpdateCrushesExpiredSafeAndIsolatesLivePlayer() {
		HumanoidRagdollSolver solver = new HumanoidRagdollSolver();
		int playerId = 7;

		// 1) Player dies -> spawns intact corpse ragdoll + binds corpseId=101.
		solver.spawnCorpse(
			new CorpseRagdoll(playerId, new double[] {10.0, 0.0, -5.0}, new float[] {1.0f, 0.5f, 0.0f}, DismembermentKind.INTACT_RAGDOLL, java.util.Optional.empty(), true),
			null, false
		);
		solver.applyPostMortemUpdate(new CorpsePostMortemUpdate(
			101, playerId, NpcPosture.DEAD_INTACT, 0, new float[] {1.0f, 0.5f, 0.0f}, 1
		));
		assertEquals(1, solver.activeCorpseCount());

		// 2) Player respawns alive (live posture Normal), THEN tank runs over old corpseId=101!
		solver.syncLivePlayerPosture(
			playerId, 0.0, 0.0, 2.0, 0.0f,
			HumanoidRagdollSolver.POSTURE_NORMAL,
			new float[] {0.0f, 0.0f, 0.0f},
			null, false
		);
		boolean applied = solver.applyPostMortemUpdate(new CorpsePostMortemUpdate(
			101, playerId, NpcPosture.DEAD_CRUSHED, 0x01, new float[] {0.0f, 0.2f, -1.5f}, 2
		));
		assertTrue(applied, "matching corpseId=101 must crush cleanly");
		assertEquals(NpcPosture.DEAD_CRUSHED, solver.corpsePosture(101).orElseThrow());
		assertFalse(solver.isPlayerInRagdoll(playerId), "live respawned player must remain completely untouched");

		// 3) Unknown / expired corpseId is a safe no-op!
		assertFalse(solver.applyPostMortemUpdate(new CorpsePostMortemUpdate(
			9999, playerId, NpcPosture.DEAD_CRUSHED, 0x01, new float[] {0.0f, 0.0f, 0.0f}, 1
		)));
	}

	@Test
	void limpCameraOffsetAsymmetricSingleLegVsSymmetricBothLegs() {
		// Single left leg injured: stride phase pi/2 (injured half-cycle) dips ~-0.14 m, roll ~3.8 deg, pitch ~+2.4 deg;
		// healthy half-cycle (3*pi/2) stays near 0.
		LimpCameraOffset injuredHalf = HumanoidRagdollSolver.computeLimpCameraOffset(1, 0.25f, false);
		LimpCameraOffset healthyHalf = HumanoidRagdollSolver.computeLimpCameraOffset(1, 0.75f, false);
		assertEquals(-0.14f, injuredHalf.eyeDyM(), 0.01f);
		assertEquals(3.8f, Math.abs(injuredHalf.rollDeg()), 0.2f);
		assertEquals(2.4f, injuredHalf.pitchDeg(), 0.2f);
		assertTrue(Math.abs(healthyHalf.eyeDyM()) < 0.02f, "healthy half-stride should not dip: " + healthyHalf);
		assertTrue(Math.abs(healthyHalf.rollDeg()) < 0.2f);

		// Both legs injured: BOTH half-cycles dip ~-0.18 m with alternating roll +-4.5 deg!
		LimpCameraOffset bothA = HumanoidRagdollSolver.computeLimpCameraOffset(3, 0.25f, false);
		LimpCameraOffset bothB = HumanoidRagdollSolver.computeLimpCameraOffset(3, 0.75f, false);
		assertEquals(-0.18f, bothA.eyeDyM(), 0.01f);
		assertEquals(-0.18f, bothB.eyeDyM(), 0.01f);
		assertEquals(4.5f, Math.abs(bothA.rollDeg()), 0.2f);
		assertEquals(4.5f, Math.abs(bothB.rollDeg()), 0.2f);
		assertTrue(bothA.rollDeg() * bothB.rollDeg() < 0.0f, "both-legs roll must alternate left/right");

		// Strong painkiller suppresses mechanical limp roll/dip.
		LimpCameraOffset suppressed = HumanoidRagdollSolver.computeLimpCameraOffset(1, 0.25f, true);
		assertEquals(0.0f, suppressed.eyeDyM(), 1e-4f);
		assertEquals(0.0f, suppressed.rollDeg(), 1e-4f);
	}

	@Test
	void deathOverlayEnablesRespawnButtonOnlyAfter3Seconds() {
		List<ClientMessage> sent = new ArrayList<>();
		assertFalse(MedicalDeathOverlay.isRespawnEnabled(2.5f));
		assertFalse(MedicalDeathOverlay.tryTriggerRespawn(2.5f, sent::add));
		assertTrue(sent.isEmpty());

		assertTrue(MedicalDeathOverlay.isRespawnEnabled(3.0f));
		assertTrue(MedicalDeathOverlay.tryTriggerRespawn(3.0f, sent::add));
		assertEquals(1, sent.size());
		assertInstanceOf(MedicalRespawnRequest.class, sent.getFirst());
	}
}
