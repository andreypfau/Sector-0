package com.sector0.client.state;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.protocol.Sector0Messages.BlockDecalBatch;
import com.sector0.client.protocol.Sector0Messages.BlockDecalEntry;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.CorpseRagdoll;
import com.sector0.client.protocol.Sector0Messages.DecalKind;
import com.sector0.client.protocol.Sector0Messages.DismembermentKind;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.protocol.Sector0Messages.SmokeCloud;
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
			0, 0, 34, 6, 8, 2, 0b1111, List.of()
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
}
