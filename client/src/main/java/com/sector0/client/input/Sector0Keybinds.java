package com.sector0.client.input;

import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.hud.Sector0ShadersScreen;
import com.sector0.client.input.VehicleInputController.InputSnapshot;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.qa.QaBridgeServer;
import com.sector0.client.qa.QaControlState;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import java.util.Objects;
import java.util.Optional;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.keymapping.v1.KeyMappingHelper;
import net.minecraft.client.Camera;
import net.minecraft.client.CameraType;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.KeyMapping.Category;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.screens.PauseScreen;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;
import org.joml.Vector3fc;

/**
 * Registers Sector-0 keybindings and bridges Minecraft tick input, LOS boarding rays,
 * free-look, and turret-safe aim rays to {@link VehicleInputController}.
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
	private static KeyMapping freeLook;
	private static KeyMapping fieldRepair;
	private static KeyMapping essSmoke;
	private static KeyMapping hunterKiller;
	private static KeyMapping irSpotlight;
	private static KeyMapping shadersMenu;

	private static boolean registered;
	private static boolean prevUseDown;
	private static boolean prevShiftDown;
	private static final boolean[] prevAmmoSlotDown = new boolean[4];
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
				new KeyMapping("key.sector0.enter_exit", InputConstants.KEY_F, CATEGORY)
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
				new KeyMapping("key.sector0.fpe", InputConstants.KEY_6, CATEGORY)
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
			freeLook = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.free_look", InputConstants.KEY_LALT, CATEGORY)
			);
			fieldRepair = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.repair", InputConstants.KEY_R, CATEGORY)
			);
			essSmoke = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.ess", InputConstants.KEY_H, CATEGORY)
			);
			hunterKiller = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.hunter_killer", InputConstants.KEY_C, CATEGORY)
			);
			irSpotlight = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.ir_spotlight", InputConstants.KEY_U, CATEGORY)
			);
			shadersMenu = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.shaders_menu", InputConstants.KEY_F8, CATEGORY)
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
		long nowMs = System.currentTimeMillis();
		if (QaBridgeServer.isActive()) {
			QaControlState.ScreenPulse sp = QaBridgeServer.controlState().consumeScreenPulses(nowMs);
			if (sp.closeScreen()) {
				client.gui.setScreen(null);
			} else if (sp.openPauseScreen()) {
				client.gui.setScreen(new PauseScreen(true));
			}
			// F5 / perspective cycling stays blocked while seated so CameraType.isMirrored() can never flip aim.
			if (sp.togglePerspective() && worldState.localSeat().isEmpty()) {
				client.options.setCameraType(client.options.getCameraType().cycle());
			}
		}
		if (client.gui.screen() != null || client.isPaused()) {
			drainAllClicks();
			resetEdges();
			controller.reconcileState(player.getId());
			if (worldState.localSeat().isPresent()) {
				controller.sendNeutralInput(player.getId(), nowMs);
				if (!controller.isSeatConfirmationPending()) {
					syncSeatedPlayerPosition(worldState, assets, player);
				}
			}
			return;
		}
		if (shadersMenu != null && shadersMenu.consumeClick()) {
			client.gui.setScreen(new Sector0ShadersScreen(null));
			return;
		}

		QaControlState.VehicleFrame qa = QaBridgeServer.isActive()
			? QaBridgeServer.controlState().sampleVehicleTick(nowMs)
			: QaControlState.VehicleFrame.EMPTY;

		boolean seatedBefore = worldState.localSeat().isPresent();
		Vec3 eyePos = player.getEyePosition(1.0f);
		Vec3 lookVec = player.getViewVector(1.0f);

		int resolvedLookTargetId = -1;
		boolean incapacitated = worldState.localMedical(player.getId())
			.map(m -> m.lifeState() != com.sector0.client.protocol.Sector0Messages.LifeStateKind.ALIVE)
			.orElse(false);
		if (!seatedBefore && !incapacitated) {
			long frameNs = Sector0WorldRenderer.frameTimeNs();
			Optional<VehicleClientEntity> target = VehicleCollisionHelper.findLookTargetVehicle(
				eyePos.x, eyePos.y, eyePos.z,
				lookVec.x, lookVec.y, lookVec.z,
				worldState, assets, frameNs,
				hitDist -> isRayOccludedByBlock(client, player, eyePos, lookVec, hitDist)
			);
			if (target.isPresent()) {
				resolvedLookTargetId = target.get().vehicleId();
			}
		}

		boolean enterPressed = enterExit.consumeClick() || qa.enterExit();
		if (enterPressed && (seatedBefore || resolvedLookTargetId >= 0)) {
			while (client.options.keySwapOffhand.consumeClick()) {
				// Prevent vanilla F offhand swap when boarding or exiting a Sector-0 vehicle.
			}
		}

		boolean useDown = client.options.keyUse.isDown();
		boolean shiftDown = client.options.keyShift.isDown() || qa.shiftHeld();
		boolean opticsToggle = (useDown && !prevUseDown)
			|| (shiftDown && !prevShiftDown && seatedBefore && !enterPressed)
			|| qa.opticsToggle();
		prevUseDown = useDown;
		prevShiftDown = shiftDown;

		int ammoSlotRequested = qa.ammoSlot();
		for (int i = 0; i < prevAmmoSlotDown.length; i++) {
			boolean down = client.options.keyHotbarSlots[i].isDown();
			if (down && !prevAmmoSlotDown[i]) {
				ammoSlotRequested = i;
			}
			prevAmmoSlotDown[i] = down;
		}

		if (seatedBefore) {
			if (client.options.getCameraType() != CameraType.FIRST_PERSON) {
				client.options.setCameraType(CameraType.FIRST_PERSON);
			}
			while (client.options.keyTogglePerspective.consumeClick()) {
			}
			while (client.options.keyAttack.consumeClick()) {
			}
			while (client.options.keyUse.consumeClick()) {
			}
			while (client.options.keyJump.consumeClick()) {
			}
			for (int i = 0; i < prevAmmoSlotDown.length; i++) {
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

		boolean freeLookHeld = freeLook != null && freeLook.isDown();
		OpticsState optics = Sector0ClientMod.opticsState();
		boolean wasBoresight = optics.isBoresightCoupledOptic();
		float[] aimWorld = computeAimWorld(client, player, worldState, assets, optics);
		InputSnapshot snapshot = InputSnapshot.builder()
			.localPlayerEntityId(player.getId())
			.playerPos(player.getX(), player.getY(), player.getZ())
			.eyePos(eyePos.x, eyePos.y, eyePos.z)
			.lookDir((float) lookVec.x, (float) lookVec.y, (float) lookVec.z)
			.explicitLookTargetVehicleId(resolvedLookTargetId)
			.forward(client.options.keyUp.isDown() || qa.forward())
			.backward(client.options.keyDown.isDown() || qa.backward())
			.left(client.options.keyLeft.isDown() || qa.left())
			.right(client.options.keyRight.isDown() || qa.right())
			.brake(brake.isDown() || qa.brake())
			.firePrimary(client.options.keyAttack.isDown() || qa.firePrimary())
			.fireSecondary(client.options.keyJump.isDown() || qa.fireSecondary())
			.enterExitPressed(enterPressed)
			.shiftHeld(shiftDown)
			.cycleSeatNextPressed(seatNext.consumeClick() || qa.seatNext())
			.cycleSeatPrevPressed(seatPrev.consumeClick() || qa.seatPrev())
			.lrfPingPressed(lrfPing.consumeClick() || qa.lrfPing())
			.smokeDeployPressed(smokeDeploy.consumeClick() || qa.smoke())
			.fireExtinguisherPressed(fireExtinguisher.consumeClick() || qa.fpe())
			.headlightsTogglePressed(headlights.consumeClick() || qa.headlights())
			.stabilizerTogglePressed(stabilizer.consumeClick() || qa.stabilizer())
			.repairTogglePressed(fieldRepair.consumeClick() || qa.repair())
			.essTogglePressed(essSmoke.consumeClick() || qa.ess())
			.hunterKillerTogglePressed(hunterKiller.consumeClick() || qa.hunterKiller())
			.commanderSlewPressed(qa.commanderSlew())
			.irSpotlightTogglePressed(irSpotlight.consumeClick() || qa.irSpotlight())
			.ammoSlotRequested(ammoSlotRequested)
			.opticsTogglePressed(opticsToggle)
			.zoomCyclePressed(zoomCycle.consumeClick() || qa.zoomCycle())
			.scrollZoomDelta(scrollDelta)
			.sensorModeTogglePressed(sensorMode.consumeClick() || qa.sensorToggle())
			.freeLookHeld(freeLookHeld)
			.aimWorld(aimWorld)
			.build();

		controller.tick(snapshot, nowMs);

		if (!wasBoresight && optics.isBoresightCoupledOptic()) {
			snapPlayerLookToBoresight(worldState, assets, optics, player);
		}

		var exitPosOpt = controller.consumePendingExitPos();
		if (exitPosOpt.isPresent()) {
			double[] exitPos = exitPosOpt.get();
			player.setPos(exitPos[0], exitPos[1], exitPos[2]);
			player.setDeltaMovement(Vec3.ZERO);
			player.resetFallDistance();
			return;
		}

		if (!controller.isSeatConfirmationPending()) {
			syncSeatedPlayerPosition(worldState, assets, player);
		}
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
		InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePoseNs(
			vehicle, va, Sector0WorldRenderer.frameTimeNs()
		);
		double[] seatWorld = interp.toWorldPoint(seatDef.parentBone(), seatDef.seatPos(), 1.2f);
		player.setPos(seatWorld[0], seatWorld[1], seatWorld[2]);
		player.setDeltaMovement(Vec3.ZERO);
		player.resetFallDistance();
	}

	private static void snapPlayerLookToBoresight(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		OpticsState optics,
		LocalPlayer player
	) {
		SeatBinding seat = worldState.localSeat().orElse(null);
		if (seat == null) {
			return;
		}
		VehicleClientEntity vehicle = worldState.vehicle(seat.vehicleId()).orElse(null);
		if (vehicle == null) {
			return;
		}
		VehicleAssets va;
		try {
			va = assets.get(vehicle.specId());
		} catch (RuntimeException ex) {
			return;
		}
		SeatDef seatDef = va.spec().findSeat(seat.seatId()).orElse(null);
		if (seatDef == null || seatDef.opticId() == null) {
			return;
		}
		var optic = va.spec().findOptic(seatDef.opticId()).orElse(null);
		if (optic == null) {
			return;
		}
		optics.setActiveSeatContext(seat.vehicleId(), optic.id(), seatDef.role());
		if (!optics.isBoresightCoupledOptic()) {
			return;
		}
		InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePoseNs(
			vehicle, va, Sector0WorldRenderer.frameTimeNs()
		);
		float[] boreDir = interp.toWorldDirection(optic.parentBone(), new float[] {0.0f, 0.0f, -1.0f});
		float boreYaw = (float) Math.toDegrees(Math.atan2(-boreDir[0], boreDir[2]));
		float borePitch = Math.clamp((float) Math.toDegrees(-Math.asin(Math.clamp(boreDir[1], -1.0f, 1.0f))), -89.0f, 89.0f);
		player.setYRot(boreYaw);
		player.yRotO = boreYaw;
		player.setXRot(borePitch);
		player.xRotO = borePitch;
		optics.setGunnerLeadDeg(0.0f, 0.0f);
	}

	private static float[] computeAimWorld(
		Minecraft client,
		LocalPlayer player,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		OpticsState optics
	) {
		Camera cam = client.gameRenderer.mainCamera();
		Vec3 camPos;
		Vec3 dir;
		SeatBinding seat = worldState.localSeat().orElse(null);
		if (seat != null && optics.isBoresightCoupledOptic()) {
			// Gunner/RCWS camera is locked to boresight; project far along desired look direction from
			// the matching server gimbal pivot so close walls never introduce lateral optic-to-turret
			// parallax that prevents the turret from converging onto the white cursor dot in 10x optics.
			dir = Entity.calculateViewVector(player.getXRot(), player.getYRot());
			if (dir.lengthSqr() < 1e-8) {
				dir = new Vec3(0.0, 0.0, -1.0);
			} else {
				dir = dir.normalize();
			}
			Vec3 pivot = resolveBoresightPivot(worldState, assets, seat, optics);
			Vec3 origin = pivot != null
				? pivot
				: ((cam != null && cam.isInitialized()) ? cam.position() : player.getEyePosition(1.0f));
			Vec3 farTarget = origin.add(dir.scale(VehicleInputController.MAX_AIM_DISTANCE_M));
			return VehicleInputController.sanitizeAimWorld(
				new float[] {(float) farTarget.x, (float) farTarget.y, (float) farTarget.z}
			);
		}
		if (cam != null && cam.isInitialized()) {
			camPos = cam.position();
			Vector3fc fwd = cam.forwardVector();
			dir = new Vec3(fwd.x(), fwd.y(), fwd.z());
		} else {
			camPos = player.getEyePosition(1.0f);
			dir = player.getViewVector(1.0f);
		}
		if (dir.lengthSqr() < 1e-8) {
			dir = new Vec3(0.0, 0.0, -1.0);
		} else {
			dir = dir.normalize();
		}

		double startOffset = 0.0;
		Vec3 turretPivot = null;
		if (seat != null) {
			if (!optics.firstPersonOptics()) {
				// Start the 3rd-person block raycast strictly past the turret plane so walls/slopes behind the tank never hijack aim.
				turretPivot = resolveTurretPivot(worldState, assets, seat);
				if (turretPivot != null) {
					double along = turretPivot.subtract(camPos).dot(dir);
					startOffset = Math.max(0.0, along + 1.5);
				}
			} else {
				startOffset = 1.5;
			}
		}

		Vec3 clipStart = startOffset > 0.0 ? camPos.add(dir.scale(startOffset)) : camPos;
		Vec3 end = camPos.add(dir.scale(VehicleInputController.MAX_AIM_DISTANCE_M));
		BlockHitResult hit = client.level.clip(
			new ClipContext(clipStart, end, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, player)
		);
		Vec3 target = hit.getType() != HitResult.Type.MISS ? hit.getLocation() : end;
		// When pitching the 3rd-person camera steeply down at the ground right in front of the hull,
		// project the ground aim point at least 12 m horizontally ahead of the turret pivot along the camera
		// azimuth so a driving tank never overtakes its own ground aim point and flips turret yaw.
		if (turretPivot != null && hit.getType() != HitResult.Type.MISS) {
			double hdx = target.x - turretPivot.x;
			double hdz = target.z - turretPivot.z;
			double horizDist = Math.hypot(hdx, hdz);
			boolean closeGroundHit = target.y <= turretPivot.y - 1.0 && horizDist < 12.0;
			if (closeGroundHit) {
				double dirHoriz = Math.hypot(dir.x, dir.z);
				if (dirHoriz > 0.08) {
					double scale = 12.0 / dirHoriz;
					target = turretPivot.add(dir.x * scale, dir.y * scale, dir.z * scale);
				}
			}
		}
		return VehicleInputController.sanitizeAimWorld(
			new float[] {(float) target.x, (float) target.y, (float) target.z}
		);
	}

	private static Vec3 resolveBoresightPivot(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		SeatBinding seat,
		OpticsState optics
	) {
		VehicleClientEntity vehicle = worldState.vehicle(seat.vehicleId()).orElse(null);
		if (vehicle == null) {
			return null;
		}
		try {
			VehicleAssets va = assets.get(vehicle.specId());
			InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePoseNs(
				vehicle, va, Sector0WorldRenderer.frameTimeNs()
			);
			boolean rcws = optics.activeFirstPersonOpticRole(seat.vehicleId()) == OpticsState.FirstPersonOpticRole.RCWS;
			String yawBone = rcws
				? (va.spec().turret().rcwsYawBone() != null ? va.spec().turret().rcwsYawBone() : va.spec().turret().rcwsPitchBone())
				: va.spec().turret().yawBone();
			String pitchBone = rcws ? va.spec().turret().rcwsPitchBone() : va.spec().turret().pitchBone();
			float[] yawPivotGeo = yawBone == null ? null : va.geo().findBone(yawBone).map(b -> b.pivot()).orElse(null);
			if (yawPivotGeo == null) {
				return resolveTurretPivot(worldState, assets, seat);
			}
			double[] yawWorld = interp.toWorldPoint(yawBone, yawPivotGeo, 2.0f);
			float[] pitchPivotGeo = pitchBone == null ? null : va.geo().findBone(pitchBone).map(b -> b.pivot()).orElse(null);
			if (pitchPivotGeo != null) {
				double[] pitchWorld = interp.toWorldPoint(pitchBone, pitchPivotGeo, 2.0f);
				org.joml.Vector3f up = interp.chassisRot().transform(new org.joml.Vector3f(0.0f, 1.0f, 0.0f));
				double deltaH = (pitchWorld[0] - yawWorld[0]) * up.x
					+ (pitchWorld[1] - yawWorld[1]) * up.y
					+ (pitchWorld[2] - yawWorld[2]) * up.z;
				return new Vec3(yawWorld[0] + up.x * deltaH, yawWorld[1] + up.y * deltaH, yawWorld[2] + up.z * deltaH);
			}
			return new Vec3(yawWorld[0], yawWorld[1], yawWorld[2]);
		} catch (RuntimeException ex) {
			return resolveTurretPivot(worldState, assets, seat);
		}
	}

	private static Vec3 resolveTurretPivot(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		SeatBinding seat
	) {
		VehicleClientEntity vehicle = worldState.vehicle(seat.vehicleId()).orElse(null);
		if (vehicle == null) {
			return null;
		}
		try {
			VehicleAssets va = assets.get(vehicle.specId());
			InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePoseNs(
				vehicle, va, Sector0WorldRenderer.frameTimeNs()
			);
			double[] p = interp.toWorldPoint(va.spec().turret().yawBone(), new float[] {0.0f, 36.0f, -3.0f}, 2.25f);
			return new Vec3(p[0], p[1], p[2]);
		} catch (RuntimeException ex) {
			double[] p = vehicle.currState().pos();
			return new Vec3(p[0], p[1] + 2.25, p[2]);
		}
	}

	private static boolean isRayOccludedByBlock(
		Minecraft client,
		LocalPlayer player,
		Vec3 eyePos,
		Vec3 lookDir,
		double vehicleHitDistM
	) {
		Vec3 end = eyePos.add(lookDir.scale(vehicleHitDistM));
		BlockHitResult blockHit = client.level.clip(
			new ClipContext(eyePos, end, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, player)
		);
		if (blockHit.getType() == HitResult.Type.MISS) {
			return false;
		}
		double blockDist = blockHit.getLocation().distanceTo(eyePos);
		return blockDist < vehicleHitDistM - 0.1;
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
		while (freeLook.consumeClick()) {}
		while (fieldRepair.consumeClick()) {}
		while (essSmoke.consumeClick()) {}
		while (hunterKiller.consumeClick()) {}
		while (irSpotlight.consumeClick()) {}
		if (shadersMenu != null) {
			while (shadersMenu.consumeClick()) {}
		}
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
