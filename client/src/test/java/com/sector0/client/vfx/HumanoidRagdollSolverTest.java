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
	@Test
	void newerBodyPositionMovesOnlyTheBoundBodyWithoutRestartingIt() {
		HumanoidRagdollSolver solver = new HumanoidRagdollSolver();
		java.util.function.BiFunction<Integer, Double, CorpseRagdoll> frame = (age, x) ->
			new CorpseRagdoll(7, new double[]{x, 0, -5}, new float[3],
				DismembermentKind.INTACT_RAGDOLL, java.util.Optional.empty(), true,
				java.util.Optional.of(new com.sector0.client.protocol.Sector0Messages.CorpseBinding(101, age, 1, 0f, false, 0)));
		solver.spawnCorpse(frame.apply(0, 10.0), null, false);
		CorpseEntry original = solver.activeCorpses().getFirst();
		double x = original.skeleton.x[0];
		assertTrue(solver.spawnCorpse(frame.apply(100, 10.4), null, false).isEmpty());
		solver.spawnCorpse(frame.apply(50, 10.2), null, false);
		assertEquals(1, solver.activeCorpseCount());
		assertSame(original, solver.activeCorpses().getFirst());
		assertEquals(x + 0.4, original.skeleton.x[0], 1e-6);
		assertEquals(0f, original.ageSeconds);
	}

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

		// Transition to GettingUp then verify smooth continuous rise (kneel -> crouch -> stand) without 1-frame teleport!
		HeadCameraSample downedHead = solver.sampleHeadCamera(playerId, 1.0f).orElseThrow();
		solver.syncLivePlayerPosture(
			playerId, 2.0, 0.0, 0.0, 0.0f,
			HumanoidRagdollSolver.POSTURE_GETTING_UP,
			new float[] {0.0f, 0.0f, 0.0f},
			null, false
		);
		double prevHeadY = downedHead.y();
		double maxStepY = 0.0;
		for (int i = 0; i < 22; i++) {
			solver.step(0.05f, FLAT_FLOOR, List.of());
			HeadCameraSample s = solver.sampleHeadCamera(playerId, 1.0f).orElseThrow();
			assertTrue(Double.isFinite(s.y()));
			maxStepY = Math.max(maxStepY, Math.abs(s.y() - prevHeadY));
			prevHeadY = s.y();
		}
		assertEquals(1.62, prevHeadY, 0.06, "GettingUp must smoothly reach exact 1.62 m standing eye height, got " + prevHeadY);
		HeadCameraSample finalHead = solver.sampleHeadCamera(playerId, 1.0f).orElseThrow();
		assertEquals(2.0, finalHead.x(), 0.08, "GettingUp must smoothly converge horizontally to authoritative player XZ");
		assertTrue(maxStepY < 0.25, "GettingUp must rise continuously with zero 1-frame teleport, maxStepY=" + maxStepY);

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

		// While still dead, per-tick clearLivePlayer keeps the death ragdoll head camera attached.
		solver.clearLivePlayer(playerId);
		assertTrue(
			solver.sampleHeadCamera(playerId, 1.0f, true).isPresent(),
			"dead tick clearLivePlayer must keep head camera attached to active death corpse"
		);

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
		assertTrue(
			solver.sampleHeadCamera(playerId, 1.0f).isEmpty(),
			"respawned live player camera must immediately detach from their old 60s corpse"
		);

		// 3) Dying a 2nd time within 60 s attaches cleanly to the 2nd corpse (ignoring detached 1st corpse).
		solver.spawnCorpse(
			new CorpseRagdoll(playerId, new double[] {40.0, 0.0, 20.0}, new float[] {0.0f, 0.2f, 0.0f}, DismembermentKind.INTACT_RAGDOLL, java.util.Optional.empty(), true),
			null, false
		);
		solver.applyPostMortemUpdate(new CorpsePostMortemUpdate(
			102, playerId, NpcPosture.DEAD_INTACT, 0, new float[] {0.0f, 0.2f, 0.0f}, 1
		));
		solver.clearLivePlayer(playerId);
		var secondCam = solver.sampleHeadCamera(playerId, 1.0f, true).orElseThrow();
		assertTrue(secondCam.x() > 35.0, "2nd death must attach camera to 2nd corpse at x~40, got x=" + secondCam.x());

		// 4) Unknown / expired corpseId is a safe no-op!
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
	void deathOverlayEnablesRespawnButtonImmediately() {
		List<ClientMessage> sent = new ArrayList<>();
		assertTrue(MedicalDeathOverlay.isRespawnEnabled(0.0f));
		assertEquals(0.0f, MedicalDeathOverlay.remainingCountdownS(0.0f), 1e-4f);
		assertTrue(MedicalDeathOverlay.tryTriggerRespawn(0.0f, sent::add));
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

	@Test
	void pbdSkeletonBlocksWallPenetrationAndNeverTeleportsOntoWallRoof() {
		assertArrayEquals(
			new float[] {0.16f, 0.17f, 0.24f, 0.13f, 0.13f, 0.14f, 0.14f},
			HumanoidRagdollSolver.NODE_CLEARANCE,
			1e-6f
		);

		// 1) Tall vertical wall (bx >= 2, by in [0..4]) above flat floor (by <= -1, floor at y=0.0).
		SolidBlockQuery tallWall = (bx, by, bz) -> by <= -1 || (bx >= 2 && by >= 0 && by <= 4);
		PbdSkeleton skel = new PbdSkeleton();
		skel.initStanding(0.5, 0.0, 0.0, 0.0f);
		for (int i = 0; i < HumanoidRagdollSolver.NODE_COUNT; i++) {
			skel.vx[i] = 14.0f;
			skel.vy[i] = 0.0f;
			skel.vz[i] = 0.0f;
		}

		for (int tick = 0; tick < 80; tick++) {
			skel.step(0.05f, tallWall, List.of());
			for (int i = 0; i < HumanoidRagdollSolver.NODE_COUNT; i++) {
				assertTrue(Double.isFinite(skel.x[i]) && Double.isFinite(skel.y[i]) && Double.isFinite(skel.z[i]),
					"node " + i + " became non-finite at tick " + tick);
				assertTrue(
					skel.x[i] <= 2.0 - HumanoidRagdollSolver.NODE_CLEARANCE[i] + 0.025,
					"node " + i + " penetrated wall at tick " + tick + ": x=" + skel.x[i]
						+ " limit=" + (2.0 - HumanoidRagdollSolver.NODE_CLEARANCE[i] + 0.025)
				);
				assertTrue(
					skel.y[i] < 2.2,
					"node " + i + " teleported upward/onto wall roof at tick " + tick + ": y=" + skel.y[i]
				);
				assertTrue(skel.y[i] >= 0.0, "node " + i + " tunneled below floor at tick " + tick + ": y=" + skel.y[i]);
			}
		}
		assertTrue(skel.resting, "ragdoll slamming into tall wall must settle cleanly on the floor within 80 ticks");
		assertTrue(skel.y[HumanoidRagdollSolver.N_PELVIS] < 0.45, "pelvis must settle on floor beside wall: " + skel.y[HumanoidRagdollSolver.N_PELVIS]);
		assertTrue(skel.y[HumanoidRagdollSolver.N_HEAD] < 0.50, "head must settle on floor beside wall: " + skel.y[HumanoidRagdollSolver.N_HEAD]);

		// 2) 2-block-tall wall (bx >= 2, by in [0..1], roof at y=2.0 right above standing head y~1.88):
		// verifies wall MTV pushout + capped floor probe prevent roof teleportation.
		SolidBlockQuery lowWall = (bx, by, bz) -> by <= -1 || (bx >= 2 && by >= 0 && by <= 1);
		PbdSkeleton lowSkel = new PbdSkeleton();
		lowSkel.initStanding(0.6, 0.0, 0.0, 0.0f);
		for (int i = 0; i < HumanoidRagdollSolver.NODE_COUNT; i++) {
			lowSkel.vx[i] = 14.0f;
			lowSkel.vy[i] = 0.0f;
			lowSkel.vz[i] = 0.0f;
		}
		for (int tick = 0; tick < 80; tick++) {
			lowSkel.step(0.05f, lowWall, List.of());
			for (int i = 0; i < HumanoidRagdollSolver.NODE_COUNT; i++) {
				assertTrue(
					lowSkel.x[i] <= 2.0 - HumanoidRagdollSolver.NODE_CLEARANCE[i] + 0.025,
					"low-wall node " + i + " penetrated wall at tick " + tick + ": x=" + lowSkel.x[i]
				);
				assertTrue(
					lowSkel.y[i] < 2.15,
					"low-wall node " + i + " teleported onto 2m wall roof at tick " + tick + ": y=" + lowSkel.y[i]
				);
			}
		}
		assertTrue(lowSkel.resting, "ragdoll slamming into 2m wall must settle beside wall within 80 ticks");
		assertTrue(lowSkel.y[HumanoidRagdollSolver.N_HEAD] < 0.50, "head must rest on floor, not roof: " + lowSkel.y[HumanoidRagdollSolver.N_HEAD]);
	}

	@Test
	void pbdSkeletonImpactSettlesWithoutGroundJitterOrHandednessFlip() {
		final boolean[] removedFloor = {false};
		final int[] holeCoords = {Integer.MIN_VALUE, Integer.MIN_VALUE};
		SolidBlockQuery mutableFloor = (bx, by, bz) -> {
			if (by >= 0) {
				return false;
			}
			if (removedFloor[0] && by == -1 && bx == holeCoords[0] && bz == holeCoords[1]) {
				return false;
			}
			return true;
		};

		PbdSkeleton skel = new PbdSkeleton();
		skel.initStanding(0.0, 2.5, 0.0, 0.25f);
		skel.applyImpulse(5.5f, 0.0f, 1.8f, 11);

		boolean[] nodeTouchedGround = new boolean[HumanoidRagdollSolver.NODE_COUNT];
		double[] prevY = new double[HumanoidRagdollSolver.NODE_COUNT];
		System.arraycopy(skel.y, 0, prevY, 0, HumanoidRagdollSolver.NODE_COUNT);

		float maxUpwardVyAfterTouch = 0.0f;
		double maxUpwardJumpAfterTouch = 0.0;
		boolean allGrounded = false;
		double prevKe = Double.POSITIVE_INFINITY;
		int latchedHandednessSign = 0;
		int handednessFlips = 0;
		byte firstLatch = 0;
		int latchFlips = 0;
		int restTick = -1;

		for (int tick = 0; tick < 80; tick++) {
			skel.step(0.05f, mutableFloor, List.of());

			if (skel.faceUpLatch != 0) {
				if (firstLatch == 0) {
					firstLatch = skel.faceUpLatch;
				} else if (skel.faceUpLatch != firstLatch) {
					latchFlips++;
				}
			}

			double ke = 0.0;
			boolean everyNodeOnFloor = true;
			for (int i = 0; i < HumanoidRagdollSolver.NODE_COUNT; i++) {
				assertTrue(Double.isFinite(skel.x[i]) && Double.isFinite(skel.y[i]) && Double.isFinite(skel.z[i]));
				assertTrue(Float.isFinite(skel.vx[i]) && Float.isFinite(skel.vy[i]) && Float.isFinite(skel.vz[i]));
				assertTrue(skel.y[i] >= 0.0, "node " + i + " sank below floor: " + skel.y[i]);
				ke += 0.5 * (skel.vx[i] * skel.vx[i] + skel.vy[i] * skel.vy[i] + skel.vz[i] * skel.vz[i]);
				if (skel.y[i] > HumanoidRagdollSolver.NODE_CLEARANCE[i] + 0.025) {
					everyNodeOnFloor = false;
				}
				if (tick > 14 && skel.vy[i] > maxUpwardVyAfterTouch) {
					maxUpwardVyAfterTouch = skel.vy[i];
				}
				if (nodeTouchedGround[i]) {
					double dy = skel.y[i] - prevY[i];
					if (dy > maxUpwardJumpAfterTouch) {
						maxUpwardJumpAfterTouch = dy;
					}
				}
				if (skel.y[i] <= HumanoidRagdollSolver.NODE_CLEARANCE[i] + 0.025) {
					nodeTouchedGround[i] = true;
				}
				prevY[i] = skel.y[i];
			}

			if (allGrounded) {
				assertTrue(
					ke <= prevKe + 0.05,
					"kinetic energy spiked after grounding at tick " + tick + ": prevKe=" + prevKe + " ke=" + ke
				);
			}
			if (everyNodeOnFloor) {
				allGrounded = true;
			}
			prevKe = ke;

			double sx = skel.x[HumanoidRagdollSolver.N_CHEST] - skel.x[HumanoidRagdollSolver.N_PELVIS];
			double sz = skel.z[HumanoidRagdollSolver.N_CHEST] - skel.z[HumanoidRagdollSolver.N_PELVIS];
			double rLen = Math.hypot(sx, sz);
			if (rLen > 0.12) {
				double rx = -sz / rLen;
				double rz = sx / rLen;
				double spanDot = ((skel.x[HumanoidRagdollSolver.N_RHAND] - skel.x[HumanoidRagdollSolver.N_LHAND])
					+ (skel.x[HumanoidRagdollSolver.N_RFOOT] - skel.x[HumanoidRagdollSolver.N_LFOOT])) * rx
					+ ((skel.z[HumanoidRagdollSolver.N_RHAND] - skel.z[HumanoidRagdollSolver.N_LHAND])
					+ (skel.z[HumanoidRagdollSolver.N_RFOOT] - skel.z[HumanoidRagdollSolver.N_LFOOT])) * rz;
				if (Math.abs(spanDot) > 0.05) {
					int sign = spanDot > 0.0 ? 1 : -1;
					if (latchedHandednessSign == 0) {
						latchedHandednessSign = sign;
					} else if (sign != latchedHandednessSign) {
						handednessFlips++;
					}
				}
			}

			if (skel.resting && restTick < 0) {
				restTick = tick;
			}
		}

		assertTrue(
			maxUpwardVyAfterTouch < 0.15f,
			"max upward bounce velocity after ground touch must be < 0.15 m/s, got " + maxUpwardVyAfterTouch
		);
		assertTrue(
			maxUpwardJumpAfterTouch < 0.025,
			"ground jitter upward position spike detected: " + maxUpwardJumpAfterTouch
		);
		assertNotEquals(0, latchedHandednessSign, "skeleton should establish clear horizontal handedness after landing");
		assertEquals(0, handednessFlips, "faceUp handedness must never flip across ticks after drop");
		assertNotEquals((byte) 0, firstLatch, "faceUpLatch must be latched after drop");
		assertEquals(0, latchFlips, "faceUpLatch must remain constant across all ticks after drop");
		assertTrue(skel.resting && restTick >= 0, "ragdoll must reach resting==true within 80 ticks");

		// Remove the floor block strictly under N_LFOOT (distinct from N_PELVIS) and verify clean wake.
		int footBx = (int) Math.floor(skel.x[HumanoidRagdollSolver.N_LFOOT]);
		int footBz = (int) Math.floor(skel.z[HumanoidRagdollSolver.N_LFOOT]);
		int pelvisBx = (int) Math.floor(skel.x[HumanoidRagdollSolver.N_PELVIS]);
		int pelvisBz = (int) Math.floor(skel.z[HumanoidRagdollSolver.N_PELVIS]);
		// Ensure N_LFOOT's block is not also N_PELVIS's block so waking strictly proves multi-node support check.
		if (footBx == pelvisBx && footBz == pelvisBz) {
			// Fallback check: verify removing foot block only when pelvis stays supported; if same voxel, test fails setup.
			fail("test setup expected N_LFOOT and N_PELVIS in distinct floor blocks: foot=("
				+ footBx + "," + footBz + ") pelvis=(" + pelvisBx + "," + pelvisBz + ")");
		}
		holeCoords[0] = footBx;
		holeCoords[1] = footBz;
		removedFloor[0] = true;

		for (int i = 0; i < 6; i++) {
			skel.step(0.05f, mutableFloor, List.of());
		}
		assertFalse(skel.resting, "removing floor block under N_LFOOT must wake resting ragdoll cleanly");
		assertTrue(
			skel.y[HumanoidRagdollSolver.N_LFOOT] < 0.10,
			"N_LFOOT should begin dropping into opened floor hole, y=" + skel.y[HumanoidRagdollSolver.N_LFOOT]
		);
	}
}
