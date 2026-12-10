package com.sector0.client.state;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.BackblastEvent;
import com.sector0.client.protocol.Sector0Messages.BlockDecalBatch;
import com.sector0.client.protocol.Sector0Messages.BlockDecalEntry;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.CorpseRagdoll;
import com.sector0.client.protocol.Sector0Messages.DecalKind;
import com.sector0.client.protocol.Sector0Messages.DismembermentKind;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.IndirectSolution;
import com.sector0.client.protocol.Sector0Messages.LaserSpotBlip;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MapBlip;
import com.sector0.client.protocol.Sector0Messages.MapTileChunk;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.MrsiRoundPlan;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.protocol.Sector0Messages.ProjectileUpdateBatch;
import com.sector0.client.protocol.Sector0Messages.ProjectileUpdateEntry;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcBatch;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcDespawn;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcEntry;
import com.sector0.client.protocol.Sector0Messages.SeatOccupancy;
import com.sector0.client.protocol.Sector0Messages.SeatOccupantEntry;
import com.sector0.client.protocol.Sector0Messages.SmokeCloud;
import com.sector0.client.protocol.Sector0Messages.SpotFeedback;
import com.sector0.client.protocol.Sector0Messages.TacticalMapSnapshot;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.state.ClientWorldState.ActiveProjectile;
import com.sector0.client.state.ClientWorldState.RagdollNpcClientState;
import com.sector0.client.state.VehicleClientEntity.SnapshotBracket;
import com.sector0.client.protocol.Sector0Messages.VehicleDespawn;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.protocol.Sector0Messages.XRayHit;
import com.sector0.client.protocol.Sector0Messages.ZoneHealthEntry;
import java.util.ArrayList;
import java.util.List;
import java.util.Optional;
import java.util.concurrent.atomic.AtomicInteger;
import org.junit.jupiter.api.Test;

class ClientWorldStateTest {

	private static VehicleSpawn spawn(int id) {
		return new VehicleSpawn(
			id,
			"m1a2_sepv3_abrams",
			new double[] {10.0, 64.0, -20.0},
			0.1f, 0.0f, 0.0f, 0.5f, 0.02f, -0.2f, 0.1f
		);
	}

	private static VehicleState state(int id, int tick, double x) {
		return new VehicleState(
			id,
			tick,
			new double[] {x, 64.0, -20.0},
			new float[] {5.0f, 0.0f, 0.0f},
			0.1f, 0.0f, 0.0f, 0.6f, 0.03f, -0.2f, 0.1f,
			(byte) 2,
			1800.0f,
			new float[] {0f, 0f, 0f, 0f, 0f, 0f, 0f},
			new float[] {0f, 0f, 0f, 0f, 0f, 0f, 0f},
			10.0f, 10.0f, 0.0f, 0.0f,
			new float[] {0.2f},
			Optional.of(950.0f),
			0.5f,
			Optional.empty(),
			0, 0, 34, 6, 8, 2, 0b1111, List.of(),
			0, new int[0], new int[0], new int[0], new float[0], 0, 0f, Optional.empty()
		);
	}

	private static MedicalState medical(int entityId) {
		return new MedicalState(
			entityId,
			LifeStateKind.DOWNED,
			30.0f,
			0.35f,
			2.0f,
			List.of(
				new ZoneHealthEntry(BodyZone.HEAD, 35f, 35f, false, false),
				new ZoneHealthEntry(BodyZone.THORAX, 40f, 85f, false, true),
				new ZoneHealthEntry(BodyZone.STOMACH, 70f, 70f, false, false),
				new ZoneHealthEntry(BodyZone.LEFT_ARM, 60f, 60f, false, false),
				new ZoneHealthEntry(BodyZone.RIGHT_ARM, 60f, 60f, false, false),
				new ZoneHealthEntry(BodyZone.LEFT_LEG, 0f, 65f, true, true),
				new ZoneHealthEntry(BodyZone.RIGHT_LEG, 65f, 65f, false, false)
			)
		);
	}

	private static XRayHit xray(int targetVehicleId) {
		return new XRayHit(
			targetVehicleId,
			"m1a2_sepv3_abrams",
			"m829a4",
			ImpactKind.PENETRATION,
			0.2f,
			0.0f,
			new float[] {0f, 1f, -2f},
			List.of(new float[] {0f, 1f, -2f}),
			List.of(),
			List.of(),
			500f,
			680f,
			false,
			Optional.empty(),
			false
		);
	}

	@Test
	void tracksVehicleSnapshotsProjectilesSmokeAndXRayLifecycle() {
		ClientWorldState world = new ClientWorldState();
		world.apply(spawn(7), 1000L);
		world.apply(state(7, 100, 12.0), 1050L);

		VehicleClientEntity vehicle = world.vehicle(7).orElseThrow();
		assertEquals("m1a2_sepv3_abrams", vehicle.specId());
		assertEquals(10.0, vehicle.prevState().pos()[0], 1e-6);
		assertEquals(12.0, vehicle.currState().pos()[0], 1e-6);
		assertEquals(1000L, vehicle.prevStateTimeMs());
		assertEquals(1050L, vehicle.currStateTimeMs());

		world.apply(new ProjectileSpawn(
			55, 7, "m829a4", new double[] {0.0, 65.0, 0.0}, new float[] {0.0f, 0.0f, -100.0f}, 120.0f
		), 1060L);
		assertEquals(1, world.projectiles().size());
		assertEquals(1, world.drainPendingShotEvents().size());
		assertTrue(world.drainPendingShotEvents().isEmpty());

		world.apply(new ProjectileImpact(
			55, new double[] {0.0, 65.0, -50.0}, new float[] {0f, 0f, 1f}, ImpactKind.TERRAIN_BLAST, Optional.empty()
		), 1080L);
		assertTrue(world.projectiles().isEmpty());
		assertEquals(1, world.drainPendingImpactEvents().size());

		world.apply(new SmokeCloud(
			3, 7, new double[] {1.0, 65.0, 2.0}, new float[] {2.0f, 0.0f, 0.0f}, 6.0f, 1.0f, true
		), 1090L);
		assertEquals(1, world.smokeClouds().size());
		world.tick(0.5f);
		assertEquals(1, world.smokeClouds().size());
		assertTrue(world.smokeClouds().get(0).center()[0] > 1.0);
		world.tick(0.6f);
		assertTrue(world.smokeClouds().isEmpty());

		world.apply(xray(7), 1100L);
		assertTrue(world.activeXRay().isPresent());
		world.tick(6.0f);
		assertTrue(world.activeXRay().isEmpty());
	}

	@Test
	void clearsStateOnDespawnAndDisconnectAndCapsDecals() {
		ClientWorldState world = new ClientWorldState();
		AtomicInteger clearCallbacks = new AtomicInteger();
		world.addClearListener(clearCallbacks::incrementAndGet);

		world.apply(spawn(7), 100L);
		world.apply(spawn(8), 100L);
		world.setLocalSeat(7, "driver_main");
		assertTrue(world.localSeat().isPresent());

		// Despawning vehicle 7 removes it and clears localSeat when seated in 7.
		world.apply(new VehicleDespawn(7), 200L);
		assertFalse(world.vehicle(7).isPresent());
		assertTrue(world.vehicle(8).isPresent());
		assertTrue(world.localSeat().isEmpty());

		// Despawning vehicle 7 would not clear seat if player were seated in 8.
		world.setLocalSeat(8, "rcws_mg");
		world.apply(new VehicleDespawn(7), 210L);
		assertTrue(world.localSeat().isPresent());

		// Repeated BlockDecalBatch past MAX_DECALS = 4096 evicts oldest FIFO.
		List<BlockDecalEntry> batch = new ArrayList<>(1500);
		for (int i = 0; i < 4500; i++) {
			batch.add(new BlockDecalEntry(new int[] {i, 63, 0}, 1, DecalKind.BLAST_SCORCH));
			if (batch.size() == 1500) {
				world.apply(new BlockDecalBatch(batch), 300L);
				batch.clear();
			}
		}
		assertEquals(ClientWorldState.MAX_DECALS, world.decals().size());
		List<BlockDecalEntry> decalList = List.copyOf(world.decals());
		assertArrayEquals(new int[] {4500 - ClientWorldState.MAX_DECALS, 63, 0}, decalList.getFirst().pos());
		assertArrayEquals(new int[] {4499, 63, 0}, decalList.getLast().pos());

		// Populate remaining collections before disconnect clear().
		world.apply(new ProjectileSpawn(
			99, 8, "m829a4", new double[] {0, 65, 0}, new float[] {0, 0, -500}, 120f
		), 310L);
		world.apply(new ProjectileImpact(
			98, new double[] {0, 64, -10}, new float[] {0, 1, 0}, ImpactKind.RICOCHET, Optional.of(8)
		), 320L);
		world.apply(new SmokeCloud(
			5, 8, new double[] {0, 65, 0}, new float[] {0, 0, 0}, 5f, 10f, true
		), 330L);
		world.apply(xray(8), 340L);
		world.apply(medical(101), 350L);
		world.apply(new CorpseRagdoll(
			101, new double[] {0, 64, 0}, new float[] {0, 5, 0},
			DismembermentKind.ZONE_DESTROYED, Optional.of(BodyZone.HEAD), true
		), 360L);

		world.clear();

		assertTrue(world.vehicles().isEmpty());
		assertTrue(world.localSeat().isEmpty());
		assertTrue(world.localMedical(101).isEmpty());
		assertTrue(world.activeXRay().isEmpty());
		assertTrue(world.projectiles().isEmpty());
		assertTrue(world.smokeClouds().isEmpty());
		assertTrue(world.decals().isEmpty());
		assertTrue(world.drainPendingRagdolls().isEmpty());
		assertTrue(world.drainPendingShotEvents().isEmpty());
		assertTrue(world.drainPendingImpactEvents().isEmpty());
		assertEquals(1, clearCallbacks.get());
	}

	@Test
	void reconcilesSeatOccupancyForLocalAndRemotePlayers() {
		ClientWorldState world = new ClientWorldState();
		world.setLocalPlayerEntityId(101);
		world.apply(spawn(7), 100L);
		world.apply(spawn(8), 100L);

		assertFalse(world.isPlayerSeated(101));
		assertFalse(world.isPlayerSeated(202));

		world.apply(new SeatOccupancy(7, List.of(
			new SeatOccupantEntry("driver_main", 101),
			new SeatOccupantEntry("rcws_mg", 202)
		)), 150L);

		assertTrue(world.isPlayerSeated(101));
		assertTrue(world.isPlayerSeated(202));
		assertEquals(new ClientWorldState.SeatBinding(7, "driver_main"), world.localSeat().orElseThrow());
		assertEquals(101, world.seatOccupants(7).get("driver_main"));
		assertEquals(202, world.seatOccupants(7).get("rcws_mg"));

		// SeatOccupancy for another vehicle must NOT disturb localSeat in vehicle 7.
		world.apply(new SeatOccupancy(8, List.of(new SeatOccupantEntry("driver_main", 303))), 160L);
		assertEquals(new ClientWorldState.SeatBinding(7, "driver_main"), world.localSeat().orElseThrow());
		assertTrue(world.isPlayerSeated(303));

		// Server evicts local player 101 from vehicle 7 while remote player 202 stays seated.
		world.apply(new SeatOccupancy(7, List.of(new SeatOccupantEntry("rcws_mg", 202))), 200L);
		assertTrue(world.localSeat().isEmpty());
		assertFalse(world.isPlayerSeated(101));
		assertTrue(world.isPlayerSeated(202));

		// Despawning vehicle 7 clears its remote occupant tracking too.
		world.apply(new VehicleDespawn(7), 250L);
		assertFalse(world.isPlayerSeated(202));
		assertTrue(world.seatOccupants(7).isEmpty());
	}

	@Test
	void tracksProjectileOriginDistanceAndPerVehicleBarrelRecoil() {
		ClientWorldState world = new ClientWorldState();
		long t0Ns = 10_000_000_000L;
		world.apply(spawn(7), 10_000L, t0Ns);
		VehicleClientEntity veh = world.vehicle(7).orElseThrow();
		assertEquals(0.0f, veh.barrelRecoilOffsetU(t0Ns), 1e-6f);

		// 120mm cannon fire triggers main barrel recoil automatically and records projectile origin/spawnTimeNs.
		world.apply(new ProjectileSpawn(
			1, 7, "m829a4", new double[] {1.0, 66.0, -5.0}, new float[] {0.0f, 0.0f, -1000.0f}, 120.0f
		), 10_050L, t0Ns + 50_000_000L);

		ActiveProjectile proj = world.projectiles().getFirst();
		assertEquals(1.0, proj.originX(), 1e-6);
		assertEquals(66.0, proj.originY(), 1e-6);
		assertEquals(-5.0, proj.originZ(), 1e-6);
		assertEquals(t0Ns + 50_000_000L, proj.spawnTimeNs());
		assertEquals(0.0, proj.distanceTraveledM(), 1e-6);
		world.tick(0.05f);
		assertTrue(proj.distanceTraveledM() > 45.0, "expected projectile travel >45m in 50ms");

		long shotNs = t0Ns + 50_000_000L;
		float atPeak = veh.barrelRecoilOffsetU(shotNs + 60_000_000L);
		float midReturn = veh.barrelRecoilOffsetU(shotNs + 300_000_000L);
		float afterDone = veh.barrelRecoilOffsetU(shotNs + 750_000_000L);
		assertEquals(5.5f, atPeak, 0.05f);
		assertTrue(midReturn > 0.1f && midReturn < atPeak, "expected damped return, got " + midReturn);
		assertEquals(0.0f, afterDone, 1e-6f);

		// RCWS 12.7mm fire triggers separate +0.6 u recoil without cancelling main barrel recoil.
		world.apply(new ProjectileSpawn(
			2, 7, "127x99_m33", new double[] {1.0, 67.0, -2.0}, new float[] {0.0f, 0.0f, -800.0f}, 12.7f
		), 10_110L, shotNs + 60_000_000L);
		assertEquals(5.5f, veh.barrelRecoilOffsetU(shotNs + 60_000_000L), 0.05f);
		assertEquals(0.6f, veh.rcwsRecoilOffsetU(shotNs + 100_000_000L), 0.02f);
		assertEquals(0.0f, veh.rcwsRecoilOffsetU(shotNs + 240_000_000L), 1e-6f);

		// Roof MG firing animation produces visible blowback, upward muzzle climb, alternating roll rattle, and works for 7.62mm RCWS too.
		VehicleClientEntity.RcwsFireAnimPose shot1Early = veh.sampleRcwsFireAnim(shotNs + 65_000_000L);
		VehicleClientEntity.RcwsFireAnimPose shot1Peak = veh.sampleRcwsFireAnim(shotNs + 84_000_000L);
		assertTrue(shot1Peak.isActive(), "roof MG fire anim must be active at 24 ms peak");
		assertTrue(shot1Peak.extraRecoilZU() > 1.2f, "expected punchy rearward receiver kick, got " + shot1Peak.extraRecoilZU());
		assertTrue(shot1Peak.pitchKickRad() > 0.06f, "expected visible upward muzzle climb, got " + shot1Peak.pitchKickRad());
		assertTrue(Math.abs(shot1Peak.mountPitchTremorRad()) > 0.01f, "expected coupled mount tremor");

		// Delayed 20 Hz particle tick calling triggerRcwsFire with the same projectileId=2 must be deduplicated cleanly.
		veh.triggerRcwsFire(2, 12.7f, shotNs + 85_000_000L);
		VehicleClientEntity.RcwsFireAnimPose afterDup = veh.sampleRcwsFireAnim(shotNs + 86_000_000L);
		assertTrue(afterDup.extraRecoilZU() <= shot1Peak.extraRecoilZU() + 0.02f,
			"duplicate trigger for same projectileId must not restart kick curve");

		veh.triggerRcwsFire(3, 7.62f, shotNs + 170_000_000L);
		VehicleClientEntity.RcwsFireAnimPose shot2Early = veh.sampleRcwsFireAnim(shotNs + 175_000_000L);
		assertTrue(shot2Early.isActive(), "7.62mm roof MG (PzH-2000) must also animate via triggerRcwsFire");
		assertTrue(shot1Early.rollShakeRad() * shot2Early.rollShakeRad() < 0.0f,
			"consecutive burst shots at matching phase must alternate roll rattle direction");
		for (int i = 0; i < 40; i++) {
			veh.tickEffects(0.05f);
		}
		assertFalse(veh.sampleRcwsFireAnim(shotNs + 2_000_000_000L).isActive(), "roof MG anim must settle back to rest after burst");
	}

	@Test
	void nanoTimeJitterBufferProducesMonotonicSmoothMotionUnderNetworkJitter() {
		long baseNs = 5_000_000_000L;
		VehicleClientEntity veh = new VehicleClientEntity(spawn(7), 5000L, baseNs);
		// Feed 6 consecutive 20 Hz ticks moving at constant +10 m/s (+0.5 m per 50 ms tick) with +/-14 ms network jitter.
		long[] jitterMs = {0L, 12L, -10L, 14L, -8L, 4L};
		for (int i = 0; i < jitterMs.length; i++) {
			int tick = 100 + i;
			double x = 10.0 + i * 0.5;
			long arrivalMs = 5050L + i * 50L + jitterMs[i];
			long arrivalNs = baseNs + (50L + i * 50L + jitterMs[i]) * 1_000_000L;
			veh.applyState(state(7, tick, x), arrivalMs, arrivalNs);
		}

		// Sample smoothly at ~120 Hz inside the buffered window (frameTimeNs - 70 ms).
		double prevX = Double.NEGATIVE_INFINITY;
		int advancingFrames = 0;
		for (long offsetMs = 130L; offsetMs <= 340L; offsetMs += 8L) {
			long frameNs = baseNs + offsetMs * 1_000_000L;
			SnapshotBracket b = veh.sampleAtFrameNs(frameNs);
			double x = InterpolationMath.lerp(b.prev().pos()[0], b.next().pos()[0], b.alpha());
			assertTrue(x >= prevX - 1e-6, "jitter buffer must remain monotonic, prev=" + prevX + " curr=" + x);
			if (x > prevX + 1e-4) {
				advancingFrames++;
			}
			prevX = x;
		}
		assertTrue(advancingFrames >= 20, "expected continuous frame-to-frame motion without sawtooth stalls, got " + advancingFrames);

		// A >250 ms network stall jump resets clock cleanly without stalling at stale snapshots.
		long jumpNs = baseNs + 2_000_000_000L;
		veh.applyState(state(7, 140, 50.0), 7000L, jumpNs);
		SnapshotBracket afterJump = veh.sampleAtFrameNs(jumpNs + 100_000_000L);
		assertEquals(50.0, afterJump.next().pos()[0], 1e-6);
	}

	@Test
	void tracksDeadPlayersFromMedicalStateAndCorpseRagdollAndClearsOnRevive() {
		ClientWorldState world = new ClientWorldState();
		assertFalse(world.isEntityDead(101));
		assertFalse(world.isEntityDead(202));

		// Local or remote player marked DEAD via MedicalState is hidden immediately.
		world.apply(new MedicalState(101, LifeStateKind.DEAD, 0.0f, 0.0f, 1.0f, List.of()), 100L);
		assertTrue(world.isEntityDead(101));

		// Remote player receiving CorpseRagdoll without prior MedicalState is also marked dead.
		world.apply(new CorpseRagdoll(
			202, new double[] {2.0, -60.0, 4.0}, new float[] {0.0f, 2.0f, 0.0f},
			DismembermentKind.INTACT_RAGDOLL, Optional.empty(), true
		), 150L);
		assertTrue(world.isEntityDead(202));

		// Healing / respawning via MedicalState(ALIVE) restores normal rendering for both.
		world.apply(new MedicalState(101, LifeStateKind.ALIVE, 0.0f, 1.0f, 1.0f, List.of()), 200L);
		world.apply(new MedicalState(202, LifeStateKind.ALIVE, 0.0f, 1.0f, 1.0f, List.of()), 210L);
		assertFalse(world.isEntityDead(101));
		assertFalse(world.isEntityDead(202));
	}

	@Test
	void accumulatesBlendsAndDecaysVehicleDirtWeathering() {
		VehicleClientEntity veh = new VehicleClientEntity(spawn(7), 1000L, 1_000_000_000L);
		assertEquals(0.0f, veh.dirtLevel(), 1e-6f);
		assertEquals(0x5A432B, veh.dirtTintRgb());

		// First dirt accumulation on clean hull adopts target terrain tint (desert sand).
		int sandRgb = 0xD2B47C;
		int mudRgb = 0x5A432B;
		veh.accumulateDirt(0.35f, sandRgb);
		assertEquals(0.35f, veh.dirtLevel(), 1e-5f);
		assertEquals(sandRgb, veh.dirtTintRgb());

		// Adding equal mud blends RGB halfway between sand and mud.
		veh.accumulateDirt(0.35f, mudRgb);
		assertEquals(0.70f, veh.dirtLevel(), 1e-5f);
		int blended = veh.dirtTintRgb();
		int r = (blended >> 16) & 0xFF;
		int g = (blended >> 8) & 0xFF;
		int b = blended & 0xFF;
		assertTrue(r > ((mudRgb >> 16) & 0xFF) && r < ((sandRgb >> 16) & 0xFF), "expected blended R, got " + r);
		assertTrue(g > ((mudRgb >> 8) & 0xFF) && g < ((sandRgb >> 8) & 0xFF), "expected blended G, got " + g);
		assertTrue(b > (mudRgb & 0xFF) && b < (sandRgb & 0xFF), "expected blended B, got " + b);

		// Clamps cleanly to 1.0 and ignores bad/non-positive inputs.
		veh.accumulateDirt(0.80f, mudRgb);
		assertEquals(1.0f, veh.dirtLevel(), 1e-6f);
		int beforeBadTint = veh.dirtTintRgb();
		veh.accumulateDirt(Float.NaN, 0xFF0000);
		veh.accumulateDirt(-0.5f, 0x00FF00);
		veh.decayDirt(Float.NaN);
		veh.decayDirt(-10.0f);
		assertEquals(1.0f, veh.dirtLevel(), 1e-6f);
		assertEquals(beforeBadTint, veh.dirtTintRgb());

		// Gradual time decay (~0.0085/s) cleans back down to 0.0 and restores default mud tint.
		veh.decayDirt(10.0f);
		assertEquals(0.915f, veh.dirtLevel(), 1e-4f);
		veh.decayDirt(200.0f);
		assertEquals(0.0f, veh.dirtLevel(), 1e-6f);
		assertEquals(0x5A432B, veh.dirtTintRgb());
	}

	@Test
	void upsertsUpdatesDespawnsAndClearsRagdollNpcs() {
		ClientWorldState world = new ClientWorldState();
		assertTrue(world.ragdollNpcs().isEmpty());

		RagdollNpcEntry npc1Standing = new RagdollNpcEntry(
			10, new double[] {1.0, -60.0, -5.0}, new float[] {0f, 0f, 0f},
			0.2f, NpcPosture.STANDING, 0.0f, 0.0f, 0, new float[3], 0
		);
		RagdollNpcEntry npc2Standing = new RagdollNpcEntry(
			20, new double[] {5.0, -60.0, -10.0}, new float[] {0f, 0f, 0f},
			1.0f, NpcPosture.STANDING, 0.0f, 0.0f, 0, new float[3], 0
		);
		world.apply(new RagdollNpcBatch(List.of(npc1Standing, npc2Standing)), 1000L);
		assertEquals(2, world.ragdollNpcs().size());
		assertEquals(NpcPosture.STANDING, world.ragdollNpc(10).orElseThrow().posture());

		// Update NPC 10 to LEANING -> preserves previous snapshot and updates current state.
		RagdollNpcEntry npc1Leaning = new RagdollNpcEntry(
			10, new double[] {1.2, -60.0, -5.4}, new float[] {0.5f, 0f, -1.0f},
			0.2f, NpcPosture.LEANING, 2.8f, 0.7f, 0, new float[3], 1
		);
		world.apply(new RagdollNpcBatch(List.of(npc1Leaning)), 1050L);
		RagdollNpcClientState st10 = world.ragdollNpc(10).orElseThrow();
		assertEquals(NpcPosture.STANDING, st10.prevEntry().posture());
		assertEquals(NpcPosture.LEANING, st10.currEntry().posture());
		assertEquals(0.7f, st10.animProgress(), 1e-6f);
		assertEquals(1000L, st10.prevTimeMs());
		assertEquals(1050L, st10.currTimeMs());

		// Despawn NPC 10 leaves NPC 20 intact.
		world.apply(new RagdollNpcDespawn(10), 1100L);
		assertTrue(world.ragdollNpc(10).isEmpty());
		assertTrue(world.ragdollNpc(20).isPresent());
		assertEquals(1, world.ragdollNpcs().size());

		// Clear on disconnect removes all remaining NPCs.
		world.clear();
		assertTrue(world.ragdollNpcs().isEmpty());
		assertTrue(world.ragdollNpcMap().isEmpty());
	}

	@Test
	void storesProtocolV2VehicleProjectileIndirectMapAndSpotState() {
		ClientWorldState world = new ClientWorldState();
		world.apply(new VehicleSpawn(
			21, "m142_himars", new double[] {0.0, 64.0, 0.0},
			0f, 0f, 0f, 0f, 0f, 0f, 0f, 2
		), 1000L);
		VehicleClientEntity veh = world.vehicle(21).orElseThrow();
		assertEquals(2, veh.teamId());

		world.apply(new VehicleState(
			21, 50, new double[] {0.0, 64.0, 0.0}, new float[3],
			0f, 0f, 0f, 0f, 0f, 0f, 0f, (byte) 0, 900f,
			new float[3], new float[3], 0f, 0f, 0f, 0f, new float[1],
			Optional.empty(), 1.0f, Optional.empty(), 0, 0, 6, 0, 0, 0, 0b0111, List.of(),
			0, new int[] {6}, new int[0], new int[0], new float[0], 0, 0f, Optional.empty(), 0L,
			Sector0Flags.EXT_FLAG_DEPLOYED | Sector0Flags.EXT_FLAG_SALVO_ACTIVE,
			1.0f, -0.25f, 0.5f, 2, 4
		), 1050L);
		assertEquals(Sector0Flags.EXT_FLAG_DEPLOYED | Sector0Flags.EXT_FLAG_SALVO_ACTIVE, veh.extFlags());
		assertEquals(1.0f, veh.deployProgress(), 1e-6f);
		assertEquals(-0.25f, veh.steerAngleRad(), 1e-6f);
		assertEquals(0.5f, veh.podReloadProgress(), 1e-6f);
		assertEquals(2, veh.activeChargeIndex());
		assertEquals(4, veh.remainingSalvoRounds());

		world.apply(new ProjectileSpawn(
			300, 21, "m31_227_gmlrs", new double[] {0.0, 66.0, 0.0}, new float[] {0f, 20f, -20f},
			227.0f, 0.00032f, 2.8f, 72.0f, 1, "rocket_227_gmlrs", 1.0f
		), 1100L);
		ActiveProjectile rocket = world.projectiles().getFirst();
		assertEquals(0.00032f, rocket.dragCoeff(), 1e-6f);
		assertEquals(2.8f, rocket.motorBurnS(), 1e-6f);
		assertEquals(72.0f, rocket.motorAccelMps2(), 1e-6f);
		assertEquals(1, rocket.guidanceMode());
		assertEquals("rocket_227_gmlrs", rocket.projectileModelId());
		assertEquals(1.0f, rocket.renderScale(), 1e-6f);
		assertTrue(rocket.isMotorBurning());

		world.apply(new ProjectileUpdateBatch(List.of(
			new ProjectileUpdateEntry(300, new double[] {10.0, 120.0, -300.0}, new float[] {0f, -45f, -80f}, 2)
		)), 1200L);
		assertEquals(120.0, rocket.y(), 1e-6);
		assertEquals(2, rocket.flightPhase());

		IndirectSolution sol = new IndirectSolution(
			21, true, 0, 2, 0.5f, 0.9f, 18.5f, 240.0f, 4.5f, 3.2f, 1.0f,
			Optional.empty(), List.of(new MrsiRoundPlan(2, 0.9f, 0.0f, 18.5f)), 18.5f, 27.5f
		);
		TacticalMapSnapshot snap = new TacticalMapSnapshot(
			100,
			List.of(new MapBlip(21, 2, 2, new double[] {0, 64, 0}, 0f, 0f)),
			List.of(new LaserSpotBlip(101, new double[] {100, 64, -200}, 6.0f))
		);
		SpotFeedback fb = new SpotFeedback(true, 5.0f, Optional.of(9), Optional.of(new double[] {100, 64, -200}));
		world.apply(sol, 1210L);
		world.apply(snap, 1220L);
		world.apply(fb, 1230L);
		world.apply(new BackblastEvent(21, new double[] {0, 66, 3}, new float[] {0, 0, 1}, 18f, 28f, 1f), 1240L);
		world.apply(new MapTileChunk(-1, 2, 3, 2, 64, new byte[] {1, 2, 3}), 1250L);

		assertEquals(sol, world.latestIndirectSolution().orElseThrow());
		assertEquals(snap, world.latestTacticalMapSnapshot().orElseThrow());
		assertEquals(fb, world.latestSpotFeedback().orElseThrow());
		assertEquals(1, world.drainPendingBackblastEvents().size());
		assertEquals(1, world.drainPendingMapTileChunks().size());

		world.clear();
		assertTrue(world.latestIndirectSolution().isEmpty());
		assertTrue(world.latestTacticalMapSnapshot().isEmpty());
		assertTrue(world.latestSpotFeedback().isEmpty());
		assertTrue(world.drainPendingBackblastEvents().isEmpty());
		assertTrue(world.drainPendingMapTileChunks().isEmpty());
	}

	@Test
	void longFlightArtillerySurvivesPast25sAndBurningRocketAcceleratesAlongVelocity() {
		ClientWorldState world = new ClientWorldState();
		// 1) Standard 12.7mm bullet: expires at 10s.
		world.apply(new ProjectileSpawn(
			1, 10, "127x99_m33", new double[] {0.0, 66.0, 0.0}, new float[] {0.0f, 0.0f, -800.0f}, 12.7f
		), 1000L);
		// 2) 155mm long-flight artillery shell: survives well past 25s (65s cap).
		world.apply(new ProjectileSpawn(
			2, 11, "l15a2_155_he", new double[] {0.0, 66.0, 0.0}, new float[] {0.0f, 130.0f, -130.0f},
			155.0f, 0.00038f, 0.0f, 0.0f, 0, "artillery_155_he", 1.25f
		), 1000L);
		// 3) 227mm GMLRS burning rocket: accelerates along live velocity while motor burns and survives past 25s.
		world.apply(new ProjectileSpawn(
			3, 12, "m31_227_gmlrs", new double[] {0.0, 66.0, 0.0}, new float[] {0.0f, 20.0f, -20.0f},
			227.0f, 0.00032f, 2.8f, 72.0f, 1, "rocket_227_gmlrs", 1.0f
		), 1000L);

		ActiveProjectile rocket = world.projectiles().stream()
			.filter(p -> p.projectileId() == 3)
			.findFirst()
			.orElseThrow();
		float initialSpeed = (float) Math.hypot(rocket.velocity()[1], rocket.velocity()[2]);
		assertEquals(28.284f, initialSpeed, 0.05f);

		// Step 1.0s (20 x 0.05s): motor is actively burning and accelerating strongly along velocity vector.
		for (int i = 0; i < 20; i++) {
			world.tick(0.05f);
		}
		assertTrue(rocket.isMotorBurning(), "rocket motor should still be burning at 1.0s (burn=2.8s)");
		float[] v1 = rocket.velocity();
		float speed1 = (float) Math.sqrt(v1[0] * v1[0] + v1[1] * v1[1] + v1[2] * v1[2]);
		assertTrue(speed1 > 85.0f, "burning rocket must accelerate along velocity vector, got speed=" + speed1);
		assertTrue(-v1[2] > 62.0f, "burning rocket horizontal speed must grow from 20 m/s, got -vz=" + (-v1[2]));

		// Step another 2.0s (total 3.0s > 2.8s burn): burnout completes, subsequent drag slows horizontal speed.
		for (int i = 0; i < 40; i++) {
			world.tick(0.05f);
		}
		assertFalse(rocket.isMotorBurning(), "rocket motor must stop burning after 2.8s");
		float postBurnHorizSpeed = Math.abs(rocket.velocity()[2]);
		world.tick(0.05f);
		assertTrue(Math.abs(rocket.velocity()[2]) < postBurnHorizSpeed,
			"post-burnout rocket must coast under drag without extra thrust");

		// Advance to 11.0s: standard 12.7mm bullet despawns at 10s, artillery & rocket remain alive.
		for (int i = 0; i < 160; i++) {
			world.tick(0.05f);
		}
		assertFalse(world.projectiles().stream().anyMatch(p -> p.projectileId() == 1),
			"12.7mm bullet must despawn after 10s");
		assertTrue(world.projectiles().stream().anyMatch(p -> p.projectileId() == 2),
			"155mm artillery shell must still be alive past 11s");
		assertTrue(world.projectiles().stream().anyMatch(p -> p.projectileId() == 3),
			"227mm rocket must still be alive past 11s");

		// Advance to 30.0s: both 155mm shell and 227mm rocket still alive past 25s!
		for (int i = 0; i < 380; i++) {
			world.tick(0.05f);
		}
		assertTrue(world.projectiles().stream().anyMatch(p -> p.projectileId() == 2),
			"155mm artillery shell must survive past 25s (at 30s)");
		assertTrue(world.projectiles().stream().anyMatch(p -> p.projectileId() == 3),
			"227mm rocket must survive past 25s (at 30s)");

		// Advance past 65.5s: long-flight projectiles expire cleanly at 65s.
		for (int i = 0; i < 720; i++) {
			world.tick(0.05f);
		}
		assertTrue(world.projectiles().isEmpty(), "long-flight projectiles must expire cleanly after 65s");
	}
}
