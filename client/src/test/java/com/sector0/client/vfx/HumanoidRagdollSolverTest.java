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
import com.sector0.client.vfx.HumanoidRagdollSolver.CorpseEntry;
import com.sector0.client.vfx.HumanoidRagdollSolver.HeadCameraSample;
import com.sector0.client.vfx.HumanoidRagdollSolver.LimpCameraOffset;
import com.sector0.client.vfx.HumanoidRagdollSolver.PbdSkeleton;
import com.sector0.client.vfx.RagdollNpcManager.RenderBox;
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
		// Single left leg injured: stride phase pi/2 dips ~-0.075 m, roll ~2.2 deg, pitch ~+1.35 deg;
		// healthy half-cycle (3*pi/2) stays near 0.
		LimpCameraOffset injuredHalf = HumanoidRagdollSolver.computeLimpCameraOffset(1, 0.25f, false);
		LimpCameraOffset healthyHalf = HumanoidRagdollSolver.computeLimpCameraOffset(1, 0.75f, false);
		assertEquals(-0.075f, injuredHalf.eyeDyM(), 0.01f);
		assertEquals(2.2f, Math.abs(injuredHalf.rollDeg()), 0.2f);
		assertEquals(1.35f, injuredHalf.pitchDeg(), 0.2f);
		assertTrue(Math.abs(healthyHalf.eyeDyM()) < 0.02f, "healthy half-stride should not dip: " + healthyHalf);
		assertTrue(Math.abs(healthyHalf.rollDeg()) < 0.2f);

		// Both legs injured: BOTH half-cycles dip ~-0.10 m with alternating roll +-2.6 deg!
		LimpCameraOffset bothA = HumanoidRagdollSolver.computeLimpCameraOffset(3, 0.25f, false);
		LimpCameraOffset bothB = HumanoidRagdollSolver.computeLimpCameraOffset(3, 0.75f, false);
		assertEquals(-0.10f, bothA.eyeDyM(), 0.01f);
		assertEquals(-0.10f, bothB.eyeDyM(), 0.01f);
		assertEquals(2.6f, Math.abs(bothA.rollDeg()), 0.2f);
		assertEquals(2.6f, Math.abs(bothB.rollDeg()), 0.2f);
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

	@Test
	void pbdSkeletonDropFromHeightNeverBouncesAndSettlesFlat() {
		PbdSkeleton skel = new PbdSkeleton();
		skel.initStanding(0.0, 1.5, 0.0, 0.0f);

		boolean[] contacted = new boolean[HumanoidRagdollSolver.NODE_COUNT];
		float maxPositiveVyAfterContact = 0.0f;
		for (int tick = 0; tick < 120; tick++) {
			skel.step(0.05f, FLAT_FLOOR, List.of());
			for (int i = 0; i < HumanoidRagdollSolver.NODE_COUNT; i++) {
				assertTrue(Double.isFinite(skel.x[i]) && Double.isFinite(skel.y[i]) && Double.isFinite(skel.z[i]));
				assertTrue(skel.y[i] >= 0.0, "node " + i + " tunneled below floor: " + skel.y[i]);
				if (skel.y[i] <= 0.28) {
					contacted[i] = true;
				}
				if (contacted[i] && skel.vy[i] > maxPositiveVyAfterContact) {
					maxPositiveVyAfterContact = skel.vy[i];
				}
			}
		}

		assertTrue(
			maxPositiveVyAfterContact <= 0.05f,
			"dead ragdoll must never bounce upward after ground contact, max vy=" + maxPositiveVyAfterContact
		);
		assertTrue(skel.y[HumanoidRagdollSolver.N_PELVIS] < 0.35, "pelvis must settle flat on floor: " + skel.y[HumanoidRagdollSolver.N_PELVIS]);
		assertTrue(skel.y[HumanoidRagdollSolver.N_CHEST] < 0.35, "chest must settle flat on floor: " + skel.y[HumanoidRagdollSolver.N_CHEST]);
		assertTrue(skel.y[HumanoidRagdollSolver.N_HEAD] < 0.42, "head must settle flat on floor: " + skel.y[HumanoidRagdollSolver.N_HEAD]);
		assertTrue(skel.resting, "collapsed skeleton must enter resting state after 120 ticks");

		// Limbs must obey anatomical limits and never fold onto torso or stack on top of each other.
		assertTrue(nodeDist(skel, HumanoidRagdollSolver.N_CHEST, HumanoidRagdollSolver.N_LFOOT) >= 0.98,
			"left leg must not fold back onto chest");
		assertTrue(nodeDist(skel, HumanoidRagdollSolver.N_CHEST, HumanoidRagdollSolver.N_RFOOT) >= 0.98,
			"right leg must not fold back onto chest");
		assertTrue(nodeDist(skel, HumanoidRagdollSolver.N_LFOOT, HumanoidRagdollSolver.N_RFOOT) >= 0.27,
			"left and right legs must remain separated instead of stacking");
		assertTrue(nodeDist(skel, HumanoidRagdollSolver.N_LHAND, HumanoidRagdollSolver.N_RHAND) >= 0.48,
			"left and right arms must remain separated instead of crossing");
		assertTrue(nodeDist(skel, HumanoidRagdollSolver.N_HEAD, HumanoidRagdollSolver.N_LHAND) >= 0.45
			&& nodeDist(skel, HumanoidRagdollSolver.N_HEAD, HumanoidRagdollSolver.N_RHAND) >= 0.45,
			"arms must not fold into the head");
	}

	private static double nodeDist(PbdSkeleton skel, int a, int b) {
		double dx = skel.x[b] - skel.x[a];
		double dy = skel.y[b] - skel.y[a];
		double dz = skel.z[b] - skel.z[a];
		return Math.sqrt(dx * dx + dy * dy + dz * dz);
	}

	@Test
	void shootingSettledCorpseStampsBloodMarkAndTwitchesPhysically() {
		HumanoidRagdollSolver solver = new HumanoidRagdollSolver();
		solver.spawnCorpse(
			new CorpseRagdoll(
				55,
				new double[] {3.0, 0.0, -2.0},
				new float[] {0.0f, 0.0f, 0.0f},
				DismembermentKind.INTACT_RAGDOLL,
				java.util.Optional.empty(),
				false
			),
			null,
			false
		);
		solver.applyPostMortemUpdate(new CorpsePostMortemUpdate(
			505, 55, NpcPosture.DEAD_INTACT, 0, new float[] {0.0f, 0.0f, 0.0f}, 1
		));

		for (int i = 0; i < 120; i++) {
			solver.step(0.05f, FLAT_FLOOR, List.of());
		}
		CorpseEntry corpse = solver.activeCorpses().getFirst();
		assertTrue(corpse.isResting(), "corpse with zero impulse must topple and settle to rest");

		List<RenderBox> beforeBoxes = new ArrayList<>();
		solver.collectRenderBoxes(1.0f, beforeBoxes);

		double tx = 0.5 * (corpse.skeleton.x[HumanoidRagdollSolver.N_PELVIS] + corpse.skeleton.x[HumanoidRagdollSolver.N_CHEST]);
		double ty = 0.5 * (corpse.skeleton.y[HumanoidRagdollSolver.N_PELVIS] + corpse.skeleton.y[HumanoidRagdollSolver.N_CHEST]);
		double tz = 0.5 * (corpse.skeleton.z[HumanoidRagdollSolver.N_PELVIS] + corpse.skeleton.z[HumanoidRagdollSolver.N_CHEST]);

		boolean hit = solver.recordFleshBulletImpact(tx, ty + 0.12, tz, 0.0f, 1.0f, 0.0f, false);
		assertTrue(hit, "flesh bullet impact on settled corpse must be claimed");
		assertEquals(1, corpse.bloodMarks().size(), "shot corpse must record persistent CorpseBloodMark");
		assertFalse(corpse.skeleton.resting, "shot corpse must wake from resting to twitch");

		double chestSpeed = Math.hypot(
			corpse.skeleton.vx[HumanoidRagdollSolver.N_CHEST],
			corpse.skeleton.vz[HumanoidRagdollSolver.N_CHEST]
		);
		assertTrue(chestSpeed > 0.35, "shot corpse must receive crisp horizontal twitch velocity, got " + chestSpeed);

		List<RenderBox> afterBoxes = new ArrayList<>();
		solver.collectRenderBoxes(1.0f, afterBoxes);
		assertTrue(afterBoxes.size() >= beforeBoxes.size() + 3, "CorpseBloodMark must emit layered crimson RenderBoxes");

		// Re-settle, then verify server post-mortem twitch update with newlyDestroyed==0 wakes corpse without gibs.
		for (int i = 0; i < 80; i++) {
			solver.step(0.05f, FLAT_FLOOR, List.of());
		}
		assertTrue(corpse.isResting(), "twitched corpse must settle back to rest without bouncing");
		int gibsBefore = corpse.gibCount();
		assertTrue(solver.applyPostMortemUpdate(new CorpsePostMortemUpdate(
			505, 55, NpcPosture.DEAD_INTACT, 0, new float[] {2.0f, 0.0f, -1.2f}, 2
		)));
		assertFalse(corpse.skeleton.resting, "post-mortem impulse update must wake corpse even with newlyDestroyed==0");
		assertEquals(gibsBefore, corpse.gibCount(), "intact post-mortem twitch must not burst gibs");
	}
}
