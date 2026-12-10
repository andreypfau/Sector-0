package com.sector0.client.input;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertInstanceOf;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.input.VehicleInputController.InputSnapshot;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpecLoader;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.qa.QaControlState;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.DeployToggle;
import com.sector0.client.protocol.Sector0Messages.FireExtinguisher;
import com.sector0.client.protocol.Sector0Messages.IndirectFireOrder;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.LrfPing;
import com.sector0.client.protocol.Sector0Messages.ManualQuadrantInput;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.OpticMode;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.protocol.Sector0Messages.SeatAction;
import com.sector0.client.protocol.Sector0Messages.SeatActionKind;
import com.sector0.client.protocol.Sector0Messages.SeatOccupancy;
import com.sector0.client.protocol.Sector0Messages.SeatOccupantEntry;
import com.sector0.client.protocol.Sector0Messages.SmokeDeploy;
import com.sector0.client.protocol.Sector0Messages.SpotFeedback;
import com.sector0.client.protocol.Sector0Messages.SpotTargetRequest;
import com.sector0.client.protocol.Sector0Messages.VehicleDespawn;
import com.sector0.client.protocol.Sector0Messages.VehicleInput;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.protocol.Sector0Messages.ZoneHealthEntry;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.vfx.MuzzleBlastPool;
import java.util.ArrayList;
import java.util.List;
import java.util.Optional;
import net.minecraft.world.phys.Vec3;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.CsvSource;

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
			List.of(),
			0,
			new int[0],
			new int[0],
			new int[0],
			new float[0],
			0,
			0.0f,
			Optional.empty()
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

		// Outside 3.5m OBB surface reach (z=8.0 is 4.06m from Abrams rear hull z=3.94) -> no SeatAction emitted.
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 8.0)
				.enterExitPressed(true)
				.aimWorld(aim)
				.build(),
			1000L
		);
		assertTrue(sent.isEmpty());
		assertTrue(world.localSeat().isEmpty());
		assertTrue(controller.enterablePrompt().isEmpty());

		// Within 3.5m surface reach (z=6.5 -> 2.56m from rear hull) but looking AWAY (+Z) -> no prompt & no enter.
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 6.5)
				.lookDir(0.0f, 0.0f, 1.0f)
				.enterExitPressed(true)
				.aimWorld(new float[] {0.0f, 65.0f, 100.0f})
				.build(),
			1020L
		);
		assertTrue(sent.isEmpty());
		assertTrue(world.localSeat().isEmpty());
		assertTrue(controller.enterablePrompt().isEmpty());

		// Looking directly at Abrams within 3.5m -> prompt shown, F enters driver_main.
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 6.5)
				.aimWorld(aim)
				.build(),
			1040L
		);
		assertEquals("[E] Сесть в M1A2 SEPv3 Abrams", controller.enterablePrompt().orElseThrow());

		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 6.5)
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
		world.apply(new SeatOccupancy(VEHICLE_ID, List.of(new SeatOccupantEntry("driver_main", LOCAL_PLAYER_ID))), 1060L);

		// Cycle all 4 seats with ']': driver_main -> rcws_mg -> gunner_override -> commander_sight -> driver_main.
		String[] expectedCycle = {"rcws_mg", "gunner_override", "commander_sight", "driver_main"};
		long t = 1100L;
		for (String expectedSeat : expectedCycle) {
			sent.clear();
			controller.tick(
				InputSnapshot.builder()
					.localPlayerEntityId(LOCAL_PLAYER_ID)
					.playerPos(0.0, 64.0, 6.5)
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
			world.apply(new SeatOccupancy(VEHICLE_ID, List.of(new SeatOccupantEntry(expectedSeat, LOCAL_PLAYER_ID))), t);
		}

		// '[' reverses from driver_main -> commander_sight.
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 6.5)
				.cycleSeatPrevPressed(true)
				.aimWorld(aim)
				.build(),
			t
		);
		t += 50L;
		SeatAction prevMsg = assertInstanceOf(SeatAction.class, sent.getFirst());
		assertEquals(SeatActionKind.SWITCH_SEAT, prevMsg.kind());
		assertEquals("commander_sight", prevMsg.seatId());

		// Exit and verify Shift+F directly targets rcws_mg.
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 6.5)
				.enterExitPressed(true)
				.aimWorld(aim)
				.build(),
			t
		);
		t += 50L;
		assertTrue(world.localSeat().isEmpty());
		world.apply(new SeatOccupancy(VEHICLE_ID, List.of()), t);

		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 6.5)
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
		assertTrue(controller.isSeatConfirmationPending(),
			"must keep seatConfirmationPending true until SeatOccupancy confirms so client does not pre-teleport into hull");
		world.apply(new SeatOccupancy(VEHICLE_ID, List.of(new SeatOccupantEntry("rcws_mg", LOCAL_PLAYER_ID))), t + 50L);
		assertFalse(controller.isSeatConfirmationPending());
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
			List.of(),
			2,
			new int[0],
			new int[0],
			new int[0],
			new float[0],
			0,
			0.0f,
			Optional.empty()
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

	@Test
	void emitsEveryTickWithout49msSkipAndSupportsFreeLookAndThirdPersonScrollZoom() {
		ClientWorldState world = new ClientWorldState();
		world.apply(spawnAbrams(VEHICLE_ID, 0.0, 64.0, 0.0), 100L);
		world.setLocalSeat(VEHICLE_ID, "driver_main");

		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		OpticsState optics = new OpticsState();
		List<ClientMessage> sent = new ArrayList<>();
		VehicleInputController controller = new VehicleInputController(world, assets, optics, sent::add);
		controller.setLocalPlayerEntityId(LOCAL_PLAYER_ID);

		// 49 ms tick cadence must NEVER skip a tick (fixes 10 Hz turret stutter).
		float[] lockedAim = {15.0f, 66.0f, -180.0f};
		controller.tick(InputSnapshot.builder().localPlayerEntityId(LOCAL_PLAYER_ID).aimWorld(lockedAim).build(), 1000L);
		controller.tick(InputSnapshot.builder().localPlayerEntityId(LOCAL_PLAYER_ID).aimWorld(lockedAim).build(), 1049L);
		controller.tick(InputSnapshot.builder().localPlayerEntityId(LOCAL_PLAYER_ID).aimWorld(lockedAim).build(), 1098L);
		controller.tick(InputSnapshot.builder().localPlayerEntityId(LOCAL_PLAYER_ID).aimWorld(lockedAim).build(), 1147L);
		assertEquals(4, sent.size());

		// Free-Look (Alt) keeps aimWorld locked on previous target even while camera looks 180 deg behind.
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.freeLookHeld(true)
				.aimWorld(new float[] {-50.0f, 70.0f, 250.0f})
				.scrollZoomDelta(1)
				.build(),
			1196L
		);
		assertTrue(optics.isFreeLookActive());
		assertTrue(optics.thirdPersonOrbitDistM() < OpticsState.DEFAULT_THIRD_PERSON_DIST_M);
		VehicleInput freeLookMsg = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertEquals(lockedAim[0], freeLookMsg.aimWorld()[0], 1e-6f);
		assertEquals(lockedAim[2], freeLookMsg.aimWorld()[2], 1e-6f);

		// Scroll zoom bounds clamp cleanly to [4.8, 12.5] m.
		for (int i = 0; i < 20; i++) {
			optics.adjustThirdPersonZoom(1);
		}
		assertEquals(OpticsState.MIN_THIRD_PERSON_DIST_M, optics.thirdPersonOrbitDistM(), 1e-5f);
		for (int i = 0; i < 30; i++) {
			optics.adjustThirdPersonZoom(-1);
		}
		assertEquals(OpticsState.MAX_THIRD_PERSON_DIST_M, optics.thirdPersonOrbitDistM(), 1e-5f);

		// isLocalGunnerFirstPerson tracks gunner_primary on local vehicle only.
		assertFalse(optics.isLocalGunnerFirstPerson(VEHICLE_ID));
		optics.setFirstPersonOptics(true);
		assertTrue(optics.isLocalGunnerFirstPerson(VEHICLE_ID));
		assertFalse(optics.isLocalGunnerFirstPerson(VEHICLE_ID + 1));
	}

	@Test
	void rollsBackRejectedOrUnconfirmedSeatEntryAndPicksFreeSeatInMultiCrew() {
		ClientWorldState world = new ClientWorldState();
		world.apply(spawnAbrams(VEHICLE_ID, 0.0, 64.0, 0.0), 100L);
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		OpticsState optics = new OpticsState();
		List<ClientMessage> sent = new ArrayList<>();
		VehicleInputController controller = new VehicleInputController(world, assets, optics, sent::add);
		controller.setLocalPlayerEntityId(LOCAL_PLAYER_ID);

		float[] aim = {0.0f, 65.0f, -100.0f};

		// 1. Server silently ignores ENTER -> rolls back localSeat + optics after SEAT_CONFIRM_TIMEOUT_MS.
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 6.5)
				.enterExitPressed(true)
				.aimWorld(aim)
				.build(),
			1000L
		);
		assertTrue(world.localSeat().isPresent());
		optics.setFirstPersonOptics(true);
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 6.5)
				.aimWorld(aim)
				.build(),
			1000L + VehicleInputController.SEAT_CONFIRM_TIMEOUT_MS + 10L
		);
		assertTrue(world.localSeat().isEmpty());
		assertFalse(optics.firstPersonOptics());

		// 2. Another player (202) occupies driver_main -> pressing F picks first free seat (rcws_mg).
		world.apply(new SeatOccupancy(VEHICLE_ID, List.of(new SeatOccupantEntry("driver_main", 202))), 2000L);
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 6.5)
				.enterExitPressed(true)
				.aimWorld(aim)
				.build(),
			2050L
		);
		SeatAction secondCrewEnter = assertInstanceOf(SeatAction.class, sent.getFirst());
		assertEquals("rcws_mg", secondCrewEnter.seatId());

		// 3. Authoritative SeatOccupancy without local player immediately clears localSeat and optics.
		optics.setFirstPersonOptics(true);
		world.apply(new SeatOccupancy(VEHICLE_ID, List.of(new SeatOccupantEntry("driver_main", 202))), 2100L);
		assertTrue(world.localSeat().isEmpty());
		assertFalse(optics.firstPersonOptics());
	}

	@Test
	void blocksUltraCloseBlindBackTurnedBoardingAndKiaBoardingPrompt() {
		ClientWorldState world = new ClientWorldState();
		world.apply(spawnAbrams(VEHICLE_ID, 0.0, 64.0, 0.0), 100L);
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		OpticsState optics = new OpticsState();
		List<ClientMessage> sent = new ArrayList<>();
		VehicleInputController controller = new VehicleInputController(world, assets, optics, sent::add);
		controller.setLocalPlayerEntityId(LOCAL_PLAYER_ID);

		// Abrams rear hull is at z = +3.9375 m. Stand 0.5 m behind hull (z = 4.44 m) facing 180 deg away (+Z).
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 4.44)
				.lookDir(0.0f, 0.0f, 1.0f)
				.enterExitPressed(true)
				.aimWorld(new float[] {0.0f, 65.6f, 100.0f})
				.build(),
			1000L
		);
		assertTrue(controller.enterablePrompt().isEmpty(), "facing 180 deg away at 0.5m must NOT show boarding prompt");
		assertTrue(sent.isEmpty(), "facing 180 deg away at 0.5m must NOT send SeatAction ENTER");
		assertTrue(world.localSeat().isEmpty());

		// Also verify at 0.3 m from side flank (x = 2.10 m, flank at x = 1.80 m) facing away (+X).
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(2.10, 64.0, 0.0)
				.lookDir(1.0f, 0.0f, 0.0f)
				.enterExitPressed(true)
				.aimWorld(new float[] {100.0f, 65.6f, 0.0f})
				.build(),
			1050L
		);
		assertTrue(controller.enterablePrompt().isEmpty());
		assertTrue(sent.isEmpty());

		// Turning to face the hull at 0.5 m shows prompt cleanly.
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 4.44)
				.lookDir(0.0f, 0.0f, -1.0f)
				.aimWorld(new float[] {0.0f, 65.6f, -100.0f})
				.build(),
			1100L
		);
		assertTrue(controller.enterablePrompt().isPresent(), "facing hull at 0.5m should show boarding prompt");

		// KIA (DEAD) player facing hull directly within reach gets NO prompt and CANNOT send Enter.
		world.apply(medicalState(LOCAL_PLAYER_ID, LifeStateKind.DEAD), 1150L);
		assertTrue(controller.enterablePrompt().isEmpty(), "DEAD player must immediately lose boarding prompt");
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 4.44)
				.lookDir(0.0f, 0.0f, -1.0f)
				.explicitLookTargetVehicleId(VEHICLE_ID)
				.enterExitPressed(true)
				.aimWorld(new float[] {0.0f, 65.6f, -100.0f})
				.build(),
			1200L
		);
		assertTrue(controller.enterablePrompt().isEmpty(), "DEAD player must never show boarding prompt");
		assertTrue(sent.isEmpty(), "DEAD player must never send SeatAction ENTER");
		assertTrue(world.localSeat().isEmpty());

		// DOWNED player also cannot board or see prompt.
		world.apply(medicalState(LOCAL_PLAYER_ID, LifeStateKind.DOWNED), 1250L);
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 4.44)
				.lookDir(0.0f, 0.0f, -1.0f)
				.enterExitPressed(true)
				.aimWorld(new float[] {0.0f, 65.6f, -100.0f})
				.build(),
			1300L
		);
		assertTrue(controller.enterablePrompt().isEmpty());
		assertTrue(sent.isEmpty());
	}

	@Test
	void clampsAndResetsGunnerLeadDegrees() {
		OpticsState optics = new OpticsState();
		assertEquals(0.0f, optics.gunnerLeadYawDeg(), 1e-6f);
		assertEquals(0.0f, optics.gunnerLeadPitchDeg(), 1e-6f);

		optics.setFirstPersonOptics(true);
		optics.setGunnerLeadDeg(45.0f, -30.0f);
		assertEquals(18.0f, optics.gunnerLeadYawDeg(), 1e-6f);
		assertEquals(-12.0f, optics.gunnerLeadPitchDeg(), 1e-6f);

		optics.setGunnerLeadDeg(-120.0f, 99.0f);
		assertEquals(-18.0f, optics.gunnerLeadYawDeg(), 1e-6f);
		assertEquals(12.0f, optics.gunnerLeadPitchDeg(), 1e-6f);

		optics.setGunnerLeadDeg(Float.NaN, Float.POSITIVE_INFINITY);
		assertEquals(0.0f, optics.gunnerLeadYawDeg(), 1e-6f);
		assertEquals(0.0f, optics.gunnerLeadPitchDeg(), 1e-6f);

		// Leaving 1st-person optics resets lead to zero immediately.
		optics.setGunnerLeadDeg(9.5f, -4.25f);
		assertEquals(9.5f, optics.gunnerLeadYawDeg(), 1e-6f);
		assertEquals(-4.25f, optics.gunnerLeadPitchDeg(), 1e-6f);
		optics.setFirstPersonOptics(false);
		assertEquals(0.0f, optics.gunnerLeadYawDeg(), 1e-6f);
		assertEquals(0.0f, optics.gunnerLeadPitchDeg(), 1e-6f);

		// resetAll() also clears lead.
		optics.setFirstPersonOptics(true);
		optics.setGunnerLeadDeg(-11.0f, 6.0f);
		optics.resetAll();
		assertEquals(0.0f, optics.gunnerLeadYawDeg(), 1e-6f);
		assertEquals(0.0f, optics.gunnerLeadPitchDeg(), 1e-6f);
	}

	@Test
	void scalesScopeSensitivityDownAcross1x3x10xAndHandlesNonFiniteZoom() {
		double s1x = OpticsState.scopeSensitivityMultiplier(1.0f);
		double s3x = OpticsState.scopeSensitivityMultiplier(3.0f);
		double s10x = OpticsState.scopeSensitivityMultiplier(10.0f);

		assertTrue(s1x > 0.40 && s1x <= 0.55, "1x gunner scope must noticeably damp raw mouse speed, got " + s1x);
		assertTrue(s3x > 0.13 && s3x < 0.22, "3x scope must slow down further, got " + s3x);
		assertTrue(s10x > 0.04 && s10x < 0.08, "10x scope must allow fine long-range aiming, got " + s10x);
		assertTrue(s1x > s3x && s3x > s10x, "sensitivity must decrease monotonically with magnification");

		// Edge / non-finite values fall back safely to 1x damping without NaN/Inf.
		assertEquals(s1x, OpticsState.scopeSensitivityMultiplier(0.0f), 1e-9);
		assertEquals(s1x, OpticsState.scopeSensitivityMultiplier(-5.0f), 1e-9);
		assertEquals(s1x, OpticsState.scopeSensitivityMultiplier(Float.NaN), 1e-9);
	}

	@Test
	void scalesWeaponAdsSensitivityDownForSnipersAndHandlesEdgeValues() {
		double hip = OpticsState.weaponAdsSensitivityMultiplier(0.0f, 0.16f, 70.0f);
		double redDot = OpticsState.weaponAdsSensitivityMultiplier(1.0f, 0.85f, 70.0f);
		double pso4x = OpticsState.weaponAdsSensitivityMultiplier(1.0f, 0.28f, 70.0f);
		double pm8x = OpticsState.weaponAdsSensitivityMultiplier(1.0f, 0.16f, 70.0f);
		double halfAds8x = OpticsState.weaponAdsSensitivityMultiplier(0.5f, 0.16f, 70.0f);

		assertEquals(1.0, hip, 1e-9, "Hipfire sensitivity must remain untouched");
		assertTrue(redDot > 0.70 && redDot < 0.90, "1x red dot ADS should stay responsive, got " + redDot);
		assertTrue(pso4x > 0.15 && pso4x < 0.26, "4x PSO-1 sniper ADS must calm mouse speed, got " + pso4x);
		assertTrue(pm8x > 0.08 && pm8x < 0.15, "8x PM II sniper ADS must strongly damp mouse speed, got " + pm8x);
		assertTrue(hip > redDot && redDot > halfAds8x && halfAds8x > pso4x && pso4x > pm8x);
		assertTrue(Double.isFinite(OpticsState.weaponAdsSensitivityMultiplier(Float.NaN, Float.NaN, Float.NaN)));
	}

	@Test
	void supportsFourAmmoSlotsAndRepairEssIrSpotlightAndHunterKillerControls() throws Exception {
		ClientWorldState world = new ClientWorldState();
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		VehicleAssets abramsAssets = assets.get("m1a2_sepv3_abrams");

		// Register a synthetic 4-slot tank with IR spotlight to verify dynamic 4th ammo slot & U toggle.
		try (var in = VehicleAssetRegistry.class.getResourceAsStream(
			"/assets/sector0/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json"
		)) {
			String baseJson = new String(in.readAllBytes(), java.nio.charset.StandardCharsets.UTF_8);
			String fourSlotJson = baseJson
				.replace("\"id\": \"m1a2_sepv3_abrams\"", "\"id\": \"t55am_test\"")
				.replace("\"m908_he\"]", "\"m908_he\", \"m829a4\"]")
				.replace("\"has_ir_spotlight\": false", "\"has_ir_spotlight\": true");
			VehicleSpec fourSlotSpec = VehicleSpecLoader.parse(fourSlotJson);
			assets.put("t55am_test", new VehicleAssets(
				fourSlotSpec,
				abramsAssets.geo(),
				abramsAssets.leftLinkQuads(),
				abramsAssets.rightLinkQuads(),
				abramsAssets.textureId()
			));
		}

		// 1) Abrams: 3 ammo slots (slot 3 ignored), R repair toggle, H ESS toggle, C Hunter-Killer + LMB slew.
		world.apply(spawnAbrams(VEHICLE_ID, 0.0, 64.0, 0.0), 100L);
		world.setLocalSeat(VEHICLE_ID, "driver_main");
		OpticsState optics = new OpticsState();
		List<ClientMessage> sent = new ArrayList<>();
		VehicleInputController controller = new VehicleInputController(world, assets, optics, sent::add);
		controller.setLocalPlayerEntityId(LOCAL_PLAYER_ID);

		float[] gunAim = {0.0f, 65.0f, -150.0f};
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.ammoSlotRequested(3)
				.repairTogglePressed(true)
				.essTogglePressed(true)
				.irSpotlightTogglePressed(true)
				.aimWorld(gunAim)
				.build(),
			1000L
		);
		VehicleInput m1 = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertEquals(0, m1.selectedAmmoSlot(), "3-slot Abrams must reject slot index 3");
		assertTrue(m1.repairRequested(), "R must toggle repairRequested on");
		assertTrue(m1.essOn(), "H must toggle ESS on for has_ess=true Abrams");
		assertFalse(m1.irSpotlightOn(), "Abrams without has_ir_spotlight must not enable IR spotlight");

		// WASD drive input MUST NOT cancel repairRequested (mobility locked during repair; only R cancels).
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.forward(true)
				.left(true)
				.aimWorld(gunAim)
				.build(),
			1050L
		);
		VehicleInput m2 = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertTrue(m2.repairRequested(), "WASD drive input must NOT cancel repairRequested");

		// Pressing R a second time explicitly cancels repairRequested.
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.repairTogglePressed(true)
				.aimWorld(gunAim)
				.build(),
			1080L
		);
		VehicleInput m2Cancel = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertFalse(m2Cancel.repairRequested(), "pressing R again must cancel repairRequested");

		// Unacknowledged R tap auto-resets after REPAIR_ACK_TIMEOUT_MS (400 ms) so the next R works in 1 tap.
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.repairTogglePressed(true)
				.aimWorld(gunAim)
				.build(),
			1100L
		);
		assertTrue(controller.isRepairRequested());
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.aimWorld(gunAim)
				.build(),
			1100L + VehicleInputController.REPAIR_ACK_TIMEOUT_MS
		);
		assertFalse(controller.isRepairRequested(), "unacked repairRequested must auto-reset after 400 ms");

		// Server FLAG_REPAIRING transitioning true -> false also clears repairRequested.
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.repairTogglePressed(true)
				.aimWorld(gunAim)
				.build(),
			1600L
		);
		assertTrue(controller.isRepairRequested());
		world.apply(stateWithFlags(VEHICLE_ID, 23, Sector0Flags.FLAG_REPAIRING), 1620L);
		assertTrue(controller.isRepairRequested());
		world.apply(stateWithFlags(VEHICLE_ID, 24, 0), 1640L);
		assertFalse(controller.isRepairRequested(), "repairRequested must clear once server finishes repairing");

		// C toggles Hunter-Killer: main aimWorld stays held on gunAim while commanderAimWorld tracks new camera look;
		// LMB rising edge triggers commanderSlewRequested without firing main cannon.
		sent.clear();
		float[] spottedAim = {120.0f, 65.0f, -40.0f};
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.hunterKillerTogglePressed(true)
				.aimWorld(spottedAim)
				.build(),
			1700L
		);
		VehicleInput hkScan = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertTrue(hkScan.hunterKillerActive());
		assertTrue(optics.isHunterKillerActive());
		assertFalse(hkScan.commanderSlewRequested());
		assertEquals(gunAim[0], hkScan.aimWorld()[0], 1e-4f, "main turret aimWorld must stay locked during HK scan");
		assertEquals(spottedAim[0], hkScan.commanderAimWorld()[0], 1e-4f);

		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.firePrimary(true)
				.aimWorld(spottedAim)
				.build(),
			1750L
		);
		VehicleInput hkSlew = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertTrue(hkSlew.hunterKillerActive());
		assertTrue(hkSlew.commanderSlewRequested(), "LMB rising edge in Hunter-Killer must request turret slew");
		assertFalse(hkSlew.firePrimary(), "LMB in Hunter-Killer must slew instead of firing cannon");
		assertEquals(spottedAim[0], hkSlew.commanderAimWorld()[0], 1e-4f);

		// 2) 4-slot tank with IR spotlight accepts slot 3 and U toggle.
		world.apply(new VehicleSpawn(
			8, "t55am_test", new double[] {0.0, 64.0, 0.0},
			0f, 0f, 0f, 0f, 0f, 0f, 0f
		), 1800L);
		world.setLocalSeat(8, "driver_main");
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.ammoSlotRequested(3)
				.irSpotlightTogglePressed(true)
				.aimWorld(gunAim)
				.build(),
			1850L
		);
		VehicleInput t55Msg = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertEquals(3, t55Msg.selectedAmmoSlot(), "4-slot tank must accept ammo slot 3");
		assertTrue(t55Msg.irSpotlightOn(), "tank with has_ir_spotlight=true must toggle IR spotlight");

		// 3) QaControlState accepts ammoSlot 3 and all new QA pulses.
		QaControlState qa = new QaControlState();
		qa.apply(
			QaControlState.Command.builder()
				.ammoSlot(3)
				.repair(true)
				.ess(true)
				.hunterKiller(true)
				.commanderSlew(true)
				.irSpotlight(true)
				.build(),
			2000L
		);
		QaControlState.VehicleFrame vf = qa.sampleVehicleTick(2010L);
		assertEquals(3, vf.ammoSlot());
		assertTrue(vf.repair());
		assertTrue(vf.ess());
		assertTrue(vf.hunterKiller());
		assertTrue(vf.commanderSlew());
		assertTrue(vf.irSpotlight());
	}

	@Test
	void thirdPersonAimResolutionProjectsFarSmoothlyWithoutParallaxJitter() {
		Vec3 turretPivot = new Vec3(0.0, 66.25, 0.0);
		Vec3 orbitPivot = new Vec3(0.0, 67.5, 0.0);
		Vec3 movedServerPivot = new Vec3(0.0, 66.25, -1.0); // tank drove 1.0 m forward between client/server ticks

		// 1) Looking steeply down at flat ground (y=64) across 10, 15, 45, 88 deg:
		//    target must project far (~2000 m) so driving forward 1.0 m shifts server azimuth & elevation by < 0.05 deg.
		double[] downPitchesDeg = {10.0, 15.0, 45.0, 88.0};
		for (double downDeg : downPitchesDeg) {
			double rad = Math.toRadians(downDeg);
			Vec3 cleanDir = new Vec3(0.0, -Math.sin(rad), -Math.cos(rad)).normalize();
			double tGround = (orbitPivot.y - 64.0) / Math.sin(rad);
			Vec3 groundHit = orbitPivot.add(cleanDir.scale(tGround));

			Vec3 aimWorld = Sector0Keybinds.resolveThirdPersonAimWorld(turretPivot, cleanDir, groundHit);
			Vec3 fromClient = aimWorld.subtract(turretPivot);
			Vec3 fromServer = aimWorld.subtract(movedServerPivot);

			assertTrue(
				fromClient.length() > VehicleInputController.MAX_AIM_DISTANCE_M - 1.0,
				"3rd-person aim must project far (~2000 m) at downDeg=" + downDeg + ", dist=" + fromClient.length()
			);
			double azClient = Math.toDegrees(Math.atan2(-fromClient.x, -fromClient.z));
			double azServer = Math.toDegrees(Math.atan2(-fromServer.x, -fromServer.z));
			double elClient = Math.toDegrees(Math.atan2(fromClient.y, Math.hypot(fromClient.x, fromClient.z)));
			double elServer = Math.toDegrees(Math.atan2(fromServer.y, Math.hypot(fromServer.x, fromServer.z)));
			assertTrue(
				Math.abs(azServer - azClient) < 0.05,
				"azimuth shifted by " + Math.abs(azServer - azClient) + " deg on 1 m drive at downDeg=" + downDeg
			);
			assertTrue(
				Math.abs(elServer - elClient) < 0.05,
				"elevation shifted by " + Math.abs(elServer - elClient) + " deg on 1 m drive at downDeg=" + downDeg
			);
		}

		// 2) Smooth continuity across ground hits from 2 m to 33 m (uniform 0.5 deg pitch sweep across 6..18 m / old 12 m cliff).
		double prevPitchDeg = Double.NaN;
		for (double downDeg = 60.0; downDeg >= 6.0; downDeg -= 0.5) {
			double rad = Math.toRadians(downDeg);
			Vec3 cleanDir = new Vec3(0.0, -Math.sin(rad), -Math.cos(rad)).normalize();
			double tGround = (orbitPivot.y - 64.0) / Math.sin(rad);
			Vec3 groundHit = orbitPivot.add(cleanDir.scale(tGround));
			Vec3 aimWorld = Sector0Keybinds.resolveThirdPersonAimWorld(turretPivot, cleanDir, groundHit);
			Vec3 fromTurret = aimWorld.subtract(turretPivot);
			double pitchDeg = Math.toDegrees(Math.atan2(fromTurret.y, Math.hypot(fromTurret.x, fromTurret.z)));
			double yawDeg = Math.toDegrees(Math.atan2(-fromTurret.x, -fromTurret.z));
			assertEquals(0.0, yawDeg, 1e-3, "yaw must stay centered at downDeg=" + downDeg);
			if (Double.isFinite(prevPitchDeg)) {
				double jumpDeg = Math.abs(pitchDeg - prevPitchDeg);
				assertTrue(
					jumpDeg < 1.0,
					"discontinuity in 3rd-person aim pitch at downDeg=" + downDeg + ": prev=" + prevPitchDeg + " cur=" + pitchDeg + " jump=" + jumpDeg
				);
			}
			prevPitchDeg = pitchDeg;
		}

		// 3) Exact target convergence for hits at >= 18 m while still projecting far.
		Vec3 distantTarget = new Vec3(12.0, 65.5, -35.0);
		Vec3 lookDir = distantTarget.subtract(orbitPivot).normalize();
		Vec3 convergedAim = Sector0Keybinds.resolveThirdPersonAimWorld(turretPivot, lookDir, distantTarget);
		Vec3 expectedDir = distantTarget.subtract(turretPivot).normalize();
		Vec3 actualDir = convergedAim.subtract(turretPivot).normalize();
		double angleErrDeg = Math.toDegrees(Math.acos(Math.clamp(expectedDir.dot(actualDir), -1.0, 1.0)));
		assertTrue(angleErrDeg < 0.01, "target >= 18 m must converge exact direction, err=" + angleErrDeg);
		assertEquals(VehicleInputController.MAX_AIM_DISTANCE_M, convergedAim.subtract(turretPivot).length(), 0.5);
	}

	@Test
	void classifiesCupolaMgOpticsAsRcwsAcrossAllRussianCupolaMounts() {
		assertEquals(OpticsState.FirstPersonOpticRole.RCWS, OpticsState.classifyOpticRole("cupola_nsvt_sight"));
		assertEquals(OpticsState.FirstPersonOpticRole.RCWS, OpticsState.classifyOpticRole("cupola_dshkm_sight"));
		assertEquals(OpticsState.FirstPersonOpticRole.RCWS, OpticsState.classifyOpticRole("rcws_kord_sight"));
		assertEquals(OpticsState.FirstPersonOpticRole.RCWS, OpticsState.classifyOpticRole("rcws_crows_sight"));
		assertEquals(OpticsState.FirstPersonOpticRole.COMMANDER, OpticsState.classifyOpticRole("commander_kalina"));
		assertEquals(OpticsState.FirstPersonOpticRole.COMMANDER, OpticsState.classifyOpticRole("commander_peri_r17"));
		assertEquals(OpticsState.FirstPersonOpticRole.COMMANDER, OpticsState.classifyOpticRole("commander_tkn3"));
		assertEquals(OpticsState.FirstPersonOpticRole.COMMANDER, OpticsState.classifyOpticRole("commander_tkn1"));
	}

	@ParameterizedTest
	@CsvSource({
		"m1a2_sepv3_abrams, true",
		"t90m_proryv,       true",
		"leopard_2a7v,      true",
		"t72b3,             false",
		"t55am,             false"
	})
	void gatesHunterKillerByPanoramicCommanderFlirOrLrfCapability(String specId, boolean expectedHk) {
		ClientWorldState world = new ClientWorldState();
		world.apply(new VehicleSpawn(20, specId, new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f), 100L);
		world.setLocalSeat(20, "driver_main");

		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		OpticsState optics = new OpticsState();
		List<ClientMessage> sent = new ArrayList<>();
		VehicleInputController controller = new VehicleInputController(world, assets, optics, sent::add);
		controller.setLocalPlayerEntityId(LOCAL_PLAYER_ID);

		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.hunterKillerTogglePressed(true)
				.aimWorld(new float[] {0.0f, 65.0f, -150.0f})
				.build(),
			1000L
		);
		VehicleInput msg = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertEquals(expectedHk, controller.isHunterKillerActive(), "HK controller gate mismatch for " + specId);
		assertEquals(expectedHk, msg.hunterKillerActive(), "HK packet flag mismatch for " + specId);
		assertEquals(expectedHk, optics.isHunterKillerActive(), "HK optics state mismatch for " + specId);
	}

	@Test
	void handlesT55AmFourSlotAmmoSwitchingAndLeopardNoRcwsWithoutNpe() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		ClientWorldState world = new ClientWorldState();
		OpticsState optics = new OpticsState();
		List<ClientMessage> sent = new ArrayList<>();
		VehicleInputController controller = new VehicleInputController(world, assets, optics, sent::add);
		controller.setLocalPlayerEntityId(LOCAL_PLAYER_ID);

		// 1) T-55AM accepts all 4 real shell slots (0..3) and rejects out-of-range slot 4.
		world.apply(new VehicleSpawn(31, "t55am", new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f), 100L);
		world.setLocalSeat(31, "driver_main");
		for (int slot = 0; slot < 4; slot++) {
			sent.clear();
			controller.tick(
				InputSnapshot.builder()
					.localPlayerEntityId(LOCAL_PLAYER_ID)
					.ammoSlotRequested(slot)
					.aimWorld(new float[] {0.0f, 65.0f, -120.0f})
					.build(),
				1000L + slot * 50L
			);
			VehicleInput msg = assertInstanceOf(VehicleInput.class, sent.getLast());
			assertEquals(slot, msg.selectedAmmoSlot(), "T-55AM must accept ammo slot " + slot);
		}
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.ammoSlotRequested(4)
				.aimWorld(new float[] {0.0f, 65.0f, -120.0f})
				.build(),
			1250L
		);
		assertEquals(3, assertInstanceOf(VehicleInput.class, sent.getLast()).selectedAmmoSlot(),
			"T-55AM must ignore slot index 4");

		// 2) Leopard 2A7V has NO RCWS seat (only 3 seats): Shift+F falls back cleanly to driver_main & cycles 3 seats with zero NPE.
		world.clear();
		world.apply(new VehicleSpawn(32, "leopard_2a7v", new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f), 2000L);
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(0.0, 64.0, 6.2)
				.lookDir(0.0f, 0.0f, -1.0f)
				.shiftHeld(true)
				.enterExitPressed(true)
				.aimWorld(new float[] {0.0f, 65.0f, -100.0f})
				.build(),
			2050L
		);
		SeatAction leoEnter = assertInstanceOf(SeatAction.class, sent.getFirst());
		assertEquals("driver_main", leoEnter.seatId(), "Leopard 2A7V Shift+F without RCWS must fall back to driver_main");
		world.apply(new SeatOccupancy(32, List.of(new SeatOccupantEntry("driver_main", LOCAL_PLAYER_ID))), 2080L);

		String[] leoCycle = {"gunner_override", "commander_sight", "driver_main"};
		long t = 2100L;
		for (String expectedSeat : leoCycle) {
			sent.clear();
			controller.tick(
				InputSnapshot.builder()
					.localPlayerEntityId(LOCAL_PLAYER_ID)
					.cycleSeatNextPressed(true)
					.opticsTogglePressed(true)
					.aimWorld(new float[] {0.0f, 65.0f, -100.0f})
					.build(),
				t
			);
			t += 50L;
			assertEquals(expectedSeat, assertInstanceOf(SeatAction.class, sent.getFirst()).seatId());
			world.apply(new SeatOccupancy(32, List.of(new SeatOccupantEntry(expectedSeat, LOCAL_PLAYER_ID))), t);
		}
	}

	private static void assertOpticsAndSeatCleared(ClientWorldState world, OpticsState optics, OpticDef optic) {
		assertFalse(optics.firstPersonOptics());
		assertEquals(OpticMode.NORMAL, optics.opticMode());
		assertFalse(optics.isFlirActive());
		assertFalse(optics.isNvgActive());
		assertEquals(1.0f, optics.fovDivisor(optic), 1e-6f);
		assertTrue(world.localSeat().isEmpty());
	}

	@Test
	void pureArtilleryQuadrantHelpersCycleChargeSalvoArcAndFineSteps() {
		// SPG propellant charge cycle: AUTO (0xFF) -> C1 (0) -> C2 (1) -> C3 (2) -> AUTO (0xFF).
		assertEquals(0, VehicleInputController.cycleChargeIndex(VehicleInputController.CHARGE_AUTO, 3));
		assertEquals(1, VehicleInputController.cycleChargeIndex(0, 3));
		assertEquals(2, VehicleInputController.cycleChargeIndex(1, 3));
		assertEquals(VehicleInputController.CHARGE_AUTO, VehicleInputController.cycleChargeIndex(2, 3));
		assertEquals(VehicleInputController.CHARGE_AUTO, VehicleInputController.cycleChargeIndex(0, 0));

		// MLRS salvo presets cycle with wraparound.
		List<Integer> gradPresets = List.of(1, 6, 12, 20, 40);
		assertEquals(6, VehicleInputController.cycleSalvoPreset(1, gradPresets));
		assertEquals(12, VehicleInputController.cycleSalvoPreset(6, gradPresets));
		assertEquals(1, VehicleInputController.cycleSalvoPreset(40, gradPresets));
		assertEquals(1, VehicleInputController.cycleSalvoPreset(99, gradPresets));

		// Indirect arc toggle respects allowHighAngle capability.
		assertEquals(VehicleInputController.ARC_HIGH, VehicleInputController.toggleArc(VehicleInputController.ARC_LOW, true));
		assertEquals(VehicleInputController.ARC_LOW, VehicleInputController.toggleArc(VehicleInputController.ARC_HIGH, true));
		assertEquals(VehicleInputController.ARC_LOW, VehicleInputController.toggleArc(VehicleInputController.ARC_LOW, false));

		// Arrow quadrant step: 0.5 deg normal, 0.1 deg while Shift is held.
		assertEquals(Math.toRadians(0.5), VehicleInputController.quadrantStepRadians(1, false), 1e-6);
		assertEquals(Math.toRadians(-0.5), VehicleInputController.quadrantStepRadians(-1, false), 1e-6);
		assertEquals(Math.toRadians(0.1), VehicleInputController.quadrantStepRadians(1, true), 1e-6);
		assertEquals(Math.toRadians(-0.1), VehicleInputController.quadrantStepRadians(-1, true), 1e-6);
		assertEquals(0.0f, VehicleInputController.quadrantStepRadians(0, false), 1e-6f);
	}

	@Test
	void wiresArtilleryMlrsDeployPodReloadQuadrantAndSpotCooldownPackets() {
		ClientWorldState world = new ClientWorldState();
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		OpticsState optics = new OpticsState();
		List<ClientMessage> sent = new ArrayList<>();
		VehicleInputController controller = new VehicleInputController(world, assets, optics, sent::add);
		controller.setLocalPlayerEntityId(LOCAL_PLAYER_ID);

		// 1) On-foot spot (X / MMB) works without being seated, respects cooldown from SpotFeedback.
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.eyePos(1.0, 65.6, 2.0)
				.lookDir(0.0f, 0.0f, -1.0f)
				.spotTargetPressed(true)
				.build(),
			1000L
		);
		SpotTargetRequest footSpot = assertInstanceOf(SpotTargetRequest.class, sent.getFirst());
		assertEquals(1.0, footSpot.eyePos()[0], 1e-6);
		assertEquals(0, footSpot.flags(), "on-foot spot should carry flags=0");

		// Server responds with 5.0 s cooldown -> pressing again during cooldown must NOT spam packets.
		world.apply(new SpotFeedback(true, 5.0f, Optional.of(99), Optional.of(new double[] {10, 64, -80})), 1050L);
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.eyePos(1.0, 65.6, 2.0)
				.lookDir(0.0f, 0.0f, -1.0f)
				.spotTargetPressed(true)
				.build(),
			2000L
		);
		assertTrue(sent.isEmpty(), "spot pressed during active cooldown must be suppressed locally");
		assertEquals(5.0f, controller.spotCooldownRemainingS(2000L), 0.05f);
		assertEquals(3.0f, controller.spotCooldownRemainingS(4000L), 0.05f);

		// Once cooldown expires at 7000L -> spot packet is allowed again (while seated & in optics!).
		world.apply(new VehicleSpawn(40, "pzh_2000", new double[] {0, 64, 0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f), 5000L);
		world.setLocalSeat(40, "driver_main");
		optics.setFirstPersonOptics(true);
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.eyePos(0.0, 66.5, 0.0)
				.lookDir(0.0f, 0.1f, -1.0f)
				.spotTargetPressed(true)
				.build(),
			7100L
		);
		SpotTargetRequest opticsSpot = sent.stream()
			.filter(SpotTargetRequest.class::isInstance)
			.map(SpotTargetRequest.class::cast)
			.findFirst()
			.orElseThrow();
		assertEquals(3, opticsSpot.flags(), "seated 1st-person optics spot should set seated|optics bits");

		// 2) PzH 2000: DeployKind.NONE ignores N; podReload==null ignores O; Y cycles charge, J toggles arc, arrows step 0.5/0.1 deg.
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.deployTogglePressed(true)
				.podReloadPressed(true)
				.indirectChargeCyclePressed(true)
				.indirectArcTogglePressed(true)
				.quadrantAzimuthStep(1)
				.quadrantElevationStep(1)
				.build(),
			7150L
		);
		assertFalse(sent.stream().anyMatch(DeployToggle.class::isInstance), "PzH 2000 (DeployKind.NONE) must not send DeployToggle");
		assertFalse(sent.stream().anyMatch(IndirectFireOrder.class::isInstance), "PzH 2000 must not send pod reload order");
		ManualQuadrantInput pzhQuad = sent.stream()
			.filter(ManualQuadrantInput.class::isInstance)
			.map(ManualQuadrantInput.class::cast)
			.findFirst()
			.orElseThrow();
		assertEquals(40, pzhQuad.vehicleId());
		assertEquals(0, pzhQuad.chargeIndex(), "first Y press from AUTO selects C1 (0)");
		assertEquals(VehicleInputController.ARC_HIGH, pzhQuad.arc(), "J press toggles LOW -> HIGH");
		assertEquals((float) Math.toRadians(0.5), pzhQuad.azimuthDeltaRad(), 1e-5f);
		assertEquals((float) Math.toRadians(0.5), pzhQuad.elevationDeltaRad(), 1e-5f);

		// Fine quadrant trim with Shift held -> 0.1 deg step.
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.shiftHeld(true)
				.quadrantAzimuthStep(-1)
				.quadrantElevationStep(-1)
				.build(),
			7200L
		);
		ManualQuadrantInput pzhFine = sent.stream()
			.filter(ManualQuadrantInput.class::isInstance)
			.map(ManualQuadrantInput.class::cast)
			.findFirst()
			.orElseThrow();
		assertEquals((float) Math.toRadians(-0.1), pzhFine.azimuthDeltaRad(), 1e-5f);
		assertEquals((float) Math.toRadians(-0.1), pzhFine.elevationDeltaRad(), 1e-5f);

		// 3) BM-21 Grad: N sends DeployToggle(true -> false when EXT_FLAG_DEPLOYED), O sends ACTION_RELOAD_POD=2, Y cycles salvo presets, J no-ops (allowHighAngle=false).
		world.apply(new VehicleSpawn(41, "bm21_grad", new double[] {0, 64, 0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f), 7250L);
		world.setLocalSeat(41, "driver_main");
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.deployTogglePressed(true)
				.podReloadPressed(true)
				.indirectChargeCyclePressed(true)
				.indirectArcTogglePressed(true)
				.build(),
			7300L
		);
		DeployToggle gradDeploy = sent.stream().filter(DeployToggle.class::isInstance)
			.map(DeployToggle.class::cast).findFirst().orElseThrow();
		assertEquals(41, gradDeploy.vehicleId());
		assertTrue(gradDeploy.deploy(), "mobile Grad N press must request deploy=true");
		IndirectFireOrder gradReload = sent.stream().filter(IndirectFireOrder.class::isInstance)
			.map(IndirectFireOrder.class::cast).findFirst().orElseThrow();
		assertEquals(41, gradReload.vehicleId());
		assertEquals(VehicleInputController.ACTION_RELOAD_POD, gradReload.action());
		ManualQuadrantInput gradQuad = sent.stream().filter(ManualQuadrantInput.class::isInstance)
			.map(ManualQuadrantInput.class::cast).findFirst().orElseThrow();
		assertEquals(6, gradQuad.salvoCount(), "first Y press on Grad cycles salvo preset 1 -> 6");
		assertEquals(VehicleInputController.ARC_HIGH, gradQuad.arc(), "Grad allowHighAngle=true must toggle to ARC_HIGH");

		// When server reports EXT_FLAG_DEPLOYED, pressing N sends deploy=false (stow).
		VehicleState gradDeployed = new VehicleState(
			41, 10, new double[] {0, 64, 0}, new float[3], 0f, 0f, 0f, 0f, 0f, 0f, 0f,
			(byte) 0, 800f, new float[0], new float[0], 0f, 0f, 0f, 0f, new float[1],
			Optional.empty(), 1f, Optional.empty(), 0, 0, 0, 40, 0, 2, 0b1011, List.of(),
			0, new int[] {40}, new int[0], new int[0], new float[0], 0, 0f, Optional.empty(),
			0L, Sector0Flags.EXT_FLAG_DEPLOYED, 1.0f, 0.0f, 0.0f, 0, 0
		);
		world.apply(gradDeployed, 7350L);
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.deployTogglePressed(true)
				.build(),
			7400L
		);
		DeployToggle gradStow = sent.stream().filter(DeployToggle.class::isInstance)
			.map(DeployToggle.class::cast).findFirst().orElseThrow();
		assertFalse(gradStow.deploy(), "deployed Grad N press must request deploy=false");

		// 4) Abrams MBT (indirectFire==null, deploy==null): N/O/Y/J/Arrows emit zero artillery messages.
		world.apply(spawnAbrams(VEHICLE_ID, 0.0, 64.0, 0.0), 7450L);
		world.setLocalSeat(VEHICLE_ID, "driver_main");
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.deployTogglePressed(true)
				.podReloadPressed(true)
				.indirectChargeCyclePressed(true)
				.indirectArcTogglePressed(true)
				.quadrantAzimuthStep(1)
				.quadrantElevationStep(1)
				.build(),
			7500L
		);
		assertFalse(sent.stream().anyMatch(DeployToggle.class::isInstance));
		assertFalse(sent.stream().anyMatch(IndirectFireOrder.class::isInstance));
		assertFalse(sent.stream().anyMatch(ManualQuadrantInput.class::isInstance));
	}

	@Test
	void cyclesThreeStateVehicleCameraForCabSeatsAndClampsOffNonCabSeats() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		VehicleAssets grad = assets.get("bm21_grad");
		VehicleAssets himars = assets.get("m142_himars");
		VehicleAssets abrams = assets.get("m1a2_sepv3_abrams");

		assertTrue(OpticsState.hasCabInterior(grad, grad.spec().findSeat("driver_main").orElseThrow()));
		assertTrue(OpticsState.hasCabInterior(grad, grad.spec().findSeat("commander_sight").orElseThrow()));
		assertFalse(OpticsState.hasCabInterior(grad, grad.spec().findSeat("gunner_override").orElseThrow()));
		assertTrue(OpticsState.hasCabInterior(himars, himars.spec().findSeat("driver_main").orElseThrow()));
		assertTrue(OpticsState.hasCabInterior(himars, himars.spec().findSeat("gunner_override").orElseThrow()));
		assertTrue(OpticsState.hasCabInterior(himars, himars.spec().findSeat("commander_sight").orElseThrow()));
		assertFalse(OpticsState.hasCabInterior(abrams, abrams.spec().findSeat("driver_main").orElseThrow()));

		OpticsState optics = new OpticsState();
		assertEquals(OpticsState.VehicleCameraMode.THIRD_PERSON_BACK, optics.vehicleCameraMode());
		assertFalse(optics.isFirstPersonCab());
		assertFalse(optics.isNonAimingCameraMode());

		// Cabbed vehicle cycles BACK -> FRONT -> CAB -> BACK.
		assertEquals(OpticsState.VehicleCameraMode.THIRD_PERSON_FRONT, optics.cycleVehicleCameraMode(true));
		assertFalse(optics.isFirstPersonCab());
		assertTrue(optics.isNonAimingCameraMode());

		assertEquals(OpticsState.VehicleCameraMode.FIRST_PERSON_CAB, optics.cycleVehicleCameraMode(true));
		assertTrue(optics.isFirstPersonCab());
		assertTrue(optics.isNonAimingCameraMode());

		assertEquals(OpticsState.VehicleCameraMode.THIRD_PERSON_BACK, optics.cycleVehicleCameraMode(true));
		assertFalse(optics.isFirstPersonCab());
		assertFalse(optics.isNonAimingCameraMode());

		// Non-cab vehicle cycles BACK -> FRONT -> BACK (never enters FIRST_PERSON_CAB).
		assertEquals(OpticsState.VehicleCameraMode.THIRD_PERSON_FRONT, optics.cycleVehicleCameraMode(false));
		assertEquals(OpticsState.VehicleCameraMode.THIRD_PERSON_BACK, optics.cycleVehicleCameraMode(false));

		// Clamp drops FIRST_PERSON_CAB back to THIRD_PERSON_BACK when switching to non-cab seat.
		optics.cycleVehicleCameraMode(true);
		optics.cycleVehicleCameraMode(true);
		assertEquals(OpticsState.VehicleCameraMode.FIRST_PERSON_CAB, optics.vehicleCameraMode());
		optics.clampVehicleCameraMode(false);
		assertEquals(OpticsState.VehicleCameraMode.THIRD_PERSON_BACK, optics.vehicleCameraMode());

		// Switching from Grad driver_main (cab) to gunner_override (launcher_turntable) clamps automatically,
		// and FIRST_PERSON_CAB / THIRD_PERSON_FRONT lock aimWorld like free-look so launcher never swings.
		ClientWorldState world = new ClientWorldState();
		world.apply(new VehicleSpawn(51, "bm21_grad", new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f), 100L);
		world.setLocalSeat(51, "driver_main");
		List<ClientMessage> sent = new ArrayList<>();
		VehicleInputController controller = new VehicleInputController(world, assets, optics, sent::add);
		controller.setLocalPlayerEntityId(LOCAL_PLAYER_ID);

		float[] initialAim = {0.0f, 68.0f, -300.0f};
		controller.tick(
			InputSnapshot.builder().localPlayerEntityId(LOCAL_PLAYER_ID).aimWorld(initialAim).build(),
			1000L
		);
		optics.cycleVehicleCameraMode(true); // FRONT
		sent.clear();
		controller.tick(
			InputSnapshot.builder().localPlayerEntityId(LOCAL_PLAYER_ID).aimWorld(new float[] {80.0f, 70.0f, 200.0f}).build(),
			1050L
		);
		VehicleInput frontMsg = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertEquals(initialAim[0], frontMsg.aimWorld()[0], 1e-5f);
		assertEquals(initialAim[2], frontMsg.aimWorld()[2], 1e-5f);

		optics.cycleVehicleCameraMode(true); // CAB
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.scrollZoomDelta(1)
				.aimWorld(new float[] {-90.0f, 75.0f, 150.0f})
				.build(),
			1100L
		);
		VehicleInput cabMsg = assertInstanceOf(VehicleInput.class, sent.getLast());
		assertEquals(initialAim[0], cabMsg.aimWorld()[0], 1e-5f);
		assertEquals(initialAim[2], cabMsg.aimWorld()[2], 1e-5f);
		assertEquals(OpticsState.DEFAULT_THIRD_PERSON_DIST_M, optics.thirdPersonOrbitDistM(), 1e-5f,
			"scroll in FIRST_PERSON_CAB must not change 3rd-person orbit zoom");

		// Switch seat to gunner_override -> clamps FIRST_PERSON_CAB -> THIRD_PERSON_BACK.
		controller.tick(
			InputSnapshot.builder().localPlayerEntityId(LOCAL_PLAYER_ID).cycleSeatNextPressed(true).build(),
			1150L
		);
		assertEquals("gunner_override", world.localSeat().orElseThrow().seatId());
		assertEquals(OpticsState.VehicleCameraMode.THIRD_PERSON_BACK, optics.vehicleCameraMode());

		// Exit resets camera mode to THIRD_PERSON_BACK.
		optics.cycleVehicleCameraMode(false); // FRONT
		assertEquals(OpticsState.VehicleCameraMode.THIRD_PERSON_FRONT, optics.vehicleCameraMode());
		controller.tick(
			InputSnapshot.builder().localPlayerEntityId(LOCAL_PLAYER_ID).enterExitPressed(true).build(),
			1200L
		);
		assertEquals(OpticsState.VehicleCameraMode.THIRD_PERSON_BACK, optics.vehicleCameraMode());
	}

	@Test
	void enforcesCabDoorOpenThenRmbBoardAndAutoCloseOnExitWithHonestPrompts() {
		ClientWorldState world = new ClientWorldState();
		world.apply(new VehicleSpawn(61, "bm21_grad", new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f), 100L);
		world.apply(spawnAbrams(62, 20.0, 64.0, 0.0), 100L);

		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		OpticsState optics = new OpticsState();
		List<ClientMessage> sent = new ArrayList<>();
		VehicleInputController controller = new VehicleInputController(world, assets, optics, sent::add);
		controller.setLocalPlayerEntityId(LOCAL_PLAYER_ID);
		controller.setKeyLabels("E", "F");

		var grad = world.vehicle(61).orElseThrow();
		assertTrue(VehicleInputController.hasCabDoors(assets.get("bm21_grad")));
		assertTrue(VehicleInputController.hasCabDoors(assets.get("m142_himars")));
		assertFalse(VehicleInputController.hasCabDoors(assets.get("m1a2_sepv3_abrams")));

		// Non-cab vehicle reflects custom enterExit keybind label [E].
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(20.0, 64.0, 6.0)
				.explicitLookTargetVehicleId(62)
				.build(),
			500L
		);
		assertEquals("[E] Сесть в M1A2 SEPv3 Abrams", controller.enterablePrompt().orElseThrow());

		// Standing on LEFT side of Grad (-X hull = driver side), door closed: prompt asks [F] Open Door, RMB blocked!
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(-2.5, 64.0, -1.5)
				.explicitLookTargetVehicleId(61)
				.rmbBoardPressed(true)
				.build(),
			1000L
		);
		assertTrue(sent.isEmpty(), "closed cab door must block RMB boarding");
		assertTrue(world.localSeat().isEmpty());
		assertEquals("[F] Открыть дверь", controller.enterablePrompt().orElseThrow());
		assertFalse(grad.isCabDoorOpen(true));

		// Press F (cabDoorsPressed) -> left door opens, prompt switches to [ПКМ] Сесть (Водитель) | [F] Закрыть дверь.
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(-2.5, 64.0, -1.5)
				.explicitLookTargetVehicleId(61)
				.cabDoorsPressed(true)
				.build(),
			1050L
		);
		assertTrue(grad.isCabDoorOpen(true));
		assertFalse(grad.isCabDoorOpen(false));
		assertTrue(controller.consumePendingCabDoorSound());
		assertEquals("[ПКМ] Сесть (Водитель) | [F] Закрыть дверь", controller.enterablePrompt().orElseThrow());
		assertEquals("[E] Сесть (Водитель) | [F] Закрыть дверь", controller.enterablePrompt(true).orElseThrow(),
			"holding tactical_radio must advertise [E] boarding instead of [ПКМ]");
		assertTrue(sent.isEmpty(), "opening door must not board on same tick");

		// Press RMB while open -> boards driver_main AND immediately commands left door closed!
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(-2.5, 64.0, -1.5)
				.explicitLookTargetVehicleId(61)
				.rmbBoardPressed(true)
				.build(),
			1100L
		);
		SeatAction enterLeft = assertInstanceOf(SeatAction.class, sent.getFirst());
		assertEquals(SeatActionKind.ENTER, enterLeft.kind());
		assertEquals("driver_main", enterLeft.seatId());
		assertFalse(grad.leftDoorTargetOpen(), "boarding via open cab door must immediately close the door");
		assertFalse(controller.consumePendingCabDoorSound(),
			"boarding must not emit duplicate HATCH_CLANK (Sector0AudioEngine.checkSeatTransition plays it)");
		world.apply(new SeatOccupancy(61, List.of(new SeatOccupantEntry("driver_main", LOCAL_PLAYER_ID))), 1120L);

		// Press F inside cab -> toggles driver's left door open/closed.
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.cabDoorsPressed(true)
				.build(),
			1200L
		);
		assertTrue(grad.leftDoorTargetOpen());
		assertTrue(controller.consumePendingCabDoorSound());

		// Contextual inside-cab door prompt: only in FIRST_PERSON_CAB when looking toward own side door (> 35 deg left / < -35 deg right).
		VehicleAssets gradAssets = assets.get("bm21_grad");
		var driverSeat = gradAssets.spec().findSeat("driver_main").orElseThrow();
		var commanderSeat = gradAssets.spec().findSeat("commander_sight").orElseThrow();
		optics.setVehicleCameraMode(OpticsState.VehicleCameraMode.THIRD_PERSON_BACK);
		assertTrue(VehicleInputController.computeInsideCabDoorPrompt(grad, gradAssets, driverSeat, optics, 60.0f, "F").isEmpty());
		optics.setVehicleCameraMode(OpticsState.VehicleCameraMode.FIRST_PERSON_CAB);
		assertTrue(VehicleInputController.computeInsideCabDoorPrompt(grad, gradAssets, driverSeat, optics, 10.0f, "F").isEmpty(),
			"looking straight ahead must not show side door prompt");
		assertEquals("[F] Закрыть дверь",
			VehicleInputController.computeInsideCabDoorPrompt(grad, gradAssets, driverSeat, optics, 50.0f, "F").orElseThrow());
		grad.setCabDoorOpen(true, false);
		assertEquals("[F] Открыть дверь",
			VehicleInputController.computeInsideCabDoorPrompt(grad, gradAssets, driverSeat, optics, 50.0f, "F").orElseThrow());
		assertTrue(VehicleInputController.computeInsideCabDoorPrompt(grad, gradAssets, driverSeat, optics, -50.0f, "F").isEmpty(),
			"driver looking right away from left door must not show prompt");
		assertEquals("[F] Открыть дверь",
			VehicleInputController.computeInsideCabDoorPrompt(grad, gradAssets, commanderSeat, optics, -50.0f, "F").orElseThrow());
		assertTrue(VehicleInputController.computeInsideCabDoorPrompt(grad, gradAssets, commanderSeat, optics, 50.0f, "F").isEmpty());

		// Exterior Grad gunner_override (parent_bone=launcher_turntable) cannot toggle cab doors!
		world.setLocalSeat(61, "gunner_override");
		grad.setCabDoorOpen(true, false);
		controller.tick(
			InputSnapshot.builder().localPlayerEntityId(LOCAL_PLAYER_ID).cabDoorsPressed(true).build(),
			1500L
		);
		assertFalse(grad.leftDoorTargetOpen(), "exterior gunner_override seat must not toggle cab doors");
		world.setLocalSeat(61, "driver_main");

		// Door-first cab exit: pressing E while driver's left door is CLOSED must NOT exit and must show [F] Сначала откройте дверь!
		grad.setCabDoorOpen(true, false);
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.enterExitPressed(true)
				.build(),
			2000L
		);
		assertTrue(world.localSeat().isPresent(), "pressing E with closed cab door must NOT exit vehicle");
		assertFalse(sent.stream().anyMatch(SeatAction.class::isInstance), "closed cab door must not send SeatAction EXIT");
		assertEquals("[F] Сначала откройте дверь",
			VehicleInputController.computeInsideCabDoorPrompt(grad, gradAssets, driverSeat, optics, 0.0f, "F", true, 2050L).orElseThrow());
		assertTrue(VehicleInputController.computeInsideCabDoorPrompt(grad, gradAssets, driverSeat, optics, 0.0f, "F", true, 3700L).isEmpty(),
			"exit hint must expire after 1.6 s");

		// Press F to open left door -> hint clears and pressing E now exits strictly on hull-local LEFT (-X) beside cab, leaving door open!
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.cabDoorsPressed(true)
				.build(),
			2100L
		);
		assertTrue(grad.isCabDoorOpen(true));
		assertTrue(controller.consumePendingCabDoorSound());
		assertTrue(VehicleInputController.computeInsideCabDoorPrompt(grad, gradAssets, driverSeat, optics, 0.0f, "F", true, 2120L).isEmpty());
		grad.stepDoorAnimations(0.45f, 2550L);
		assertTrue(grad.leftDoorProgress() > 0.70f, "manual open impulse should swing door wide open");

		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.enterExitPressed(true)
				.build(),
			2600L
		);
		assertTrue(world.localSeat().isEmpty(), "pressing E with open cab door must exit cleanly");
		SeatAction exitLeft = assertInstanceOf(SeatAction.class, sent.getFirst());
		assertEquals(SeatActionKind.EXIT, exitLeft.kind());
		double[] driverExitPos = controller.consumePendingExitPos().orElseThrow();
		assertTrue(driverExitPos[0] < -2.0, "driver_main must exit on hull-local LEFT (-X), got x=" + driverExitPos[0]);
		assertEquals(-19.5 / 16.0, driverExitPos[2], 1e-4, "driver_main exit Z must align with cab seat Z");
		assertTrue(grad.isCabDoorOpen(true), "exited cab door must remain open (unlatched, no forced auto-close)");
		grad.stepDoorAnimations(0.40f, 4500L);
		assertTrue(grad.leftDoorProgress() > 0.50f, "open cab door stays open on level parked truck until bumped/closed or driven");
		grad.setCabDoorOpen(true, false);
		grad.stepDoorAnimations(0.40f, 4900L);
		assertEquals(0.0f, grad.leftDoorProgress(), 1e-5f);
		assertTrue(grad.consumePendingDoorSlamSound(), "manual door close reaching latch must trigger slam clank");

		// Standing on RIGHT side of Grad (+X hull = commander side): F opens door_right, RMB boards commander_sight!
		world.apply(new SeatOccupancy(61, List.of()), 5000L);
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(2.5, 64.0, -1.5)
				.explicitLookTargetVehicleId(61)
				.cabDoorsPressed(true)
				.build(),
			5050L
		);
		assertTrue(grad.isCabDoorOpen(false));
		assertFalse(grad.isCabDoorOpen(true));
		assertEquals("[ПКМ] Сесть (Командир) | [F] Закрыть дверь", controller.enterablePrompt().orElseThrow());

		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(2.5, 64.0, -1.5)
				.explicitLookTargetVehicleId(61)
				.rmbBoardPressed(true)
				.build(),
			5100L
		);
		SeatAction enterRight = assertInstanceOf(SeatAction.class, sent.getFirst());
		assertEquals(SeatActionKind.ENTER, enterRight.kind());
		assertEquals("commander_sight", enterRight.seatId());
		assertFalse(grad.rightDoorTargetOpen(), "boarding right seat must close right door");
		world.apply(new SeatOccupancy(61, List.of(new SeatOccupantEntry("commander_sight", LOCAL_PLAYER_ID))), 5120L);

		// Commander_sight exit blocked while right door is closed, succeeds once open, and exits on hull-local RIGHT (+X)!
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.enterExitPressed(true)
				.build(),
			5150L
		);
		assertTrue(world.localSeat().isPresent(), "commander_sight exit must be blocked while right door is closed");
		assertEquals("[F] Сначала откройте дверь",
			VehicleInputController.computeInsideCabDoorPrompt(grad, gradAssets, commanderSeat, optics, 0.0f, "F", true, 5160L).orElseThrow());
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.cabDoorsPressed(true)
				.build(),
			5200L
		);
		assertTrue(grad.isCabDoorOpen(false), "F in commander_sight must open RIGHT door");
		assertFalse(grad.isCabDoorOpen(true), "F in commander_sight must not open LEFT door");
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.enterExitPressed(true)
				.build(),
			5250L
		);
		assertTrue(world.localSeat().isEmpty(), "commander_sight must exit once right door is open");
		double[] cmdExitPos = controller.consumePendingExitPos().orElseThrow();
		assertTrue(cmdExitPos[0] > 2.0, "commander_sight must exit on hull-local RIGHT (+X), got x=" + cmdExitPos[0]);
		assertEquals(-19.5 / 16.0, cmdExitPos[2], 1e-4, "commander_sight exit Z must align with cab seat Z");

		// HIMARS center seat (gunner_override, seatPos.x == 0) uses LEFT door and exits on hull-local LEFT (-X).
		world.apply(new VehicleSpawn(63, "m142_himars", new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f), 5300L);
		var himars = world.vehicle(63).orElseThrow();
		var himarsAssets = assets.get("m142_himars");
		world.setLocalSeat(63, "gunner_override");
		controller.tick(
			InputSnapshot.builder().localPlayerEntityId(LOCAL_PLAYER_ID).enterExitPressed(true).build(),
			5350L
		);
		assertTrue(world.localSeat().isPresent(), "HIMARS center cab seat exit must require open left door");
		controller.tick(
			InputSnapshot.builder().localPlayerEntityId(LOCAL_PLAYER_ID).cabDoorsPressed(true).build(),
			5400L
		);
		assertTrue(himars.isCabDoorOpen(true), "HIMARS center seat (seatPos.x == 0) must open left door");
		controller.tick(
			InputSnapshot.builder().localPlayerEntityId(LOCAL_PLAYER_ID).enterExitPressed(true).build(),
			5450L
		);
		assertTrue(world.localSeat().isEmpty());
		double[] himarsCenterExit = controller.consumePendingExitPos().orElseThrow();
		assertTrue(himarsCenterExit[0] < -2.0, "HIMARS center seat must exit on hull-local LEFT (-X), got x=" + himarsCenterExit[0]);
		assertEquals(-40.5 / 16.0, himarsCenterExit[2], 1e-4);

		// Shared-key collision check: if player binds enterExit & cabDoors to the SAME key, pressing that key while
		// outside an open door CLOSES the door instead of boarding, and inside cab suppresses the conflicting prompt!
		world.apply(new SeatOccupancy(61, List.of()), 5500L);
		grad.setCabDoorOpen(true, true);
		sent.clear();
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(-2.5, 64.0, -1.5)
				.explicitLookTargetVehicleId(61)
				.enterExitPressed(true)
				.cabDoorsPressed(true)
				.enterExitSharesCabDoorsKey(true)
				.build(),
			5550L
		);
		assertTrue(sent.isEmpty(), "shared enterExit+cabDoors key on open door must close door rather than board");
		assertFalse(grad.leftDoorTargetOpen(), "shared enterExit+cabDoors key must toggle open door closed");
		assertTrue(controller.consumePendingCabDoorSound());
		assertFalse(controller.isInsideCabDoorPromptAllowed(grad),
			"shared enterExit+cabDoors key must hide conflicting inside-cab door prompt");
		assertTrue(VehicleInputController.computeInsideCabDoorPrompt(
			grad, gradAssets, driverSeat, optics, 50.0f, "F", controller.isInsideCabDoorPromptAllowed(grad), 5560L
		).isEmpty());

		// Shared FPE+cabDoors conflict hides inside-cab door prompt only when vehicle is actively burning.
		controller.setKeyConflicts(false, true);
		assertTrue(controller.isInsideCabDoorPromptAllowed(grad));
		world.apply(stateWithFlags(61, 50, Sector0Flags.FLAG_FIRE_ACTIVE), 5600L);
		assertFalse(controller.isInsideCabDoorPromptAllowed(grad),
			"burning vehicle with shared FPE+cabDoors key must hide inside-cab door prompt");
		controller.setKeyConflicts(false, false);

		// When all seats are occupied on an open cab door, prompt offers only Close door (never Sit (Seat)).
		world.apply(new SeatOccupancy(61, List.of(
			new SeatOccupantEntry("driver_main", 201),
			new SeatOccupantEntry("gunner_override", 202),
			new SeatOccupantEntry("commander_sight", 203)
		)), 5650L);
		grad.setCabDoorOpen(true, true);
		controller.tick(
			InputSnapshot.builder()
				.localPlayerEntityId(LOCAL_PLAYER_ID)
				.playerPos(-2.5, 64.0, -1.5)
				.explicitLookTargetVehicleId(61)
				.build(),
			5700L
		);
		assertEquals("[F] Закрыть дверь", controller.enterablePrompt().orElseThrow());
	}

	@Test
	void thirdPersonAimRayPicksNearestEnemyVehicleObbOverGroundBehindIt() {
		ClientWorldState world = new ClientWorldState();
		long tNs = 10_000_000_000L;
		world.apply(spawnAbrams(1, 0.0, 64.0, 0.0), 10_000L, tNs);
		world.apply(spawnAbrams(2, 0.0, 64.0, -60.0), 10_000L, tNs);
		VehicleAssetRegistry assets = new VehicleAssetRegistry();

		Vec3 orbitPivot = new Vec3(0.0, 67.5, 0.0);
		Vec3 turretPivot = new Vec3(0.0, 66.25, 0.0);
		// Aim directly through the enemy Abrams at z=-60 (y~65.5); terrain block clip passes through to ground behind at z=-105.
		Vec3 targetOnEnemy = new Vec3(0.0, 65.5, -60.0);
		Vec3 aimDir = targetOnEnemy.subtract(orbitPivot).normalize();
		Vec3 clipStart = orbitPivot.add(aimDir.scale(1.5));
		double tGround = (64.0 - orbitPivot.y) / aimDir.y;
		Vec3 groundBehind = orbitPivot.add(aimDir.scale(tGround));

		Vec3 nearestHit = Sector0Keybinds.pickNearestAimHit(
			clipStart, aimDir, groundBehind, VehicleInputController.MAX_AIM_DISTANCE_M - 1.5,
			1, world, assets, tNs
		);
		assertTrue(nearestHit.z > -65.0 && nearestHit.z < -55.0,
			"3P aim ray must hit enemy vehicle OBB near z=-60 instead of ground at z=" + groundBehind.z + ", got " + nearestHit);

		// Verify aiming from turretPivot through nearestHit passes right onto the enemy tank instead of falling short!
		Vec3 aimWorld = Sector0Keybinds.resolveThirdPersonAimWorld(turretPivot, aimDir, nearestHit);
		Vec3 turretRay = aimWorld.subtract(turretPivot).normalize();
		double yAtEnemy = turretPivot.y + turretRay.y * (60.0 / Math.abs(turretRay.z));
		assertTrue(yAtEnemy > 64.8 && yAtEnemy < 66.5,
			"turret aim ray through vehicle OBB hit must intersect enemy hull height at z=-60, got y=" + yAtEnemy);

		// Closer wall in front of enemy (z=-25) still wins over farther enemy tank at z=-60.
		Vec3 closeWallHit = orbitPivot.add(aimDir.scale(25.0));
		Vec3 wallWinner = Sector0Keybinds.pickNearestAimHit(
			clipStart, aimDir, closeWallHit, VehicleInputController.MAX_AIM_DISTANCE_M - 1.5,
			1, world, assets, tNs
		);
		assertEquals(closeWallHit.z, wallWinner.z, 1e-4, "closer terrain block hit must beat farther enemy vehicle OBB");
	}

	@Test
	void classifiesMlrsPanoramicAndFireControlOpticsAsFreeAimCommanderInAllSeats() {
		assertEquals(OpticsState.FirstPersonOpticRole.COMMANDER, OpticsState.classifyOpticRole("mlrs_panoramic_sight"));
		assertEquals(OpticsState.FirstPersonOpticRole.COMMANDER, OpticsState.classifyOpticRole("himars_fire_control"));
		assertEquals(OpticsState.FirstPersonOpticRole.GUNNER, OpticsState.classifyOpticRole("gunner_primary"));

		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		assertFalse(OpticsState.hasHunterKiller(assets.get("bm21_grad").spec()));
		assertFalse(OpticsState.hasHunterKiller(assets.get("m142_himars").spec()));

		ClientWorldState world = new ClientWorldState();
		OpticsState optics = new OpticsState();
		List<ClientMessage> sent = new ArrayList<>();
		VehicleInputController controller = new VehicleInputController(world, assets, optics, sent::add);
		controller.setLocalPlayerEntityId(LOCAL_PLAYER_ID);

		// BM-21 Grad & M142 HIMARS must stay free-aiming (COMMANDER, non-boresight-coupled) in driver_main and gunner_override.
		String[] mlrsSpecs = {"bm21_grad", "m142_himars"};
		String[] seats = {"driver_main", "gunner_override", "commander_sight"};
		int vid = 80;
		long now = 1000L;
		for (String specId : mlrsSpecs) {
			world.apply(new VehicleSpawn(vid, specId, new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f), now);
			for (String seatId : seats) {
				world.setLocalSeat(vid, seatId);
				optics.setFirstPersonOptics(true);
				now += 50L;
				controller.tick(InputSnapshot.builder().localPlayerEntityId(LOCAL_PLAYER_ID).build(), now);
				assertEquals(
					OpticsState.FirstPersonOpticRole.COMMANDER,
					optics.activeFirstPersonOpticRole(vid),
					specId + "/" + seatId + " MLRS 1P optic must resolve to free-aiming COMMANDER role"
				);
				assertFalse(
					optics.isBoresightCoupledOptic(),
					specId + "/" + seatId + " MLRS 1P optic must NOT lock camera boresight"
				);
			}
			vid++;
		}

		// Abrams gunner_primary in driver_main remains boresight-coupled GUNNER.
		world.apply(spawnAbrams(vid, 0.0, 64.0, 0.0), now + 50L);
		world.setLocalSeat(vid, "driver_main");
		optics.setFirstPersonOptics(true);
		controller.tick(InputSnapshot.builder().localPlayerEntityId(LOCAL_PLAYER_ID).build(), now + 100L);
		assertEquals(OpticsState.FirstPersonOpticRole.GUNNER, optics.activeFirstPersonOpticRole(vid));
		assertTrue(optics.isBoresightCoupledOptic());
	}

	@Test
	void computesMlrsTubeSlotsMaskFallbackPlumeRampAndNarrowRocketBackblast() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();

		// 1) BM-21 Grad: 40 tubes on flat faceplate z=5.0..53.0.
		VehicleAssets grad = assets.get("bm21_grad");
		var gradWeapon = grad.spec().weapons().getFirst();
		var gradBone = grad.geo().findBone(gradWeapon.parentBone()).orElseThrow();
		var gradSlots = Sector0WorldRenderer.computeRocketTubeSlots(gradBone, gradWeapon.rocketPodGrid());
		assertEquals(40, gradSlots.size());
		assertEquals(5.0f, gradSlots.getFirst().frontZ(), 0.05f);
		assertEquals(53.0f, gradSlots.getFirst().rearZ(), 0.05f);

		// 2) M142 HIMARS: 6 tubes snapped cleanly to modeled inner bore collars at x=±8.2/0, y=35.8/43.8, z=2.9..46.9.
		VehicleAssets himars = assets.get("m142_himars");
		var himarsWeapon = himars.spec().weapons().getFirst();
		var himarsBone = himars.geo().findBone(himarsWeapon.parentBone()).orElseThrow();
		var himarsSlots = Sector0WorldRenderer.computeRocketTubeSlots(himarsBone, himarsWeapon.rocketPodGrid());
		assertEquals(6, himarsSlots.size());
		assertEquals(8.2f, himarsSlots.get(0).cx(), 0.05f);
		assertEquals(35.8f, himarsSlots.get(0).cy(), 0.05f);
		assertEquals(2.9f, himarsSlots.get(0).frontZ(), 0.05f);
		assertEquals(46.9f, himarsSlots.get(0).rearZ(), 0.05f);
		assertEquals(-8.2f, himarsSlots.get(5).cx(), 0.05f);
		assertEquals(43.8f, himarsSlots.get(5).cy(), 0.05f);

		// 3) Tube mask fallback: live mask wins when non-zero; 0L + ammo synthesizes remaining tubes in fire_order=[0,5,2,3,1,4].
		assertEquals(0b010101L, Sector0WorldRenderer.resolveEffectiveRocketTubeMask(
			himarsWeapon.rocketPodGrid(), 0b010101L, new int[] {6}, 0, 0));
		assertEquals(0L, Sector0WorldRenderer.resolveEffectiveRocketTubeMask(
			himarsWeapon.rocketPodGrid(), 0L, new int[] {0}, 0, 0));
		long fourLeftMask = Sector0WorldRenderer.resolveEffectiveRocketTubeMask(
			himarsWeapon.rocketPodGrid(), 0L, new int[] {4}, 0, 0);
		assertEquals((1L << 2) | (1L << 3) | (1L << 1) | (1L << 4), fourLeftMask);

		// 4) Smooth rocket plume launch ramp: 0 at t=0 / dist=0, smoothly reaches 1.0 after 0.10 s & 2.2 m.
		assertEquals(0.0f, Sector0WorldRenderer.computeRocketPlumeLaunchRamp(0.0f, 0.0), 1e-6f);
		assertEquals(0.0f, Sector0WorldRenderer.computeRocketPlumeLaunchRamp(0.05f, 0.0), 1e-6f);
		float midRamp = Sector0WorldRenderer.computeRocketPlumeLaunchRamp(0.05f, 1.1);
		assertTrue(midRamp > 0.45f && midRamp < 0.55f, "mid ramp should be ~0.5, got " + midRamp);
		assertEquals(1.0f, Sector0WorldRenderer.computeRocketPlumeLaunchRamp(0.12f, 2.5), 1e-6f);

		// 5) Dedicated narrow MLRS backblast & rocket tube ignition: zero ShockwaveRing, zero sideways petals.
		MuzzleBlastPool pool = new MuzzleBlastPool();
		pool.spawnBackblast(0.0, 66.0, 2.0, 0.0f, -0.1f, 1.0f, 18.0f, 28.0f, 1.0f);
		assertTrue(pool.shockwaveRings().isEmpty(), "MLRS backblast must NOT spawn giant perpendicular ShockwaveRing");
		assertEquals(1, pool.muzzleFlashes().size());
		var bbFlash = pool.muzzleFlashes().getFirst();
		assertFalse(bbFlash.mainCannon());
		assertEquals(0.0f, bbFlash.sideFinRadiusM(), 1e-6f);
		assertTrue(bbFlash.lengthM() >= 2.8f && bbFlash.lengthM() <= 4.5f);
		assertTrue(bbFlash.radiusM() >= 0.35f && bbFlash.radiusM() <= 0.55f);

		pool.clear();
		ProjectileSpawn rocketShot = new ProjectileSpawn(
			1, 10, "9m22u_122_rocket",
			new double[] {0.0, 66.0, -2.0}, new float[] {0.0f, 10.0f, -24.0f},
			122.0f, 0.002f, 1.6f, 68.0f, 0, "rocket_122_grad", 1.0f
		);
		pool.onProjectileSpawn(rocketShot, null);
		assertTrue(pool.shockwaveRings().isEmpty(), "MLRS front launch must NOT spawn tank-cannon ShockwaveRing");
		assertEquals(1, pool.muzzleFlashes().size());
		assertFalse(pool.muzzleFlashes().getFirst().mainCannon());
		assertEquals(0.0f, pool.muzzleFlashes().getFirst().sideFinRadiusM(), 1e-6f);

		// Tank cannon still emits mainCannon flash + sideways petals + muzzle ShockwaveRing.
		pool.clear();
		ProjectileSpawn cannonShot = new ProjectileSpawn(
			2, 11, "m829a4",
			new double[] {0.0, 66.0, -4.0}, new float[] {0.0f, 0.0f, -1650.0f},
			120.0f
		);
		pool.onProjectileSpawn(cannonShot, null);
		assertEquals(1, pool.shockwaveRings().size());
		assertTrue(pool.muzzleFlashes().getFirst().mainCannon());
		assertTrue(pool.muzzleFlashes().getFirst().sideFinRadiusM() > 1.0f);
	}
}
