package com.sector0.client.input;

import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.VehicleInputController.InputSnapshot;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import java.util.Objects;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.keymapping.v1.KeyMappingHelper;
import net.minecraft.client.Camera;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.KeyMapping.Category;
import net.minecraft.client.Minecraft;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;
import org.joml.Vector3fc;

/**
 * Registers Sector-0 keybindings and bridges Minecraft tick input/aim rays to {@link VehicleInputController}.
 */
public final class Sector0Keybinds {
	private static final Category CATEGORY = Category.register(
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "vehicle")
	);

	private static KeyMapping enterExit;
	private static KeyMapping seatPrev;
	private static KeyMapping seatNext;
	private static KeyMapping lrfPing;
	private static KeyMapping smokeDeploy;
	private static KeyMapping fireExtinguisher;
	private static KeyMapping headlights;
	private static KeyMapping stabilizer;
	private static KeyMapping zoomCycle;
	private static KeyMapping sensorMode;
	private static KeyMapping brake;

	private static boolean registered;
	private static boolean prevUseDown;
	private static boolean prevShiftDown;
	private static final boolean[] prevAmmoSlotDown = new boolean[3];
	private static int pendingScrollDelta;

	private Sector0Keybinds() {
	}

	public static void accumulateScroll(double verticalDelta) {
		if (Double.isFinite(verticalDelta) && verticalDelta != 0.0) {
			pendingScrollDelta += verticalDelta > 0.0 ? 1 : -1;
		}
	}

	public static void register(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		VehicleInputController controller
	) {
		Objects.requireNonNull(worldState, "worldState");
		Objects.requireNonNull(assets, "assets");
		Objects.requireNonNull(controller, "controller");

		if (!registered) {
			enterExit = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.enter_exit", InputConstants.KEY_E, CATEGORY)
			);
			seatPrev = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.seat_prev", InputConstants.KEY_LBRACKET, CATEGORY)
			);
			seatNext = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.seat_next", InputConstants.KEY_RBRACKET, CATEGORY)
			);
			lrfPing = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.lrf", InputConstants.KEY_V, CATEGORY)
			);
			smokeDeploy = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.smoke", InputConstants.KEY_G, CATEGORY)
			);
			fireExtinguisher = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.fpe", InputConstants.KEY_F, CATEGORY)
			);
			headlights = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.headlights", InputConstants.KEY_L, CATEGORY)
			);
			stabilizer = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.stabilizer", InputConstants.KEY_T, CATEGORY)
			);
			zoomCycle = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.zoom", InputConstants.KEY_Z, CATEGORY)
			);
			sensorMode = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.sensor", InputConstants.KEY_K, CATEGORY)
			);
			brake = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.brake", InputConstants.KEY_B, CATEGORY)
			);
			registered = true;
		}

		ClientTickEvents.START_CLIENT_TICK.register(client -> onStartTick(client, worldState, assets, controller));
	}

	private static void onStartTick(
		Minecraft client,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		VehicleInputController controller
	) {
		LocalPlayer player = client.player;
		if (player == null || client.level == null) {
			drainAllClicks();
			resetEdges();
			return;
		}
		if (client.gui.screen() != null || client.isPaused()) {
			drainAllClicks();
			resetEdges();
			controller.reconcileState(player.getId());
			if (worldState.localSeat().isPresent()) {
				controller.sendNeutralInput(player.getId(), System.currentTimeMillis());
			}
			return;
		}

		boolean seatedBefore = worldState.localSeat().isPresent();
		boolean enterPressed = enterExit.consumeClick();
		if (enterPressed && (seatedBefore || hasEnterableVehicleNearby(worldState, player))) {
			while (client.options.keyInventory.consumeClick()) {
				// Prevent vanilla inventory popup when entering/exiting a Sector-0 vehicle with E.
			}
		}

		boolean useDown = client.options.keyUse.isDown();
		boolean shiftDown = client.options.keyShift.isDown();
		boolean opticsToggle = (useDown && !prevUseDown) || (shiftDown && !prevShiftDown && seatedBefore && !enterPressed);
		prevUseDown = useDown;
		prevShiftDown = shiftDown;

		int ammoSlotRequested = -1;
		for (int i = 0; i < 3; i++) {
			boolean down = client.options.keyHotbarSlots[i].isDown();
			if (down && !prevAmmoSlotDown[i]) {
				ammoSlotRequested = i;
			}
			prevAmmoSlotDown[i] = down;
		}

		if (seatedBefore) {
			while (client.options.keyAttack.consumeClick()) {
			}
			while (client.options.keyUse.consumeClick()) {
			}
			while (client.options.keyJump.consumeClick()) {
			}
			for (int i = 0; i < 3; i++) {
				while (client.options.keyHotbarSlots[i].consumeClick()) {
				}
			}
			drainVanillaMapping(client.options.keyChat);
			drainVanillaMapping(client.options.keyAdvancements);
			drainVanillaMapping(client.options.keyQuickActions);
			drainVanillaMapping(client.options.keySwapOffhand);
		}

		int scrollDelta = pendingScrollDelta;
		pendingScrollDelta = 0;

		float[] aimWorld = computeAimWorld(client, player);
		InputSnapshot snapshot = InputSnapshot.builder()
			.localPlayerEntityId(player.getId())
			.playerPos(player.getX(), player.getY(), player.getZ())
			.forward(client.options.keyUp.isDown())
			.backward(client.options.keyDown.isDown())
			.left(client.options.keyLeft.isDown())
			.right(client.options.keyRight.isDown())
			.brake(brake.isDown())
			.firePrimary(client.options.keyAttack.isDown())
			.fireSecondary(client.options.keyJump.isDown())
			.enterExitPressed(enterPressed)
			.shiftHeld(shiftDown)
			.cycleSeatNextPressed(seatNext.consumeClick())
			.cycleSeatPrevPressed(seatPrev.consumeClick())
			.lrfPingPressed(lrfPing.consumeClick())
			.smokeDeployPressed(smokeDeploy.consumeClick())
			.fireExtinguisherPressed(fireExtinguisher.consumeClick())
			.headlightsTogglePressed(headlights.consumeClick())
			.stabilizerTogglePressed(stabilizer.consumeClick())
			.ammoSlotRequested(ammoSlotRequested)
			.opticsTogglePressed(opticsToggle)
			.zoomCyclePressed(zoomCycle.consumeClick())
			.scrollZoomDelta(scrollDelta)
			.sensorModeTogglePressed(sensorMode.consumeClick())
			.aimWorld(aimWorld)
			.build();

		controller.tick(snapshot, System.currentTimeMillis());

		var exitPosOpt = controller.consumePendingExitPos();
		if (exitPosOpt.isPresent()) {
			double[] exitPos = exitPosOpt.get();
			player.setPos(exitPos[0], exitPos[1], exitPos[2]);
			player.setDeltaMovement(0.0, 0.0, 0.0);
			return;
		}

		syncSeatedPlayerPosition(worldState, assets, player);
	}

	private static void syncSeatedPlayerPosition(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		LocalPlayer player
	) {
		SeatBinding seat = worldState.localSeat().orElse(null);
		if (seat == null) {
			return;
		}
		VehicleClientEntity vehicle = worldState.vehicle(seat.vehicleId()).orElse(null);
		if (vehicle == null || vehicle.isKnockedOut()) {
			return;
		}
		VehicleAssets va;
		try {
			va = assets.get(vehicle.specId());
		} catch (RuntimeException ex) {
			return;
		}
		SeatDef seatDef = va.spec().findSeat(seat.seatId()).orElse(null);
		if (seatDef == null) {
			return;
		}
		InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePose(
			vehicle, va, System.currentTimeMillis()
		);
		double[] seatWorld = interp.toWorldPoint(seatDef.parentBone(), seatDef.seatPos(), 1.2f);
		player.setPos(seatWorld[0], seatWorld[1], seatWorld[2]);
		player.setDeltaMovement(0.0, 0.0, 0.0);
	}

	private static float[] computeAimWorld(Minecraft client, LocalPlayer player) {
		Camera cam = client.gameRenderer.mainCamera();
		Vec3 start;
		Vec3 dir;
		if (cam != null && cam.isInitialized()) {
			start = cam.position();
			Vector3fc fwd = cam.forwardVector();
			dir = new Vec3(fwd.x(), fwd.y(), fwd.z());
		} else {
			start = player.getEyePosition(1.0f);
			dir = player.getViewVector(1.0f);
		}
		if (dir.lengthSqr() < 1e-8) {
			dir = new Vec3(0.0, 0.0, -1.0);
		} else {
			dir = dir.normalize();
		}
		Vec3 end = start.add(dir.scale(VehicleInputController.MAX_AIM_DISTANCE_M));
		BlockHitResult hit = client.level.clip(
			new ClipContext(start, end, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, player)
		);
		Vec3 target = hit.getType() != HitResult.Type.MISS ? hit.getLocation() : end;
		return VehicleInputController.sanitizeAimWorld(
			new float[] {(float) target.x, (float) target.y, (float) target.z}
		);
	}

	private static boolean hasEnterableVehicleNearby(ClientWorldState worldState, LocalPlayer player) {
		double rSq = VehicleInputController.ENTER_RADIUS_M * VehicleInputController.ENTER_RADIUS_M;
		for (VehicleClientEntity veh : worldState.vehicles()) {
			if (veh.isKnockedOut()) {
				continue;
			}
			double[] p = veh.currState().pos();
			double dx = player.getX() - p[0];
			double dy = player.getY() - p[1];
			double dz = player.getZ() - p[2];
			if (dx * dx + dy * dy + dz * dz <= rSq) {
				return true;
			}
		}
		return false;
	}

	private static void drainVanillaMapping(KeyMapping key) {
		while (key.consumeClick()) {
		}
		key.setDown(false);
	}

	private static void drainAllClicks() {
		if (!registered) {
			return;
		}
		while (enterExit.consumeClick()) {}
		while (seatPrev.consumeClick()) {}
		while (seatNext.consumeClick()) {}
		while (lrfPing.consumeClick()) {}
		while (smokeDeploy.consumeClick()) {}
		while (fireExtinguisher.consumeClick()) {}
		while (headlights.consumeClick()) {}
		while (stabilizer.consumeClick()) {}
		while (zoomCycle.consumeClick()) {}
		while (sensorMode.consumeClick()) {}
		while (brake.consumeClick()) {}
		pendingScrollDelta = 0;
	}

	private static void resetEdges() {
		prevUseDown = false;
		prevShiftDown = false;
		for (int i = 0; i < prevAmmoSlotDown.length; i++) {
			prevAmmoSlotDown[i] = false;
		}
	}
}
