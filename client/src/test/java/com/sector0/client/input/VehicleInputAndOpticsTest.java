package com.sector0.client.input;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertInstanceOf;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.input.VehicleInputController.InputSnapshot;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.FireExtinguisher;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.LrfPing;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.OpticMode;
import com.sector0.client.protocol.Sector0Messages.SeatAction;
import com.sector0.client.protocol.Sector0Messages.SeatActionKind;
import com.sector0.client.protocol.Sector0Messages.SmokeDeploy;
import com.sector0.client.protocol.Sector0Messages.VehicleDespawn;
import com.sector0.client.protocol.Sector0Messages.VehicleInput;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.protocol.Sector0Messages.ZoneHealthEntry;
import com.sector0.client.state.ClientWorldState;
import java.util.ArrayList;
import java.util.List;
import java.util.Optional;
import org.junit.jupiter.api.Test;

class VehicleInputAndOpticsTest {
	private static final int LOCAL_PLAYER_ID = 101;
	private static final int VEHICLE_ID = 7;

	private static VehicleSpawn spawnAbrams(int id, double x, double y, double z) {
		return new VehicleSpawn(
			id,
			"m1a2_sepv3_abrams",
			new double[] {x, y, z},
			0.0f, 0.0f, 0.0f,
			0.0f, 0.0f, 0.0f, 0.0f
		);
	}

	private static VehicleState stateWithFlags(int id, int tick, int flags) {
		return new VehicleState(
			id,
			tick,
			new double[] {10.0, 64.0, -20.0},
			new float[] {0.0f, 0.0f, 0.0f},
			0.0f, 0.0f, 0.0f,
			0.0f, 0.0f, 0.0f, 0.0f,
			(byte) 0,
			800.0f,
			new float[] {0f, 0f, 0f, 0f, 0f, 0f, 0f},
			new float[] {0f, 0f, 0f, 0f, 0f, 0f, 0f},
			0.0f, 0.0f, 0.0f, 0.0f,
			new float[] {0.0f},
			Optional.empty(),
			1.0f,
			Optional.empty(),
			flags,
			0,
			36, 6, 8, 2,
			0b1111,
			List.of()
		);
	}

	private static MedicalState medicalState(int entityId, LifeStateKind lifeState) {
		return new MedicalState(
			entityId,
			lifeState,
			lifeState == LifeStateKind.DOWNED ? 30.0f : 0.0f,
			lifeState == LifeStateKind.DOWNED ? 0.35f : 1.0f,
			1.0f,
			List.of(new ZoneHealthEntry(BodyZone.THORAX, 85.0f, 85.0f, false, false))
		);
	}

	@Test
	void mapsWasdSpaceLmbAndTogglesIntoVehicleInputMsg() {
		ClientWorldState world = new ClientWorldState();
		world.apply(spawnAbrams(VEHICLE_ID, 0.0, 64.0, 0.0), 100L);
		world.setLocalSeat(VEHICLE_ID, "driver_main");

		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		OpticsState optics = new OpticsState();
		List<ClientMessage> sent = new ArrayList<>();
		VehicleInputController controller = new VehicleInputController(world, assets, optics, sent::add);
		controller.setLocalPlayerEntityId(LOCAL_PLAYER_ID);

		float[] aim = {0.0f, 65.0f, -200.0f};

		// W + D + Space -> throttle=1, steer=1, fireSecondary=true, firePrimary=false, default stabilizer=true.
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 65.0, 0.0)
				.forward(true)
				.right(true)
				.fireSecondary(true)
				.aimWorld(aim)
				.build(),
			1000L
		);
		VehicleInput msg1 = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertEquals(VEHICLE_ID, msg1.vehicleId());
		assertEquals(1.0f, msg1.throttle(), 1e-6f);
		assertEquals(1.0f, msg1.steer(), 1e-6f);
		assertTrue(msg1.fireSecondary());
		assertFalse(msg1.firePrimary());
		assertEquals(0, msg1.selectedAmmoSlot());
		assertFalse(msg1.headlightsOn());
		assertTrue(msg1.stabilizerOn());

		// LMB + ammo slot 1 + L headlights toggle + T stabilizer toggle.
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 65.0, 0.0)
				.firePrimary(true)
				.ammoSlotRequested(1)
				.headlightsTogglePressed(true)
				.stabilizerTogglePressed(true)
				.aimWorld(aim)
				.build(),
			1050L
		);
		VehicleInput msg2 = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertTrue(msg2.firePrimary());
		assertFalse(msg2.fireSecondary());
		assertEquals(1, msg2.selectedAmmoSlot());
		assertTrue(msg2.headlightsOn());
		assertFalse(msg2.stabilizerOn());

		// Ammo slot 2 + second toggle returns headlights=false, stabilizer=true.
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 65.0, 0.0)
				.ammoSlotRequested(2)
				.headlightsTogglePressed(true)
				.stabilizerTogglePressed(true)
				.aimWorld(aim)
				.build(),
			1100L
		);
		VehicleInput msg3 = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertEquals(2, msg3.selectedAmmoSlot());
		assertFalse(msg3.headlightsOn());
		assertTrue(msg3.stabilizerOn());

		// Ammo slot 0.
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 65.0, 0.0)
				.ammoSlotRequested(0)
				.aimWorld(aim)
				.build(),
			1150L
		);
		VehicleInput msg4 = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertEquals(0, msg4.selectedAmmoSlot());

		// Non-finite aimWorld is sanitized safely (no NaN/Inf).
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 65.0, 0.0)
				.aimWorld(new float[] {Float.NaN, 0.0f, Float.POSITIVE_INFINITY})
				.build(),
			1200L
		);
		VehicleInput msg5 = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertTrue(Float.isFinite(msg5.aimWorld()[0]));
		assertTrue(Float.isFinite(msg5.aimWorld()[1]));
		assertTrue(Float.isFinite(msg5.aimWorld()[2]));

		// V -> LrfPing, G -> SmokeDeploy, F -> FireExtinguisher.
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 65.0, 0.0)
				.lrfPingPressed(true)
				.smokeDeployPressed(true)
				.fireExtinguisherPressed(true)
				.aimWorld(aim)
				.build(),
			1250L
		);
		assertTrue(sent.stream().anyMatch(LrfPing.class::isInstance));
		assertTrue(sent.stream().anyMatch(SmokeDeploy.class::isInstance));
		assertTrue(sent.stream().anyMatch(FireExtinguisher.class::isInstance));
	}

	@Test
	void shiftEnterDirectlyTargetsRcwsSeatAndBracketsCycleAllFourSeats() {
		ClientWorldState world = new ClientWorldState();
		world.apply(spawnAbrams(VEHICLE_ID, 0.0, 64.0, 0.0), 100L);

		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		OpticsState optics = new OpticsState();
		List<ClientMessage> sent = new ArrayList<>();
		VehicleInputController controller = new VehicleInputController(world, assets, optics, sent::add);
		controller.setLocalPlayerEntityId(LOCAL_PLAYER_ID);

		float[] aim = {0.0f, 65.0f, -100.0f};

		// Outside 12m radius -> no SeatAction emitted.
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 20.0)
				.enterExitPressed(true)
				.aimWorld(aim)
				.build(),
			1000L
		);
		assertTrue(sent.isEmpty());
		assertTrue(world.localSeat().isEmpty());

		// E near Abrams -> driver_main.
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 8.0)
				.enterExitPressed(true)
				.aimWorld(aim)
				.build(),
			1050L
		);
		SeatAction enterDriver = assertInstanceOf(SeatAction.class, sent.getFirst());
		assertEquals(SeatActionKind.ENTER, enterDriver.kind());
		assertEquals(VEHICLE_ID, enterDriver.vehicleId());
		assertEquals("driver_main", enterDriver.seatId());
		assertEquals("driver_main", world.localSeat().orElseThrow().seatId());

		// Cycle all 4 seats with ']': driver_main -> rcws_mg -> gunner_override -> commander_sight -> driver_main.
		String[] expectedCycle = {"rcws_mg", "gunner_override", "commander_sight", "driver_main"};
		long t = 1100L;
		for (String expectedSeat : expectedCycle) {
			sent.clear();
			controller.tick(
				InputSnapshot.builder()
					.localPlayerEntityId(LOCAL_PLAYER_ID)
					.playerPos(0.0, 64.0, 8.0)
					.cycleSeatNextPressed(true)
					.aimWorld(aim)
					.build(),
				t
			);
			t += 50L;
			SeatAction switchMsg = assertInstanceOf(SeatAction.class, sent.getFirst());
			assertEquals(SeatActionKind.SWITCH_SEAT, switchMsg.kind());
			assertEquals(expectedSeat, switchMsg.seatId());
			assertEquals(expectedSeat, world.localSeat().orElseThrow().seatId());
		}

		// '[' reverses from driver_main -> commander_sight.
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 8.0)
				.cycleSeatPrevPressed(true)
				.aimWorld(aim)
				.build(),
			t
		);
		t += 50L;
		SeatAction prevMsg = assertInstanceOf(SeatAction.class, sent.getFirst());
		assertEquals(SeatActionKind.SWITCH_SEAT, prevMsg.kind());
		assertEquals("commander_sight", prevMsg.seatId());

		// Exit and verify Shift+E directly targets rcws_mg.
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 8.0)
				.enterExitPressed(true)
				.aimWorld(aim)
				.build(),
			t
		);
		t += 50L;
		assertTrue(world.localSeat().isEmpty());

		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 8.0)
				.shiftHeld(true)
				.enterExitPressed(true)
				.aimWorld(aim)
				.build(),
			t
		);
		SeatAction enterRcws = assertInstanceOf(SeatAction.class, sent.getFirst());
		assertEquals(SeatActionKind.ENTER, enterRcws.kind());
		assertEquals(VEHICLE_ID, enterRcws.vehicleId());
		assertEquals("rcws_mg", enterRcws.seatId());
		assertEquals("rcws_mg", world.localSeat().orElseThrow().seatId());
	}

	@Test
	void forcesOpticsFovAndFlirResetOnKnockoutDownedDespawnAndExit() {
		ClientWorldState world = new ClientWorldState();
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		OpticDef gunnerOptic = assets.get("m1a2_sepv3_abrams").spec().findOptic("gunner_primary").orElseThrow();
		OpticsState optics = new OpticsState();
		List<ClientMessage> sent = new ArrayList<>();
		VehicleInputController controller = new VehicleInputController(world, assets, optics, sent::add);
		controller.setLocalPlayerEntityId(LOCAL_PLAYER_ID);

		Runnable arm10xFlirSeat = () -> {
			world.apply(spawnAbrams(VEHICLE_ID, 10.0, 64.0, -20.0), 100L);
			world.apply(medicalState(LOCAL_PLAYER_ID, LifeStateKind.ALIVE), 100L);
			world.setLocalSeat(VEHICLE_ID, "gunner_override");
			optics.setFirstPersonOptics(true);
			optics.cycleZoom(gunnerOptic, 2); // 10.0x on [1.0, 3.0, 10.0]
			optics.cycleSensorMode(gunnerOptic); // NVG
			optics.cycleSensorMode(gunnerOptic); // FLIR
			assertTrue(optics.firstPersonOptics());
			assertEquals(OpticMode.FLIR, optics.opticMode());
			assertTrue(optics.isFlirActive());
			assertEquals(10.0f, optics.fovDivisor(gunnerOptic), 1e-4f);
		};

		// 1. FLAG_KNOCKED_OUT immediately resets optics, FOV, FLIR, and localSeat.
		arm10xFlirSeat.run();
		world.apply(stateWithFlags(VEHICLE_ID, 20, Sector0Flags.FLAG_KNOCKED_OUT), 200L);
		assertOpticsAndSeatCleared(world, optics, gunnerOptic);

		// 2. MedicalState(DOWNED) immediately resets optics, FOV, FLIR, and localSeat.
		arm10xFlirSeat.run();
		world.apply(medicalState(LOCAL_PLAYER_ID, LifeStateKind.DOWNED), 300L);
		assertOpticsAndSeatCleared(world, optics, gunnerOptic);

		// 3. VehicleDespawn immediately resets optics, FOV, FLIR, and localSeat.
		arm10xFlirSeat.run();
		world.apply(new VehicleDespawn(VEHICLE_ID), 400L);
		assertOpticsAndSeatCleared(world, optics, gunnerOptic);

		// 4. Exit ('E') immediately resets optics, FOV, FLIR, localSeat, and computes local exit offset chassisPos + right * 3m.
		arm10xFlirSeat.run();
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(10.0, 64.0, -20.0)
				.enterExitPressed(true)
				.build(),
			1000L
		);
		assertOpticsAndSeatCleared(world, optics, gunnerOptic);
		SeatAction exitAction = assertInstanceOf(SeatAction.class, sent.getFirst());
		assertEquals(SeatActionKind.EXIT, exitAction.kind());
		double[] exitPos = controller.consumePendingExitPos().orElseThrow();
		assertEquals(13.0, exitPos[0], 1e-4);
		assertEquals(64.0, exitPos[1], 1e-4);
		assertEquals(-20.0, exitPos[2], 1e-4);

		// 5. Disconnect (world.clear()) immediately resets optics, FOV, FLIR, and localSeat.
		arm10xFlirSeat.run();
		world.clear();
		assertOpticsAndSeatCleared(world, optics, gunnerOptic);
	}

	@Test
	void sendsNeutralZeroedInputWhenModalGuiOpensWhileSeated() {
		ClientWorldState world = new ClientWorldState();
		world.apply(spawnAbrams(VEHICLE_ID, 0.0, 64.0, 0.0), 100L);
		world.setLocalSeat(VEHICLE_ID, "driver_main");

		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		OpticsState optics = new OpticsState();
		List<ClientMessage> sent = new ArrayList<>();
		VehicleInputController controller = new VehicleInputController(world, assets, optics, sent::add);
		controller.setLocalPlayerEntityId(LOCAL_PLAYER_ID);

		float[] aim = {12.5f, 66.0f, -340.0f};
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 65.0, 0.0)
				.forward(true)
				.right(true)
				.brake(true)
				.firePrimary(true)
				.fireSecondary(true)
				.ammoSlotRequested(1)
				.headlightsTogglePressed(true)
				.stabilizerTogglePressed(true)
				.aimWorld(aim)
				.build(),
			1000L
		);
		VehicleInput held = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertEquals(1.0f, held.throttle(), 1e-6f);
		assertTrue(held.firePrimary());

		// Modal screen opens 10ms later -> must immediately zero movement/fire while preserving aim/toggles.
		sent.clear();
		controller.sendNeutralInput(LOCAL_PLAYER_ID, 1010L);
		VehicleInput neutral = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertEquals(VEHICLE_ID, neutral.vehicleId());
		assertEquals(0.0f, neutral.throttle(), 1e-6f);
		assertEquals(0.0f, neutral.steer(), 1e-6f);
		assertFalse(neutral.brake());
		assertFalse(neutral.firePrimary());
		assertFalse(neutral.fireSecondary());
		assertEquals(aim[0], neutral.aimWorld()[0], 1e-6f);
		assertEquals(aim[1], neutral.aimWorld()[1], 1e-6f);
		assertEquals(aim[2], neutral.aimWorld()[2], 1e-6f);
		assertEquals(1, neutral.selectedAmmoSlot());
		assertTrue(neutral.headlightsOn());
		assertFalse(neutral.stabilizerOn());

		// Subsequent frame within 50ms does not duplicate; after 50ms refreshes at 20 Hz.
		sent.clear();
		controller.sendNeutralInput(LOCAL_PLAYER_ID, 1026L);
		assertTrue(sent.isEmpty());
		controller.sendNeutralInput(LOCAL_PLAYER_ID, 1060L);
		assertEquals(1, sent.size());
	}

	@Test
	void zoomCycleKeyIsGatedToFirstPersonOptics() {
		ClientWorldState world = new ClientWorldState();
		world.apply(spawnAbrams(VEHICLE_ID, 0.0, 64.0, 0.0), 100L);
		world.setLocalSeat(VEHICLE_ID, "gunner_override");

		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		OpticsState optics = new OpticsState();
		List<ClientMessage> sent = new ArrayList<>();
		VehicleInputController controller = new VehicleInputController(world, assets, optics, sent::add);
		controller.setLocalPlayerEntityId(LOCAL_PLAYER_ID);

		assertFalse(optics.firstPersonOptics());
		assertEquals(0, optics.zoomIndex());

		// Pressing Z in 3rd-person must NOT pre-advance zoomIndex.
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 65.0, 0.0)
				.zoomCyclePressed(true)
				.build(),
			1000L
		);
		assertFalse(optics.firstPersonOptics());
		assertEquals(0, optics.zoomIndex());

		// Entering 1st-person optics and pressing Z DOES cycle zoomIndex.
		optics.setFirstPersonOptics(true);
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 65.0, 0.0)
				.zoomCyclePressed(true)
				.build(),
			1050L
		);
		assertEquals(1, optics.zoomIndex());
	}

	@Test
	void adoptsServerAmmoSlotAndStabilizerChangesWithoutRevertingOnNextInput() {
		ClientWorldState world = new ClientWorldState();
		world.apply(spawnAbrams(VEHICLE_ID, 10.0, 64.0, -20.0), 100L);
		world.setLocalSeat(VEHICLE_ID, "gunner_override");

		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		OpticsState optics = new OpticsState();
		List<ClientMessage> sent = new ArrayList<>();
		VehicleInputController controller = new VehicleInputController(world, assets, optics, sent::add);
		controller.setLocalPlayerEntityId(LOCAL_PLAYER_ID);

		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(10.0, 65.0, -20.0)
				.build(),
			1000L
		);
		VehicleInput initial = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertEquals(0, initial.selectedAmmoSlot());
		assertTrue(initial.stabilizerOn());

		// Server changes selectedAmmoSlot=2 (/s0 ammo 2) and clears FLAG_STABILIZER (0).
		VehicleState serverOverride = new VehicleState(
			VEHICLE_ID,
			25,
			new double[] {10.0, 64.0, -20.0},
			new float[] {0.0f, 0.0f, 0.0f},
			0.0f, 0.0f, 0.0f,
			0.0f, 0.0f, 0.0f, 0.0f,
			(byte) 0,
			800.0f,
			new float[] {0f, 0f, 0f, 0f, 0f, 0f, 0f},
			new float[] {0f, 0f, 0f, 0f, 0f, 0f, 0f},
			0.0f, 0.0f, 0.0f, 0.0f,
			new float[] {0.0f},
			Optional.empty(),
			1.0f,
			Optional.empty(),
			0,
			2,
			36, 6, 8, 2,
			0b1111,
			List.of()
		);
		world.apply(serverOverride, 1025L);

		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(10.0, 65.0, -20.0)
				.build(),
			1050L
		);
		VehicleInput next = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertEquals(2, next.selectedAmmoSlot());
		assertFalse(next.stabilizerOn());
	}

	private static void assertOpticsAndSeatCleared(ClientWorldState world, OpticsState optics, OpticDef optic) {
		assertFalse(optics.firstPersonOptics());
		assertEquals(OpticMode.NORMAL, optics.opticMode());
		assertFalse(optics.isFlirActive());
		assertFalse(optics.isNvgActive());
		assertEquals(1.0f, optics.fovDivisor(optic), 1e-6f);
		assertTrue(world.localSeat().isEmpty());
	}
}
