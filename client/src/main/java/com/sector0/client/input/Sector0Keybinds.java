package com.sector0.client.input;

import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.hud.Sector0ShadersScreen;
import com.sector0.client.input.VehicleInputController.InputSnapshot;
import com.sector0.client.map.ArtilleryMapScreen;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.ui.BlisterPackScreen;
import com.sector0.client.medical.ui.DragDropTrayWidget;
import com.sector0.client.medical.ui.DragDropTrayWidget.InventoryEntry;
import com.sector0.client.medical.ui.MedicalInspectionScreen;
import com.sector0.client.medical.ui.SyringeDoseScreen;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec.CabRadioDef;
import com.sector0.client.model.VehicleSpec.CabRadioStyle;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.EwJammerMountAction;
import com.sector0.client.protocol.Sector0Messages.FpvControlInput;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.protocol.Sector0Messages.RadioPttState;
import com.sector0.client.protocol.Sector0Messages.SpotTargetRequest;
import com.sector0.client.protocol.Sector0Messages.ThrowGrenade;
import com.sector0.client.protocol.Sector0Messages.UavCameraSwitch;
import com.sector0.client.protocol.Sector0Messages.UavEquipmentAction;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.UavGimbalControl;
import com.sector0.client.protocol.Sector0Messages.UavLauncherInteract;
import com.sector0.client.protocol.Sector0Messages.UavPayloadDrop;
import com.sector0.client.qa.QaBridgeServer;
import com.sector0.client.qa.QaControlState;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.radio.RadioInteractionResolver;
import com.sector0.client.radio.RadioInteractionResolver.InteractFAction;
import com.sector0.client.radio.RadioInteractionResolver.InteractFResolution;
import com.sector0.client.radio.RadioInteractionResolver.RightClickAction;
import com.sector0.client.radio.RadioInteractionResolver.RightClickResolution;
import com.sector0.client.radio.RadioInteractionResolver.ScreenAnchor;
import com.sector0.client.radio.RadioInteractionResolver.VehicleMountHit;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.RagdollNpcClientState;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.ClientWorldState.UavClientEntity;
import com.sector0.client.state.ClientWorldState.UavLauncherClientState;
import com.sector0.client.state.VehicleClientEntity;
import com.sector0.client.uav.UavAssetRegistry;
import com.sector0.client.uav.UavCameraState;
import com.sector0.client.uav.UavCameraState.CameraFeedMode;
import com.sector0.client.uav.UavCameraState.CameraPose;
import com.sector0.client.uav.UavCameraState.PilotControlAxes;
import com.sector0.client.vfx.ConcussionController;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.OptionalDouble;
import java.util.function.Consumer;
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
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.joml.Vector3fc;

/**
 * Registers Sector-0 keybindings and bridges Minecraft tick input, LOS boarding rays,
 * free-look, and turret-safe aim rays to {@link VehicleInputController}.
 */
public final class Sector0Keybinds {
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
	private static KeyMapping artilleryMap;
	private static KeyMapping deployToggle;
	private static KeyMapping podReload;
	private static KeyMapping spotTarget;
	private static KeyMapping indirectCharge;
	private static KeyMapping indirectArc;
	private static KeyMapping cabDoors;
	private static KeyMapping radioPtt;
	private static KeyMapping ewToggle;
	private static KeyMapping uavTablet;
	private static KeyMapping uavCameraFeed;
	private static KeyMapping uavPrev;
	private static KeyMapping uavNext;
	private static KeyMapping uavPayloadDrop;
	private static KeyMapping medicalInspect;

	public record AimedMedicalTarget(
		int targetKind,
		int targetId,
		String label,
		double[] worldAnchor
	) {
	}

	private static AimedMedicalTarget cachedAimedMedicalTarget;
	private static String cachedHeldMedicalItemId;
	private static long heldMedicalItemStartMs;

	private static final Map<String, Integer> DEFAULT_KEY_CODES;

	static {
		LinkedHashMap<String, Integer> keys = new LinkedHashMap<>();
		keys.put("key.sector0.enter_exit", InputConstants.KEY_E);
		keys.put("key.sector0.seat_prev", InputConstants.KEY_LBRACKET);
		keys.put("key.sector0.seat_next", InputConstants.KEY_RBRACKET);
		keys.put("key.sector0.lrf", InputConstants.KEY_V);
		keys.put("key.sector0.smoke", InputConstants.KEY_G);
		keys.put("key.sector0.fpe", InputConstants.KEY_6);
		keys.put("key.sector0.headlights", InputConstants.KEY_L);
		keys.put("key.sector0.stabilizer", InputConstants.KEY_T);
		keys.put("key.sector0.zoom", InputConstants.KEY_Z);
		keys.put("key.sector0.sensor", InputConstants.KEY_K);
		keys.put("key.sector0.brake", InputConstants.KEY_B);
		keys.put("key.sector0.free_look", InputConstants.KEY_RALT);
		keys.put("key.sector0.repair", InputConstants.KEY_R);
		keys.put("key.sector0.ess", InputConstants.KEY_H);
		keys.put("key.sector0.hunter_killer", InputConstants.KEY_C);
		keys.put("key.sector0.ir_spotlight", InputConstants.KEY_U);
		keys.put("key.sector0.shaders_menu", InputConstants.KEY_F8);
		keys.put("key.sector0.artillery_map", InputConstants.KEY_M);
		keys.put("key.sector0.deploy_toggle", InputConstants.KEY_N);
		keys.put("key.sector0.pod_reload", InputConstants.KEY_O);
		keys.put("key.sector0.spot_target", InputConstants.KEY_X);
		keys.put("key.sector0.indirect_charge", InputConstants.KEY_Y);
		keys.put("key.sector0.indirect_arc", InputConstants.KEY_J);
		keys.put("key.sector0.cab_doors", InputConstants.KEY_F);
		keys.put("key.sector0.radio_ptt", InputConstants.KEY_LALT);
		keys.put("key.sector0.ew_toggle", InputConstants.KEY_SEMICOLON);
		keys.put("key.sector0.uav_tablet", InputConstants.KEY_P);
		keys.put("key.sector0.uav_camera_feed", InputConstants.KEY_I);
		keys.put("key.sector0.uav_prev", InputConstants.KEY_COMMA);
		keys.put("key.sector0.uav_next", InputConstants.KEY_PERIOD);
		keys.put("key.sector0.uav_payload_drop", InputConstants.KEY_BACKSLASH);
		keys.put("key.sector0.medical_inspect", InputConstants.KEY_GRAVE);
		DEFAULT_KEY_CODES = Collections.unmodifiableMap(keys);
	}

	private static boolean registered;
	private static boolean prevUseDown;
	private static boolean prevShiftDown;
	private static boolean prevMmbDown;
	private static boolean prevRadioPttDown;
	private static boolean prevAttackDown;
	private static boolean prevUavTabDown;
	private static boolean prevUavJumpDown;
	private static final boolean[] prevAmmoSlotDown = new boolean[4];
	private static int pendingScrollDelta;
	private static int cachedAimingCabRadioVehicleId = -1;
	private static ScreenAnchor cachedCabRadioAnchor;
	private static boolean cachedHoldingEwJammer;
	private static boolean cachedHoldingTacticalRadio;
	private static boolean cachedAimingVehicleForEwMount;
	private static VehicleMountHit cachedEwMountHit;
	private static double[] cachedEwGroundHitPos;
	private static int cachedTargetWorldJammerId = -1;
	private static boolean grenadePinActive;
	private static String activeGrenadeId;
	private static float grenadePinElapsedS;
	private static boolean grenadeCooked;
	private static boolean grenadePendingCook;
	private static EwJammerEntry cachedAimedWorldJammer;

	private Sector0Keybinds() {
	}

	public static Map<String, Integer> defaultKeyCodes() {
		return DEFAULT_KEY_CODES;
	}

	public static boolean shouldSuppressVanillaControls(boolean seated, UavCameraState uavCam) {
		return seated || (uavCam != null && uavCam.shouldSuppressVanillaControls());
	}

	public static boolean shouldPreserveStrategicCamera(boolean seated, boolean uavMissionScreenOpen) {
		return seated || uavMissionScreenOpen;
	}

	public static boolean shouldExitUavCameraOnPauseGame(
		boolean pauseOnly,
		boolean screenOpen,
		boolean windowActive,
		boolean escapeKeyDown,
		UavCameraState uavCam
	) {
		return !pauseOnly
			&& !screenOpen
			&& windowActive
			&& escapeKeyDown
			&& uavCam != null
			&& uavCam.isActive();
	}

	public static void onExternalUavCameraExit(Minecraft client) {
		drainActiveUavControlClicks(client);
		resetEdges(false);
	}

	public static void cancelUncookedGrenadeOnTransition(
		double eyeX,
		double eyeY,
		double eyeZ,
		float lookX,
		float lookY,
		float lookZ,
		Consumer<ThrowGrenade> sender
	) {
		if (!grenadePinActive) {
			return;
		}
		if (!grenadeCooked && activeGrenadeId != null && sender != null) {
			sender.accept(new ThrowGrenade(
				activeGrenadeId,
				4,
				new double[] {eyeX, eyeY, eyeZ},
				new float[] {lookX, lookY, lookZ}
			));
		}
		clearGrenadeLocalState();
	}

	public static void clearGrenadeLocalState() {
		grenadePinActive = false;
		activeGrenadeId = null;
		grenadePinElapsedS = 0.0f;
		grenadeCooked = false;
		grenadePendingCook = false;
		EquipmentWorldRenderer.setLocalGrenadeHandState(null, 0.0f, false);
	}

	public static boolean shouldBlockVanillaAttack() {
		boolean seated = Sector0ClientMod.worldState().localSeat().isPresent();
		Minecraft mc = Minecraft.getInstance();
		String heldId = (mc != null && mc.player != null)
			? EquipmentAssetRegistry.resolveEquippedId(mc.player.getMainHandItem(), mc.player.getOffhandItem()).orElse(null)
			: null;
		return shouldBlockVanillaAttack(seated, UavCameraState.shared(), heldId, grenadePinActive);
	}

	public static boolean shouldBlockVanillaAttack(
		boolean seated,
		UavCameraState uavCam,
		String heldSector0ItemId,
		boolean activeGrenadePin
	) {
		return seated
			|| (uavCam != null && uavCam.shouldSuppressVanillaControls())
			|| activeGrenadePin
			|| EquipmentAssetRegistry.isGrenadeItemId(heldSector0ItemId);
	}

	public static boolean isGrenadePinActive() {
		return grenadePinActive;
	}

	public static boolean isGrenadeCooked() {
		return grenadePinActive && grenadeCooked;
	}

	public static boolean isAimingCabRadio(int vehicleId) {
		return cachedAimingCabRadioVehicleId >= 0 && cachedAimingCabRadioVehicleId == vehicleId;
	}

	public static boolean isHoldingEwJammerOnFoot() {
		return cachedHoldingEwJammer;
	}

	public static boolean isHoldingTacticalRadioOnFoot() {
		return cachedHoldingTacticalRadio;
	}

	public static boolean isAimingVehicleForEwMount() {
		return cachedHoldingEwJammer && cachedAimingVehicleForEwMount;
	}

	public static VehicleMountHit ewMountHit() {
		return cachedHoldingEwJammer ? cachedEwMountHit : null;
	}

	public static double[] ewGroundHitPos() {
		return cachedHoldingEwJammer ? cachedEwGroundHitPos : null;
	}

	public static int targetWorldJammerId() {
		return cachedTargetWorldJammerId;
	}

	public static EwJammerEntry aimedWorldJammer() {
		return cachedAimedWorldJammer;
	}

	public static KeyMapping radioPttKey() {
		return radioPtt;
	}

	public static AimedMedicalTarget aimedMedicalTarget() {
		return cachedAimedMedicalTarget;
	}

	public static String heldMedicalItemForPickupHint() {
		return cachedHeldMedicalItemId;
	}

	public static long heldMedicalItemStartMs() {
		return heldMedicalItemStartMs;
	}

	public static boolean shouldBlockVanillaUseItem() {
		boolean seated = Sector0ClientMod.worldState().localSeat().isPresent();
		UavCameraState uavCam = UavCameraState.shared();
		if (seated || uavCam.shouldSuppressVanillaControls()) {
			return true;
		}
		if (cachedTargetWorldJammerId > 0) {
			return true;
		}
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.player == null) {
			return false;
		}
		String heldId = EquipmentAssetRegistry.resolveEquippedId(
			mc.player.getMainHandItem(), mc.player.getOffhandItem()
		).orElse(null);
		if (shouldBlockVanillaUseItem(false, uavCam, cachedTargetWorldJammerId, heldId)) {
			return true;
		}
		String mainId = EquipmentAssetRegistry.resolveHeldItemId(mc.player.getMainHandItem()).orElse(null);
		return MedicalAssetRegistry.isMedicalOrProvision(mainId);
	}

	public static boolean shouldBlockVanillaUseItem(
		boolean seated,
		UavCameraState uavCam,
		int targetWorldJammerId,
		String heldSector0ItemId
	) {
		return seated
			|| (uavCam != null && uavCam.shouldSuppressVanillaControls())
			|| targetWorldJammerId > 0
			|| (heldSector0ItemId != null && !heldSector0ItemId.isBlank());
	}

	public static void setLocalPreppedDroneConfig(
		String droneId,
		boolean batteryInstalled,
		String payloadId,
		boolean fiberSpool
	) {
		Sector0ClientMod.setLocalPreppedDroneConfig(droneId, batteryInstalled, payloadId, fiberSpool);
	}

	public static void setLocalPreppedDroneConfig(
		String droneId,
		boolean batteryInstalled,
		String payloadId,
		int payloadCount,
		boolean fiberSpool
	) {
		Sector0ClientMod.setLocalPreppedDroneConfig(droneId, batteryInstalled, payloadId, payloadCount, fiberSpool);
	}

	public static void syncExternalPttState(boolean wantPtt) {
		RadioClientState radioState = Sector0ClientMod.radioClientState();
		Minecraft mc = Minecraft.getInstance();
		boolean incapacitated = mc != null && mc.player != null
			&& RadioInteractionResolver.isIncapacitated(Sector0ClientMod.worldState(), mc.player.getId());
		boolean active = wantPtt && !incapacitated && radioState.handheldPresent() && radioState.handheldPower();
		if (active != prevRadioPttDown) {
			applyPttTransition(active, true);
		}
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
			Category category = Category.register(
				Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "vehicle")
			);
			Category uavCategory = Category.register(
				Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "uav")
			);
			enterExit = registerKey("key.sector0.enter_exit", category);
			seatPrev = registerKey("key.sector0.seat_prev", category);
			seatNext = registerKey("key.sector0.seat_next", category);
			lrfPing = registerKey("key.sector0.lrf", category);
			smokeDeploy = registerKey("key.sector0.smoke", category);
			fireExtinguisher = registerKey("key.sector0.fpe", category);
			headlights = registerKey("key.sector0.headlights", category);
			stabilizer = registerKey("key.sector0.stabilizer", category);
			zoomCycle = registerKey("key.sector0.zoom", category);
			sensorMode = registerKey("key.sector0.sensor", category);
			brake = registerKey("key.sector0.brake", category);
			freeLook = registerKey("key.sector0.free_look", category);
			fieldRepair = registerKey("key.sector0.repair", category);
			essSmoke = registerKey("key.sector0.ess", category);
			hunterKiller = registerKey("key.sector0.hunter_killer", category);
			irSpotlight = registerKey("key.sector0.ir_spotlight", category);
			shadersMenu = registerKey("key.sector0.shaders_menu", category);
			artilleryMap = registerKey("key.sector0.artillery_map", category);
			deployToggle = registerKey("key.sector0.deploy_toggle", category);
			podReload = registerKey("key.sector0.pod_reload", category);
			spotTarget = registerKey("key.sector0.spot_target", category);
			indirectCharge = registerKey("key.sector0.indirect_charge", category);
			indirectArc = registerKey("key.sector0.indirect_arc", category);
			cabDoors = registerKey("key.sector0.cab_doors", category);
			radioPtt = registerKey("key.sector0.radio_ptt", category);
			ewToggle = registerKey("key.sector0.ew_toggle", category);
			uavTablet = registerKey("key.sector0.uav_tablet", uavCategory);
			uavCameraFeed = registerKey("key.sector0.uav_camera_feed", uavCategory);
			uavPrev = registerKey("key.sector0.uav_prev", uavCategory);
			uavNext = registerKey("key.sector0.uav_next", uavCategory);
			uavPayloadDrop = registerKey("key.sector0.uav_payload_drop", uavCategory);
			medicalInspect = registerKey("key.sector0.medical_inspect", category);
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
			resetEdges(true);
			clearGrenadeLocalState();
			EquipmentWorldRenderer.setControllerStickInput(0.0f, 0.0f, 0.0f, 0.0f);
			clearCachedTargets();
			return;
		}
		UavCameraState uavCam = UavCameraState.shared();
		uavCam.reconcile(worldState, ConcussionController.shared().intensity());
		int forcedExitUavId = uavCam.consumePendingServerExitUavId();
		if (forcedExitUavId > 0) {
			Sector0Network.send(new UavCameraSwitch(UavCameraState.SWITCH_EXIT_FEED, forcedExitUavId));
			EquipmentWorldRenderer.setControllerStickInput(0.0f, 0.0f, 0.0f, 0.0f);
			onExternalUavCameraExit(client);
		}
		if (!uavCam.isActive()) {
			EquipmentWorldRenderer.setControllerStickInput(0.0f, 0.0f, 0.0f, 0.0f);
			prevUavTabDown = false;
			prevUavJumpDown = false;
		}
		long nowMs = System.currentTimeMillis();
		controller.setKeyLabels(formatKeyLabel(enterExit, "E"), formatKeyLabel(cabDoors, "F"));
		boolean qaTogglePerspective = false;
		if (QaBridgeServer.isActive()) {
			QaControlState.ScreenPulse sp = QaBridgeServer.controlState().consumeScreenPulses(nowMs);
			if (sp.closeScreen()) {
				client.gui.setScreen(null);
			} else if (sp.openPauseScreen()) {
				client.gui.setScreen(new PauseScreen(true));
			}
			if (sp.togglePerspective()) {
				if (worldState.localSeat().isEmpty()) {
					client.options.setCameraType(client.options.getCameraType().cycle());
				} else {
					qaTogglePerspective = true;
				}
			}
		}
		boolean doorSlamPending = false;
		for (VehicleClientEntity veh : worldState.vehicles()) {
			if (veh.consumePendingDoorSlamSound()) {
				doorSlamPending = true;
			}
		}
		if (doorSlamPending && !client.isPaused()) {
			Sector0ClientMod.audioEngine().playCabDoorClank(client);
		}
		if (client.gui.screen() != null || client.isPaused()) {
			if (grenadePinActive && !grenadeCooked) {
				Vec3 eye = player.getEyePosition(1.0f);
				Vec3 look = player.getViewVector(1.0f);
				cancelUncookedGrenadeOnTransition(
					eye.x, eye.y, eye.z,
					(float) look.x, (float) look.y, (float) look.z,
					Sector0Network::send
				);
			} else if (grenadePinActive && RadioInteractionResolver.isIncapacitated(worldState, player.getId())) {
				clearGrenadeLocalState();
			}
			drainAllClicks();
			boolean forceClearPtt = client.isPaused() || !Sector0ClientMod.isTacticalRadioScreenOpen();
			resetEdges(forceClearPtt);
			clearCachedTargets();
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
		if (artilleryMap != null && artilleryMap.consumeClick()) {
			if (ArtilleryMapScreen.canOpen(worldState, assets)) {
				client.gui.setScreen(new ArtilleryMapScreen(
					worldState, assets, Sector0ClientMod.satelliteTileCache(), Sector0Network::send
				));
				return;
			}
		}
		if (uavCam.isActive()) {
			drainKeyClicks(medicalInspect);
		} else if (medicalInspect != null && medicalInspect.consumeClick()) {
			if (!worldState.isEntityDead(player.getId())) {
				InventoryEntry preArmed = resolveSelectedMedicalEntry(player);
				if (preArmed != null) {
					Sector0ClientMod.medicalHintProfile().markFirstPickupSeen(preArmed.itemId());
				}
				client.gui.setScreen(new MedicalInspectionScreen(
					MedicalClientState.TARGET_SELF, player.getId(), "Ваше состояние", preArmed
				));
				return;
			}
		}

		// Track first-pickup held medical/provision item for MLRS-style callout cloud
		String heldMedMain = EquipmentAssetRegistry.resolveHeldItemId(player.getMainHandItem()).orElse(null);
		if (MedicalAssetRegistry.isMedicalOrProvision(heldMedMain)) {
			if (!heldMedMain.equals(cachedHeldMedicalItemId)) {
				cachedHeldMedicalItemId = heldMedMain;
				heldMedicalItemStartMs = nowMs;
			}
		} else {
			cachedHeldMedicalItemId = null;
		}

		boolean seatedEarly = worldState.localSeat().isPresent();
		boolean incapacitatedEarly = RadioInteractionResolver.isIncapacitated(worldState, player.getId());
		if (seatedEarly || incapacitatedEarly || !canOpenUavMissionScreen(player, worldState)) {
			drainKeyClicks(uavTablet);
		} else if (consumeAllClicks(uavTablet)) {
			if (uavCam.isActive()) {
				int activeId = uavCam.activeUavId();
				uavCam.detach();
				Sector0Network.send(new UavCameraSwitch(UavCameraState.SWITCH_EXIT_FEED, activeId));
				EquipmentWorldRenderer.setControllerStickInput(0.0f, 0.0f, 0.0f, 0.0f);
				onExternalUavCameraExit(client);
			}
			if (grenadePinActive) {
				Vec3 gEye = player.getEyePosition(1.0f);
				Vec3 gLook = player.getViewVector(1.0f);
				cancelUncookedGrenadeOnTransition(
					gEye.x, gEye.y, gEye.z,
					(float) gLook.x, (float) gLook.y, (float) gLook.z,
					Sector0Network::send
				);
			}
			openUavMissionScreenForContext(player, worldState);
			return;
		}

		if (uavCam.isActive()) {
			if (grenadePinActive) {
				Vec3 gEye = player.getEyePosition(1.0f);
				Vec3 gLook = player.getViewVector(1.0f);
				cancelUncookedGrenadeOnTransition(
					gEye.x, gEye.y, gEye.z,
					(float) gLook.x, (float) gLook.y, (float) gLook.z,
					Sector0Network::send
				);
			}
			handleActiveUavCameraTick(client, player, worldState, controller, uavCam, nowMs);
			return;
		}

		QaControlState.VehicleFrame qa = QaBridgeServer.isActive()
			? QaBridgeServer.controlState().sampleVehicleTick(nowMs)
			: QaControlState.VehicleFrame.EMPTY;

		boolean seatedBefore = worldState.localSeat().isPresent();
		SeatBinding seatedBinding = worldState.localSeat().orElse(null);
		VehicleClientEntity seatedVehicle = seatedBinding != null
			? worldState.vehicle(seatedBinding.vehicleId()).orElse(null)
			: null;
		VehicleAssets seatedAssets = null;
		SeatDef seatedSeatDef = null;
		if (seatedVehicle != null) {
			try {
				seatedAssets = assets.get(seatedVehicle.specId());
				seatedSeatDef = seatedAssets.spec().findSeat(seatedBinding.seatId()).orElse(null);
			} catch (RuntimeException ignored) {
			}
		}
		boolean hasCabInterior = OpticsState.hasCabInterior(seatedAssets, seatedSeatDef);
		OpticsState optics = Sector0ClientMod.opticsState();

		Vec3 eyePos = player.getEyePosition(1.0f);
		Vec3 lookVec = player.getViewVector(1.0f);

		boolean incapacitated = RadioInteractionResolver.isIncapacitated(worldState, player.getId());

		RadioClientState radioState = Sector0ClientMod.radioClientState();
		boolean canPtt = !incapacitated && radioState.handheldPresent() && radioState.handheldPower();
		boolean pttDown = canPtt && ((radioPtt != null && radioPtt.isDown()) || qa.pttHeld());
		if (pttDown != prevRadioPttDown) {
			applyPttTransition(pttDown, !incapacitated);
		}

		String heldItemId = seatedBefore
			? null
			: EquipmentAssetRegistry.resolveEquippedId(player.getMainHandItem(), player.getOffhandItem()).orElse(null);
		boolean ewToggleClicked = (ewToggle != null && ewToggle.consumeClick()) || qa.ewToggle();
		if (ewToggleClicked && !seatedBefore && !incapacitated
			&& EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(heldItemId)) {
			Sector0Network.send(new EwJammerMountAction(
				3, 0, 0,
				new double[] {eyePos.x, eyePos.y, eyePos.z},
				new float[] {(float) lookVec.x, (float) lookVec.y, (float) lookVec.z}
			));
			Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_TOGGLE_CLUNK, 0.72f, 1.0f);
		}

		boolean holdingEwJammerOnFoot = !seatedBefore && EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(heldItemId);
		cachedHoldingEwJammer = holdingEwJammerOnFoot;
		cachedHoldingTacticalRadio = !seatedBefore && EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(heldItemId);

		int resolvedLookTargetId = -1;
		long frameNs = Sector0WorldRenderer.frameTimeNs();
		if (!seatedBefore && !incapacitated) {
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

		VehicleMountHit ewMountHit = null;
		boolean validEwGroundHit = false;
		double[] ewGroundHitPos = null;
		int targetWorldJammerId = -1;
		EwJammerEntry aimedWorldJammerEntry = null;
		if (!seatedBefore && !incapacitated) {
			BlockHitResult shortClip = client.level.clip(
				new ClipContext(eyePos, eyePos.add(lookVec.scale(4.2)), ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, player)
			);
			double blockHitDist = shortClip.getType() != HitResult.Type.MISS
				? shortClip.getLocation().distanceTo(eyePos)
				: Double.POSITIVE_INFINITY;
			Optional<EwJammerEntry> aimedJammer = RadioInteractionResolver.raycastTargetJammer(
				eyePos.x, eyePos.y, eyePos.z, lookVec.x, lookVec.y, lookVec.z,
				radioState.jammers(), worldState, assets, frameNs,
				RadioInteractionResolver.EW_WORLD_INTERACT_MAX_DIST_M, blockHitDist
			);
			if (aimedJammer.isPresent()) {
				aimedWorldJammerEntry = aimedJammer.get();
				targetWorldJammerId = aimedWorldJammerEntry.jammerId();
			}
			if (holdingEwJammerOnFoot) {
				ewMountHit = RadioInteractionResolver.resolvePlacementSilhouette(
					false,
					false,
					heldItemId,
					eyePos.x, eyePos.y, eyePos.z, lookVec.x, lookVec.y, lookVec.z,
					worldState, assets, radioState, frameNs, blockHitDist
				).orElse(null);
				if (ewMountHit == null && shortClip.getType() != HitResult.Type.MISS) {
					double gDist = shortClip.getLocation().distanceTo(eyePos);
					Vec3 gn = Vec3.atLowerCornerOf(shortClip.getDirection().getUnitVec3i());
					validEwGroundHit = gDist <= RadioInteractionResolver.EW_GROUND_MAX_DIST_M
						&& gn.y >= RadioInteractionResolver.EW_GROUND_MIN_NORMAL_Y;
					if (validEwGroundHit) {
						Vec3 gp = shortClip.getLocation();
						ewGroundHitPos = new double[] {gp.x, gp.y, gp.z};
					}
				}
			}
		}
		cachedAimingVehicleForEwMount = holdingEwJammerOnFoot && ewMountHit != null;
		cachedEwMountHit = holdingEwJammerOnFoot ? ewMountHit : null;
		cachedEwGroundHitPos = (holdingEwJammerOnFoot && validEwGroundHit) ? ewGroundHitPos : null;
		cachedTargetWorldJammerId = targetWorldJammerId;
		cachedAimedWorldJammer = aimedWorldJammerEntry;

		UavLauncherClientState nearLauncher = (!seatedBefore && !incapacitated)
			? findNearestFriendlyLauncher(worldState, player, 3.5)
			: null;
		UavClientEntity nearRecoverableUav = (!seatedBefore && !incapacitated)
			? findNearestRecoverableFriendlyUav(worldState, player, 5.0)
			: null;

		boolean aimingCabRadio = false;
		ScreenAnchor cabAnchor = null;
		if (seatedBefore && !incapacitated && seatedVehicle != null && seatedAssets != null
			&& hasCabInterior && optics.isFirstPersonCab() && seatedAssets.spec().cabRadio() != null) {
			Camera cabCam = client.gameRenderer != null ? client.gameRenderer.mainCamera() : null;
			if (cabCam != null && cabCam.isInitialized()) {
				Vec3 cabEye = cabCam.position();
				Vector3fc cabFwd = cabCam.forwardVector();
				Vec3 cabDir = normalizeOrForward(new Vec3(cabFwd.x(), cabFwd.y(), cabFwd.z()));
				InterpolatedVehiclePose cabPose = Sector0WorldRenderer.interpolatePoseNs(seatedVehicle, seatedAssets, frameNs);
				OptionalDouble panelHit = RadioInteractionResolver.raycastCabRadioPanel(
					cabEye.x, cabEye.y, cabEye.z, cabDir.x, cabDir.y, cabDir.z,
					true, cabPose, seatedAssets.spec()
				);
				if (panelHit.isPresent()) {
					aimingCabRadio = true;
					CabRadioDef cabRadio = seatedAssets.spec().cabRadio();
					String panelBone = cabPose.hullBones().containsKey(cabRadio.panelBone())
						? cabRadio.panelBone()
						: cabRadio.parentBone();
					double[] centerW = cabPose.toWorldPoint(panelBone, cabRadio.centerU(), 1.8f);
					Vector3f camRel = new Vector3f(
						(float) (centerW[0] - cabEye.x),
						(float) (centerW[1] - cabEye.y),
						(float) (centerW[2] - cabEye.z)
					);
					float invU = 1.0f / Math.max(seatedAssets.spec().unitsPerMeter(), 1.0f);
					float[] heU = cabRadio.halfExtentsU();
					float radiusM = (float) Math.hypot(heU[0] * invU, heU[1] * invU);
					Matrix4f viewProj = cabCam.getViewRotationProjectionMatrix(new Matrix4f());
					var win = client.getWindow();
					cabAnchor = RadioInteractionResolver.projectCabRadioAnchor(
						camRel, radiusM, viewProj, win.getGuiScaledWidth(), win.getGuiScaledHeight()
					);
				}
			}
		}
		cachedAimingCabRadioVehicleId = aimingCabRadio && seatedVehicle != null ? seatedVehicle.vehicleId() : -1;
		cachedCabRadioAnchor = cabAnchor;

		cachedAimedMedicalTarget = (!seatedBefore && !incapacitated)
			? findAimedMedicalTarget(client, player, worldState, eyePos, lookVec)
			: null;

		boolean enterPressed = enterExit.consumeClick() || qa.enterExit();
		boolean cabDoorsPressed = (cabDoors != null && cabDoors.consumeClick()) || qa.cabDoors();
		boolean shareCabKey = cabDoors != null && enterExit != null && enterExit.same(cabDoors);
		boolean shareFpeKey = cabDoors != null && fireExtinguisher != null && cabDoors.same(fireExtinguisher);
		controller.setKeyConflicts(shareCabKey, shareFpeKey);

		InteractFResolution fRes = RadioInteractionResolver.resolveInteractF(
			incapacitated,
			seatedBefore,
			heldItemId,
			ewMountHit != null,
			ewMountHit != null ? ewMountHit.vehicleId() : -1,
			validEwGroundHit,
			targetWorldJammerId
		);
		if (cabDoorsPressed && fRes.action() != InteractFAction.FALLBACK_CAB_DOORS) {
			drainVanillaMapping(client.options.keySwapOffhand);
			switch (fRes.action()) {
				case ATTACH_EW_TO_VEHICLE -> Sector0Network.send(new EwJammerMountAction(
					0, 0, fRes.vehicleId(),
					new double[] {eyePos.x, eyePos.y, eyePos.z},
					new float[] {(float) lookVec.x, (float) lookVec.y, (float) lookVec.z}
				));
				case PLACE_EW_ON_GROUND -> Sector0Network.send(new EwJammerMountAction(
					1, 0, 0,
					new double[] {eyePos.x, eyePos.y, eyePos.z},
					new float[] {(float) lookVec.x, (float) lookVec.y, (float) lookVec.z}
				));
				case PICKUP_WORLD_EW -> Sector0Network.send(new EwJammerMountAction(
					2, fRes.jammerId(), 0,
					new double[] {eyePos.x, eyePos.y, eyePos.z},
					new float[] {(float) lookVec.x, (float) lookVec.y, (float) lookVec.z}
				));
				default -> {}
			}
			cabDoorsPressed = false;
		} else if (cabDoorsPressed && !seatedBefore && !incapacitated && cachedAimedMedicalTarget != null) {
			drainVanillaMapping(client.options.keySwapOffhand);
			InventoryEntry preArmed = resolveSelectedMedicalEntry(player);
			if (preArmed != null) {
				Sector0ClientMod.medicalHintProfile().markFirstPickupSeen(preArmed.itemId());
			}
			client.gui.setScreen(new MedicalInspectionScreen(
				cachedAimedMedicalTarget.targetKind(),
				cachedAimedMedicalTarget.targetId(),
				cachedAimedMedicalTarget.label(),
				preArmed
			));
			cabDoorsPressed = false;
			return;
		}

		boolean fpeKeyPressed = fireExtinguisher.consumeClick();
		boolean qaCabDoorPulse = qa.fpe()
			&& (!seatedBefore || (hasCabInterior && seatedVehicle != null && !seatedVehicle.isFireActive()));
		boolean fpePressed = fpeKeyPressed || (qa.fpe() && !qaCabDoorPulse);
		if (qaCabDoorPulse) {
			cabDoorsPressed = true;
		}
		if (seatedBefore && shareFpeKey && seatedVehicle != null) {
			if (seatedVehicle.isFireActive()) {
				cabDoorsPressed = false;
			} else if (hasCabInterior && VehicleInputController.hasCabDoors(seatedAssets)) {
				fpePressed = false;
			}
		}
		if ((enterPressed || cabDoorsPressed) && (seatedBefore || resolvedLookTargetId >= 0)) {
			while (client.options.keySwapOffhand.consumeClick()) {
				// Prevent vanilla F offhand swap when boarding, exiting, or opening cab doors.
			}
			if ((enterPressed && enterExit != null && enterExit.same(client.options.keyInventory))
				|| (cabDoorsPressed && cabDoors != null && cabDoors.same(client.options.keyInventory))) {
				while (client.options.keyInventory.consumeClick()) {
					// Prevent vanilla E inventory screen when boarding or exiting a vehicle.
				}
			}
		}

		boolean useDown = client.options.keyUse.isDown();
		boolean useRising = (useDown && !prevUseDown) || qa.useItem();
		boolean attackDown = client.options.keyAttack.isDown();
		boolean attackRising = attackDown && !prevAttackDown;
		boolean shiftDown = client.hasShiftDown() || client.options.keyShift.isDown() || qa.shiftHeld();

		if (!seatedBefore && !incapacitated) {
			if (consumeAllClicks(uavCameraFeed)) {
				int targetId = selectPreferredCameraUavId(worldState, uavCam.lastAttachedUavId());
				if (targetId > 0) {
					Sector0Network.send(new UavCameraSwitch(UavCameraState.SWITCH_ENTER_FEED, targetId));
				}
			}
			if (consumeAllClicks(uavNext)) {
				Sector0Network.send(new UavCameraSwitch(UavCameraState.SWITCH_CYCLE_NEXT, 0));
			}
			if (consumeAllClicks(uavPrev)) {
				Sector0Network.send(new UavCameraSwitch(UavCameraState.SWITCH_CYCLE_PREV, 0));
			}
			drainKeyClicks(uavPayloadDrop);
		} else {
			drainKeyClicks(uavTablet);
			drainKeyClicks(uavCameraFeed);
			drainKeyClicks(uavNext);
			drainKeyClicks(uavPrev);
			drainKeyClicks(uavPayloadDrop);
		}

		boolean suppressRepairKey = false;
		if (!seatedBefore && !incapacitated) {
			boolean cancelRepairClicked = grenadePinActive && !grenadeCooked && fieldRepair != null && fieldRepair.consumeClick();
			suppressRepairKey = cancelRepairClicked;
			stepOnFootGrenade(
				heldItemId,
				eyePos.x, eyePos.y, eyePos.z,
				(float) lookVec.x, (float) lookVec.y, (float) lookVec.z,
				attackDown, attackRising, useRising, shiftDown, cancelRepairClicked,
				Sector0Network::send
			);
			if (grenadePinActive) {
				while (client.options.keyAttack.consumeClick()) {}
				while (client.options.keyUse.consumeClick()) {}
			}
		} else {
			if (grenadePinActive && !grenadeCooked && seatedBefore) {
				cancelUncookedGrenadeOnTransition(
					eyePos.x, eyePos.y, eyePos.z,
					(float) lookVec.x, (float) lookVec.y, (float) lookVec.z,
					Sector0Network::send
				);
			} else {
				clearGrenadeLocalState();
			}
		}
		prevAttackDown = attackDown;

		if (!seatedBefore && !incapacitated && resolvedLookTargetId < 0 && enterPressed) {
			if (nearLauncher != null) {
				drainVanillaMapping(client.options.keySwapOffhand);
				while (client.options.keyInventory.consumeClick()) {}
				if (shiftDown) {
					Sector0Network.send(new UavLauncherInteract(nearLauncher.launcherId(), 3, 0.0f));
				} else {
					Sector0Network.send(new UavLauncherInteract(nearLauncher.launcherId(), 0, 0.0f));
					Sector0ClientMod.openUavLauncherControlScreen(nearLauncher.launcherId());
				}
				enterPressed = false;
			} else if (nearRecoverableUav != null) {
				drainVanillaMapping(client.options.keySwapOffhand);
				while (client.options.keyInventory.consumeClick()) {}
				Sector0Network.send(new UavEquipmentAction(
					4,
					nearRecoverableUav.uavId(),
					new double[] {eyePos.x, eyePos.y, eyePos.z},
					new float[] {(float) lookVec.x, (float) lookVec.y, (float) lookVec.z},
					nearRecoverableUav.specId(),
					false, "", false
				));
				enterPressed = false;
			} else if (shiftDown && isConfigurableDroneItemId(heldItemId)) {
				while (client.options.keyInventory.consumeClick()) {}
				Sector0ClientMod.openUavWorkbenchScreen(heldItemId);
				enterPressed = false;
			}
		}

		boolean mmbDown = client.options.keyPickItem.isDown();
		boolean mmbPressed = mmbDown && !prevMmbDown;
		prevMmbDown = mmbDown;
		boolean spotPressed = (spotTarget != null && spotTarget.consumeClick()) || mmbPressed;

		RightClickResolution rmbRes = RadioInteractionResolver.resolveRightClick(
			incapacitated,
			seatedBefore,
			hasCabInterior && optics.isFirstPersonCab(),
			seatedVehicle != null ? seatedVehicle.vehicleId() : -1,
			aimingCabRadio,
			heldItemId,
			targetWorldJammerId
		);
		boolean rmbHandledByEquipment = false;
		if (!grenadePinActive && rmbRes.action() != RightClickAction.FALLBACK_VANILLA_OR_VEHICLE && rmbRes.action() != RightClickAction.NONE) {
			boolean useClicked = false;
			while (client.options.keyUse.consumeClick()) {
				useClicked = true;
			}
			client.options.keyUse.setDown(false);
			if (useRising || useClicked) {
				switch (rmbRes.action()) {
					case OPEN_VEHICLE_RADIO -> {
						CabRadioStyle style = (seatedAssets != null && seatedAssets.spec().cabRadio() != null)
							? seatedAssets.spec().cabRadio().style()
							: CabRadioStyle.RU_ANALOG_AMBER;
						ScreenAnchor anchor = cachedCabRadioAnchor != null
							? cachedCabRadioAnchor
							: RadioInteractionResolver.FALLBACK_ANCHOR;
						Sector0ClientMod.openVehicleRadioScreen(rmbRes.vehicleId(), style, anchor);
						rmbHandledByEquipment = true;
					}
					case OPEN_CARRIED_EW_CONFIG -> {
						if (shiftDown) {
							Sector0ClientMod.openEwJammerScreen(0);
						} else {
							Sector0Network.send(new UavEquipmentAction(
								0, 0,
								new double[] {eyePos.x, eyePos.y, eyePos.z},
								new float[] {(float) lookVec.x, (float) lookVec.y, (float) lookVec.z},
								EquipmentAssetRegistry.ID_EW_JAMMER_DOME, false, "", false
							));
						}
						rmbHandledByEquipment = true;
					}
					case OPEN_TACTICAL_RADIO -> {
						Sector0ClientMod.openTacticalRadioScreen();
						rmbHandledByEquipment = true;
					}
					case OPEN_WORLD_EW_CONFIG -> {
						Sector0ClientMod.openEwJammerScreen(rmbRes.jammerId());
						rmbHandledByEquipment = true;
					}
					default -> {}
				}
			}
		} else if (!seatedBefore && !incapacitated && !grenadePinActive && isOnFootUavRightClickItem(heldItemId)) {
			boolean useClicked = false;
			while (client.options.keyUse.consumeClick()) {
				useClicked = true;
			}
			client.options.keyUse.setDown(false);
			if (useRising || useClicked) {
				rmbHandledByEquipment = handleOnFootUavItemRightClick(
					player, worldState, heldItemId, shiftDown, eyePos, lookVec
				);
			}
		}

		if (!rmbHandledByEquipment && !seatedBefore && !incapacitated && heldMedMain != null && MedicalAssetRegistry.isMedicalItem(heldMedMain)) {
			boolean useClicked = false;
			while (client.options.keyUse.consumeClick()) {
				useClicked = true;
			}
			client.options.keyUse.setDown(false);
			if (useRising || useClicked) {
				Sector0ClientMod.medicalHintProfile().markFirstPickupSeen(heldMedMain);
				int slot = player.getInventory().getSelectedSlot();
				ItemStack stack = player.getMainHandItem();
				if (MedicalAssetRegistry.isBlisterItem(heldMedMain)) {
					client.gui.setScreen(new BlisterPackScreen(
						slot, heldMedMain, MedicalAssetRegistry.readBlisterMask(stack)
					));
				} else if (MedicalAssetRegistry.isSyringeItem(heldMedMain)) {
					client.gui.setScreen(new SyringeDoseScreen(
						MedicalClientState.TARGET_SELF, player.getId(), BodyZone.LEFT_ARM,
						slot, heldMedMain, MedicalAssetRegistry.readCharges(stack), null
					));
				} else {
					InventoryEntry entry = resolveSelectedMedicalEntry(player);
					client.gui.setScreen(new MedicalInspectionScreen(
						MedicalClientState.TARGET_SELF, player.getId(), "Ваше состояние", entry
					));
				}
				rmbHandledByEquipment = true;
			}
		}

		// On-foot single-click / hold RMB Tarkov provision consumption loop (0x2A).
		var provCtrl = Sector0ClientMod.provisionLoopController();
		if (!seatedBefore && !incapacitated && heldMedMain != null && MedicalAssetRegistry.isProvisionItem(heldMedMain)) {
			boolean useClicked = false;
			while (client.options.keyUse.consumeClick()) {
				useClicked = true;
			}
			int slot = player.getInventory().getSelectedSlot();
			ItemStack stack = player.getMainHandItem();
			int charges = MedicalAssetRegistry.readCharges(stack);
			boolean isDrink = MedicalAssetRegistry.ID_WATER_BOTTLE.equals(heldMedMain)
				|| MedicalAssetRegistry.ID_CANTEEN_WATER.equals(heldMedMain)
				|| MedicalAssetRegistry.ID_ENERGY_DRINK.equals(heldMedMain);
			boolean statFull = worldState.localDetailedMedical()
				.map(d -> isDrink ? d.hydration() >= 99.5f : d.energy() >= 99.5f)
				.orElse(false);
			if ((useRising || useClicked) && charges > 0) {
				Sector0ClientMod.medicalHintProfile().markFirstPickupSeen(heldMedMain);
				provCtrl.beginOrContinue(slot, heldMedMain, true, useDown, statFull);
			}
			if (provCtrl.isActive()) {
				boolean lmbDown = client.options.keyAttack.isDown();
				boolean sprinting = player.isSprinting() || client.options.keySprint.isDown();
				provCtrl.tick(0.05f, useDown, lmbDown, sprinting, statFull || charges <= 0);
			}
		} else if (provCtrl.isActive()) {
			provCtrl.cancel();
		}

		boolean arrowLeft = seatedBefore && InputConstants.isKeyDown(InputConstants.KEY_LEFT);
		boolean arrowRight = seatedBefore && InputConstants.isKeyDown(InputConstants.KEY_RIGHT);
		boolean arrowUp = seatedBefore && InputConstants.isKeyDown(InputConstants.KEY_UP);
		boolean arrowDown = seatedBefore && InputConstants.isKeyDown(InputConstants.KEY_DOWN);
		int quadrantAzStep = (arrowRight ? 1 : 0) - (arrowLeft ? 1 : 0);
		int quadrantElStep = (arrowUp ? 1 : 0) - (arrowDown ? 1 : 0);
		boolean anyArrowDown = arrowLeft || arrowRight || arrowUp || arrowDown;

		boolean allowRmbBoardFallback = rmbRes.action() == RightClickAction.FALLBACK_VANILLA_OR_VEHICLE;
		boolean rmbBoardPressed = false;
		if (!seatedBefore && resolvedLookTargetId >= 0 && allowRmbBoardFallback) {
			VehicleClientEntity lookVehicle = worldState.vehicle(resolvedLookTargetId).orElse(null);
			if (lookVehicle != null) {
				try {
					VehicleAssets lookAssets = assets.get(lookVehicle.specId());
					if (VehicleInputController.hasCabDoors(lookAssets)) {
						InterpolatedVehiclePose lookInterp = Sector0WorldRenderer.interpolatePoseNs(
							lookVehicle, lookAssets, Sector0WorldRenderer.frameTimeNs()
						);
						boolean leftSide = VehicleInputController.isPlayerOnLeftDoorSide(
							lookVehicle, lookInterp, player.getX(), player.getY(), player.getZ()
						);
						if (lookVehicle.isCabDoorOpen(leftSide)) {
							boolean useClicked = false;
							while (client.options.keyUse.consumeClick()) {
								useClicked = true;
							}
							rmbBoardPressed = useRising || useClicked || qa.opticsToggle();
						}
					}
				} catch (RuntimeException ignored) {
				}
			}
		}

		boolean opticsToggle = (!rmbBoardPressed && !rmbHandledByEquipment && rmbRes.action() != RightClickAction.OPEN_VEHICLE_RADIO
				&& seatedBefore && (useRising || qa.opticsToggle()))
			|| (shiftDown && !prevShiftDown && seatedBefore && !enterPressed && !anyArrowDown);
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
			optics.clampVehicleCameraMode(hasCabInterior);
			boolean f5Pressed = qaTogglePerspective;
			while (client.options.keyTogglePerspective.consumeClick()) {
				f5Pressed = true;
			}
			if (f5Pressed) {
				if (optics.firstPersonOptics()) {
					optics.setFirstPersonOptics(false);
				}
				optics.cycleVehicleCameraMode(hasCabInterior);
			}
			if (client.options.getCameraType() != CameraType.FIRST_PERSON) {
				client.options.setCameraType(CameraType.FIRST_PERSON);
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
			drainVanillaMapping(client.options.keyPickItem);
		} else if (spotPressed) {
			while (client.options.keyPickItem.consumeClick()) {
			}
		}

		int scrollDelta = pendingScrollDelta;
		pendingScrollDelta = 0;

		boolean freeLookHeld = (freeLook != null && freeLook.isDown()) || optics.isNonAimingCameraMode();
		boolean wasBoresight = optics.isBoresightCoupledOptic();
		float[] aimWorld = computeAimWorld(client, player, worldState, assets, optics);
		Vec3 effectiveEyePos = eyePos;
		Vec3 effectiveLookVec = lookVec;
		if (seatedBefore) {
			Camera cam = client.gameRenderer.mainCamera();
			if (cam != null && cam.isInitialized()) {
				effectiveEyePos = cam.position();
				Vector3fc fwd = cam.forwardVector();
				effectiveLookVec = normalizeOrForward(new Vec3(fwd.x(), fwd.y(), fwd.z()));
			}
		}
		InputSnapshot snapshot = InputSnapshot.builder()
			.localPlayerEntityId(player.getId())
			.playerPos(player.getX(), player.getY(), player.getZ())
			.eyePos(effectiveEyePos.x, effectiveEyePos.y, effectiveEyePos.z)
			.lookDir((float) effectiveLookVec.x, (float) effectiveLookVec.y, (float) effectiveLookVec.z)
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
			.fireExtinguisherPressed(fpePressed)
			.headlightsTogglePressed(headlights.consumeClick() || qa.headlights())
			.stabilizerTogglePressed(stabilizer.consumeClick() || qa.stabilizer())
			.repairTogglePressed(!suppressRepairKey && (fieldRepair.consumeClick() || qa.repair()))
			.essTogglePressed(essSmoke.consumeClick() || qa.ess())
			.hunterKillerTogglePressed(hunterKiller.consumeClick() || qa.hunterKiller())
			.commanderSlewPressed(qa.commanderSlew())
			.irSpotlightTogglePressed(irSpotlight.consumeClick() || qa.irSpotlight())
			.deployTogglePressed(deployToggle != null && deployToggle.consumeClick())
			.podReloadPressed(podReload != null && podReload.consumeClick())
			.spotTargetPressed(spotPressed)
			.indirectChargeCyclePressed(indirectCharge != null && indirectCharge.consumeClick())
			.indirectArcTogglePressed(indirectArc != null && indirectArc.consumeClick())
			.quadrantAzimuthStep(quadrantAzStep)
			.quadrantElevationStep(quadrantElStep)
			.ammoSlotRequested(ammoSlotRequested)
			.opticsTogglePressed(opticsToggle)
			.zoomCyclePressed(zoomCycle.consumeClick() || qa.zoomCycle())
			.scrollZoomDelta(scrollDelta)
			.sensorModeTogglePressed(sensorMode.consumeClick() || qa.sensorToggle())
			.freeLookHeld(freeLookHeld)
			.cabDoorsPressed(cabDoorsPressed)
			.rmbBoardPressed(rmbBoardPressed)
			.enterExitSharesCabDoorsKey(shareCabKey)
			.aimWorld(aimWorld)
			.build();

		controller.tick(snapshot, nowMs);
		if (controller.consumePendingCabDoorSound()) {
			Sector0ClientMod.audioEngine().playCabDoorClank(client);
		}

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
		boolean fcsIndependentPitch = OpticsState.isFcsIndependentPitch(
			va.spec(), vehicle.currState(), optics.activeFirstPersonOpticRole(seat.vehicleId())
		);
		if (!fcsIndependentPitch) {
			player.setXRot(borePitch);
			player.xRotO = borePitch;
		}
		optics.setGunnerLeadDeg(0.0f, 0.0f);
	}

	static final double THIRD_PERSON_PARALLAX_NEAR_M = 6.0;
	static final double THIRD_PERSON_PARALLAX_FAR_M = 18.0;

	private record ThirdPersonPivots(Vec3 turretPivot, Vec3 orbitPivot) {}

	private static Vec3 normalizeOrForward(Vec3 vec) {
		if (vec == null
			|| !Double.isFinite(vec.x) || !Double.isFinite(vec.y) || !Double.isFinite(vec.z)
			|| vec.lengthSqr() < 1e-8) {
			return new Vec3(0.0, 0.0, -1.0);
		}
		return vec.normalize();
	}

	private static float[] computeAimWorld(
		Minecraft client,
		LocalPlayer player,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		OpticsState optics
	) {
		Camera cam = client.gameRenderer.mainCamera();
		SeatBinding seat = worldState.localSeat().orElse(null);
		if (seat != null && optics.isBoresightCoupledOptic()) {
			// Gunner/RCWS camera is locked to boresight; project far along desired look direction from
			// the matching server gimbal pivot so close walls never introduce lateral optic-to-turret
			// parallax that prevents the turret from converging onto the white cursor dot in 10x optics.
			Vec3 dir = normalizeOrForward(Entity.calculateViewVector(player.getXRot(), player.getYRot()));
			Vec3 pivot = resolveBoresightPivot(worldState, assets, seat, optics);
			Vec3 origin = pivot != null
				? pivot
				: ((cam != null && cam.isInitialized()) ? cam.position() : player.getEyePosition(1.0f));
			Vec3 farTarget = origin.add(dir.scale(VehicleInputController.MAX_AIM_DISTANCE_M));
			return VehicleInputController.sanitizeAimWorld(
				new float[] {(float) farTarget.x, (float) farTarget.y, (float) farTarget.z}
			);
		}
		if (seat != null && !optics.firstPersonOptics()) {
			// 3rd-person seated aim uses the un-shaken player view direction and un-lagged vehicle pose
			// pivots so CameraShakeController and spring-arm pivot lag never feed jitter into turret aim.
			Vec3 cleanDir = normalizeOrForward(Entity.calculateViewVector(player.getXRot(), player.getYRot()));
			ThirdPersonPivots pivots = resolveThirdPersonPivots(worldState, assets, seat);
			Vec3 fallbackPos = (cam != null && cam.isInitialized()) ? cam.position() : player.getEyePosition(1.0f);
			Vec3 orbitPivot = pivots != null ? pivots.orbitPivot() : fallbackPos;
			Vec3 turretPivot = pivots != null ? pivots.turretPivot() : orbitPivot;
			Vec3 clipStart = orbitPivot.add(cleanDir.scale(1.5));
			Vec3 end = orbitPivot.add(cleanDir.scale(VehicleInputController.MAX_AIM_DISTANCE_M));
			BlockHitResult hit = client.level.clip(
				new ClipContext(clipStart, end, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, player)
			);
			Vec3 blockHit = hit.getType() != HitResult.Type.MISS ? hit.getLocation() : null;
			Vec3 nearestHit = pickNearestAimHit(
				clipStart, cleanDir, blockHit, VehicleInputController.MAX_AIM_DISTANCE_M - 1.5,
				seat.vehicleId(), worldState, assets, Sector0WorldRenderer.frameTimeNs()
			);
			Vec3 target = resolveThirdPersonAimWorld(turretPivot, cleanDir, nearestHit);
			return VehicleInputController.sanitizeAimWorld(
				new float[] {(float) target.x, (float) target.y, (float) target.z}
			);
		}
		if (seat != null) {
			// Commander / non-boresight 1st-person sight: strip CameraShakeController from view vector
			// while matching CameraMixin's pitch clamp.
			Vec3 camPos = (cam != null && cam.isInitialized()) ? cam.position() : player.getEyePosition(1.0f);
			float clampedPitch = optics.activeFirstPersonOpticRole(seat.vehicleId()) == OpticsState.FirstPersonOpticRole.COMMANDER
				? Math.clamp(player.getXRot(), -60.0f, 15.0f)
				: Math.clamp(player.getXRot(), -89.0f, 89.0f);
			Vec3 dir = normalizeOrForward(Entity.calculateViewVector(clampedPitch, player.getYRot()));
			Vec3 clipStart = camPos.add(dir.scale(1.5));
			Vec3 end = camPos.add(dir.scale(VehicleInputController.MAX_AIM_DISTANCE_M));
			BlockHitResult hit = client.level.clip(
				new ClipContext(clipStart, end, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, player)
			);
			Vec3 blockHit = hit.getType() != HitResult.Type.MISS ? hit.getLocation() : null;
			Vec3 nearestHit = pickNearestAimHit(
				clipStart, dir, blockHit, VehicleInputController.MAX_AIM_DISTANCE_M - 1.5,
				seat.vehicleId(), worldState, assets, Sector0WorldRenderer.frameTimeNs()
			);
			Vec3 target = nearestHit != null ? nearestHit : end;
			return VehicleInputController.sanitizeAimWorld(
				new float[] {(float) target.x, (float) target.y, (float) target.z}
			);
		}

		Vec3 camPos;
		Vec3 dir;
		if (cam != null && cam.isInitialized()) {
			camPos = cam.position();
			Vector3fc fwd = cam.forwardVector();
			dir = new Vec3(fwd.x(), fwd.y(), fwd.z());
		} else {
			camPos = player.getEyePosition(1.0f);
			dir = player.getViewVector(1.0f);
		}
		dir = normalizeOrForward(dir);
		Vec3 end = camPos.add(dir.scale(VehicleInputController.MAX_AIM_DISTANCE_M));
		BlockHitResult hit = client.level.clip(
			new ClipContext(camPos, end, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, player)
		);
		Vec3 target = hit.getType() != HitResult.Type.MISS ? hit.getLocation() : end;
		return VehicleInputController.sanitizeAimWorld(
			new float[] {(float) target.x, (float) target.y, (float) target.z}
		);
	}

	static Vec3 pickNearestAimHit(
		Vec3 clipStart,
		Vec3 dir,
		Vec3 blockHit,
		double maxDist,
		int excludeVehicleId,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		long frameTimeNs
	) {
		Vec3 normDir = normalizeOrForward(dir);
		double limitDist = blockHit != null ? Math.min(maxDist, clipStart.distanceTo(blockHit)) : maxDist;
		OptionalDouble vehDist = VehicleCollisionHelper.raycastOtherVehicleDistance(
			clipStart.x, clipStart.y, clipStart.z,
			normDir.x, normDir.y, normDir.z,
			limitDist, excludeVehicleId, worldState, assets, frameTimeNs
		);
		if (vehDist.isPresent() && vehDist.getAsDouble() < limitDist) {
			return clipStart.add(normDir.scale(vehDist.getAsDouble()));
		}
		return blockHit;
	}

	static Vec3 resolveThirdPersonAimWorld(Vec3 turretPivot, Vec3 cleanDir, Vec3 blockHit) {
		Vec3 baseDir = normalizeOrForward(cleanDir);
		Vec3 aimDir = baseDir;
		if (blockHit != null
			&& Double.isFinite(blockHit.x) && Double.isFinite(blockHit.y) && Double.isFinite(blockHit.z)) {
			Vec3 toHit = blockHit.subtract(turretPivot);
			double horizDist = Math.hypot(toHit.x, toHit.z);
			if (toHit.lengthSqr() >= 1e-6 && horizDist > THIRD_PERSON_PARALLAX_NEAR_M) {
				Vec3 hitDir = toHit.normalize();
				if (horizDist >= THIRD_PERSON_PARALLAX_FAR_M) {
					aimDir = hitDir;
				} else {
					double u = (horizDist - THIRD_PERSON_PARALLAX_NEAR_M)
						/ (THIRD_PERSON_PARALLAX_FAR_M - THIRD_PERSON_PARALLAX_NEAR_M);
					double s = u * u * (3.0 - 2.0 * u);
					aimDir = normalizeOrForward(baseDir.scale(1.0 - s).add(hitDir.scale(s)));
				}
			}
		}
		return turretPivot.add(aimDir.scale(VehicleInputController.MAX_AIM_DISTANCE_M));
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

	private static ThirdPersonPivots resolveThirdPersonPivots(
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
			String yawBone = va.spec().turret().yawBone();
			double[] tp = interp.toWorldPoint(yawBone, new float[] {0.0f, 36.0f, -3.0f}, 2.25f);
			double[] op = interp.toWorldPoint(yawBone, new float[] {0.0f, 56.0f, -3.0f}, 3.5f);
			return new ThirdPersonPivots(new Vec3(tp[0], tp[1], tp[2]), new Vec3(op[0], op[1], op[2]));
		} catch (RuntimeException ex) {
			double[] p = vehicle.currState().pos();
			return new ThirdPersonPivots(
				new Vec3(p[0], p[1] + 2.25, p[2]),
				new Vec3(p[0], p[1] + 3.5, p[2])
			);
		}
	}

	private static Vec3 resolveTurretPivot(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		SeatBinding seat
	) {
		ThirdPersonPivots pivots = resolveThirdPersonPivots(worldState, assets, seat);
		return pivots != null ? pivots.turretPivot() : null;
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

	private static boolean consumeAllClicks(KeyMapping key) {
		if (key == null) {
			return false;
		}
		boolean clicked = false;
		while (key.consumeClick()) {
			clicked = true;
		}
		return clicked;
	}

	private static void drainKeyClicks(KeyMapping key) {
		if (key != null) {
			while (key.consumeClick()) {}
		}
	}

	private static void drainVanillaMapping(KeyMapping key) {
		drainKeyClicks(key);
		if (key != null) {
			key.setDown(false);
		}
	}

	private static void drainAllClicks() {
		if (!registered) {
			pendingScrollDelta = 0;
			return;
		}
		drainKeyClicks(enterExit);
		drainKeyClicks(seatPrev);
		drainKeyClicks(seatNext);
		drainKeyClicks(lrfPing);
		drainKeyClicks(smokeDeploy);
		drainKeyClicks(fireExtinguisher);
		drainKeyClicks(headlights);
		drainKeyClicks(stabilizer);
		drainKeyClicks(zoomCycle);
		drainKeyClicks(sensorMode);
		drainKeyClicks(brake);
		drainKeyClicks(freeLook);
		drainKeyClicks(fieldRepair);
		drainKeyClicks(essSmoke);
		drainKeyClicks(hunterKiller);
		drainKeyClicks(irSpotlight);
		drainKeyClicks(shadersMenu);
		drainKeyClicks(artilleryMap);
		drainKeyClicks(deployToggle);
		drainKeyClicks(podReload);
		drainKeyClicks(spotTarget);
		drainKeyClicks(indirectCharge);
		drainKeyClicks(indirectArc);
		drainKeyClicks(cabDoors);
		drainKeyClicks(radioPtt);
		drainKeyClicks(ewToggle);
		drainKeyClicks(uavTablet);
		drainKeyClicks(uavCameraFeed);
		drainKeyClicks(uavPrev);
		drainKeyClicks(uavNext);
		drainKeyClicks(uavPayloadDrop);
		drainKeyClicks(medicalInspect);
		pendingScrollDelta = 0;
	}

	private static KeyMapping registerKey(String translationKey, Category category) {
		Integer keyCode = DEFAULT_KEY_CODES.get(translationKey);
		if (keyCode == null) {
			throw new IllegalStateException("Missing default key code for " + translationKey);
		}
		return KeyMappingHelper.registerKeyMapping(new KeyMapping(translationKey, keyCode, category));
	}

	private static void handleActiveUavCameraTick(
		Minecraft client,
		LocalPlayer player,
		ClientWorldState worldState,
		VehicleInputController controller,
		UavCameraState uavCam,
		long nowMs
	) {
		if (client.options.getCameraType() != CameraType.FIRST_PERSON) {
			client.options.setCameraType(CameraType.FIRST_PERSON);
		}
		controller.reconcileState(player.getId());

		int activeUavId = uavCam.activeUavId();
		if (consumeAllClicks(uavCameraFeed)) {
			uavCam.detach();
			Sector0Network.send(new UavCameraSwitch(UavCameraState.SWITCH_EXIT_FEED, activeUavId));
			EquipmentWorldRenderer.setControllerStickInput(0.0f, 0.0f, 0.0f, 0.0f);
			onExternalUavCameraExit(client);
			return;
		}
		if (consumeAllClicks(uavNext)) {
			Sector0Network.send(new UavCameraSwitch(UavCameraState.SWITCH_CYCLE_NEXT, activeUavId));
		}
		if (consumeAllClicks(uavPrev)) {
			Sector0Network.send(new UavCameraSwitch(UavCameraState.SWITCH_CYCLE_PREV, activeUavId));
		}

		if (consumeAllClicks(sensorMode)) {
			uavCam.toggleFlir();
		}
		if (consumeAllClicks(zoomCycle)) {
			uavCam.cycleZoom();
		}
		if (pendingScrollDelta != 0) {
			uavCam.adjustZoom(pendingScrollDelta > 0 ? 1 : -1);
			pendingScrollDelta = 0;
		}

		boolean tabDown = InputConstants.isKeyDown(InputConstants.KEY_TAB);
		boolean tabRising = tabDown && !prevUavTabDown;
		prevUavTabDown = tabDown;

		boolean jumpDown = client.options.keyJump.isDown();
		boolean jumpRising = jumpDown && !prevUavJumpDown;
		prevUavJumpDown = jumpDown;

		boolean attackDown = client.options.keyAttack.isDown();
		boolean attackRising = attackDown && !prevAttackDown;
		prevAttackDown = attackDown;

		boolean mmbDown = client.options.keyPickItem.isDown();
		boolean mmbRising = mmbDown && !prevMmbDown;
		prevMmbDown = mmbDown;

		boolean dropKeyClicked = consumeAllClicks(uavPayloadDrop);
		boolean repairClicked = consumeAllClicks(fieldRepair);
		boolean lrfClicked = consumeAllClicks(lrfPing);
		boolean clearLockClicked = consumeAllClicks(hunterKiller);
		boolean spotClicked = consumeAllClicks(spotTarget) || mmbRising;

		CameraFeedMode mode = uavCam.feedMode();
		int gimbalAction = 0;
		int fpvFlags = 0;

		if (tabRising) {
			if (mode == CameraFeedMode.FPV_CAM) {
				uavCam.toggleAcroMode();
			} else if (mode == CameraFeedMode.MAVIC_GIMBAL) {
				uavCam.toggleNadirMode();
				gimbalAction = 2;
			}
		}
		if (jumpRising) {
			if (mode == CameraFeedMode.PUMA_GIMBAL) {
				uavCam.toggleGroundLock();
				gimbalAction = 1;
			} else if (mode == CameraFeedMode.LANCET_NOSE) {
				gimbalAction = 3;
			}
		}
		if (lrfClicked && mode == CameraFeedMode.PUMA_GIMBAL) {
			gimbalAction = 5;
		}
		if (clearLockClicked && mode == CameraFeedMode.LANCET_NOSE) {
			gimbalAction = 4;
		}
		if (dropKeyClicked || attackRising) {
			if (mode == CameraFeedMode.MAVIC_GIMBAL) {
				Sector0Network.send(new UavPayloadDrop(activeUavId, 0));
			} else if (mode == CameraFeedMode.LANCET_NOSE && attackRising) {
				gimbalAction = 3;
			} else if (mode == CameraFeedMode.FPV_CAM) {
				fpvFlags |= Sector0Flags.FPV_INPUT_FLAG_DETONATE_MANUAL;
			}
		}
		if (repairClicked && mode == CameraFeedMode.MAVIC_GIMBAL) {
			fpvFlags |= Sector0Flags.FPV_INPUT_FLAG_RTH_REQUEST;
		}

		UavClientEntity uavEntity = worldState.activeUav(activeUavId).orElse(null);
		if (spotClicked && controller.spotCooldownRemainingS(nowMs) <= 0.0f) {
			CameraPose pose = uavCam.computeCameraPose(
				worldState, Sector0ClientMod.uavAssetRegistry(), Sector0WorldRenderer.frameTimeNs(), 0.0f, null
			).orElse(null);
			if (pose != null) {
				Vec3 dir = normalizeOrForward(Entity.calculateViewVector(pose.pitchDeg(), pose.yawDeg()));
				Sector0Network.send(new SpotTargetRequest(
					new double[] {pose.x(), pose.y(), pose.z()},
					new float[] {(float) dir.x, (float) dir.y, (float) dir.z},
					Sector0Flags.SPOT_FLAG_FROM_UAV
				));
			}
		}

		PilotControlAxes axes = uavCam.sampleAndConsumePilotAxes(
			uavEntity,
			client.options.keyUp.isDown(),
			client.options.keyDown.isDown(),
			client.options.keyLeft.isDown(),
			client.options.keyRight.isDown(),
			jumpDown,
			client.options.keyShift.isDown(),
			0.05f
		);

		if (mode == CameraFeedMode.FPV_CAM || mode == CameraFeedMode.MAVIC_GIMBAL) {
			EquipmentWorldRenderer.setControllerStickInput(
				axes.yaw(), axes.throttle(), axes.roll(), axes.pitch()
			);
		} else {
			EquipmentWorldRenderer.setControllerStickInput(0.0f, 0.0f, 0.0f, 0.0f);
		}

		if (mode != CameraFeedMode.PUMA_GIMBAL && (axes.hasActiveInput() || fpvFlags != 0)) {
			Sector0Network.send(new FpvControlInput(
				activeUavId,
				uavCam.nextFpvSeq(),
				axes.flightMode(),
				axes.throttle(),
				axes.pitch(),
				axes.roll(),
				axes.yaw(),
				axes.camTiltDeg(),
				fpvFlags
			));
		}

		if (mode != CameraFeedMode.FPV_CAM || gimbalAction != 0) {
			Sector0Network.send(new UavGimbalControl(
				activeUavId,
				uavCam.gimbalYawRad(),
				uavCam.gimbalPitchRad(),
				uavCam.zoomIndex(),
				uavCam.sensorModeWire(),
				gimbalAction
			));
		}

		drainActiveUavControlClicks(client);
		prevUseDown = client.options.keyUse.isDown();
		prevShiftDown = client.options.keyShift.isDown();
		clearCachedTargets();
	}

	private static void drainActiveUavControlClicks(Minecraft client) {
		if (client != null && client.options != null) {
			while (client.options.keyAttack.consumeClick()) {}
			while (client.options.keyUse.consumeClick()) {}
			while (client.options.keyJump.consumeClick()) {}
			while (client.options.keyTogglePerspective.consumeClick()) {}
			while (client.options.keyPickItem.consumeClick()) {}
			while (client.options.keySwapOffhand.consumeClick()) {}
			while (client.options.keyDrop.consumeClick()) {}
			while (client.options.keyInventory.consumeClick()) {}
			drainVanillaMapping(client.options.keyPlayerList);
			for (int i = 0; i < client.options.keyHotbarSlots.length; i++) {
				while (client.options.keyHotbarSlots[i].consumeClick()) {}
			}
		}
		drainAllClicks();
	}

	public static void stepOnFootGrenade(
		String heldItemId,
		double eyeX,
		double eyeY,
		double eyeZ,
		float lookX,
		float lookY,
		float lookZ,
		boolean attackDown,
		boolean attackRising,
		boolean useRising,
		boolean shiftDown,
		boolean cancelRepairClicked,
		Consumer<ThrowGrenade> sender
	) {
		String heldGrenade = EquipmentAssetRegistry.isGrenadeItemId(heldItemId) ? heldItemId : null;
		double[] eyeArr = {eyeX, eyeY, eyeZ};
		float[] dirArr = {lookX, lookY, lookZ};
		Consumer<ThrowGrenade> netSend = sender != null ? sender : Sector0Network::send;

		if (!grenadePinActive) {
			if (heldGrenade != null && attackDown && attackRising) {
				grenadePinActive = true;
				activeGrenadeId = heldGrenade;
				grenadePinElapsedS = 0.0f;
				grenadeCooked = false;
				grenadePendingCook = false;
				netSend.accept(new ThrowGrenade(heldGrenade, 0, eyeArr, dirArr));
				EquipmentWorldRenderer.setLocalGrenadeHandState(heldGrenade, 0.0f, false);
			} else {
				EquipmentWorldRenderer.setLocalGrenadeHandState(null, 0.0f, false);
			}
			return;
		}

		if (!Objects.equals(activeGrenadeId, heldGrenade) || cancelRepairClicked) {
			if (!grenadeCooked) {
				netSend.accept(new ThrowGrenade(activeGrenadeId, 4, eyeArr, dirArr));
			}
			clearGrenadeLocalState();
			return;
		}

		if (!attackDown) {
			int throwAction = shiftDown ? 3 : 2;
			netSend.accept(new ThrowGrenade(activeGrenadeId, throwAction, eyeArr, dirArr));
			// Trigger local spoon debris if released directly from PinPulled, then clear immediately to avoid a 1-tick ghost grenade.
			EquipmentWorldRenderer.setLocalGrenadeHandState(activeGrenadeId, 1.0f, true);
			clearGrenadeLocalState();
			return;
		}

		grenadePinElapsedS = Math.min(EquipmentWorldRenderer.GRENADE_PIN_PULL_DURATION_S, grenadePinElapsedS + 0.05f);
		float progress01 = EquipmentWorldRenderer.computeGrenadePinPullProgress(grenadePinElapsedS);
		if (useRising && !grenadeCooked) {
			grenadePendingCook = true;
		}
		if (grenadePendingCook && !grenadeCooked && grenadePinElapsedS >= 0.35f) {
			grenadeCooked = true;
			grenadePendingCook = false;
			netSend.accept(new ThrowGrenade(activeGrenadeId, 1, eyeArr, dirArr));
		}
		EquipmentWorldRenderer.setLocalGrenadeHandState(activeGrenadeId, progress01, grenadeCooked);
	}

	private static boolean canOpenUavMissionScreen(LocalPlayer player, ClientWorldState worldState) {
		if (player == null) {
			return false;
		}
		if (player.isCreative() || hasItemInInventory(player, EquipmentAssetRegistry.ID_UAV_TABLET)) {
			return true;
		}
		if (findNearestFriendlyLauncher(worldState, player, 120.0) != null) {
			return true;
		}
		for (UavClientEntity uav : worldState.activeUavs()) {
			if (uav.teamId() == 1) {
				return true;
			}
		}
		return false;
	}

	private static void openUavMissionScreenForContext(LocalPlayer player, ClientWorldState worldState) {
		UavLauncherClientState nearest = findNearestFriendlyLauncher(worldState, player, 120.0);
		int launcherId = nearest != null ? nearest.launcherId() : -1;
		boolean hasActivePuma = false;
		for (UavClientEntity uav : worldState.activeUavs()) {
			if (uav.teamId() == 1 && UavAssetRegistry.ID_RQ20_PUMA.equals(uav.specId())) {
				hasActivePuma = true;
				break;
			}
		}
		String mode = (launcherId < 0 && hasActivePuma) ? "RECON_ORBIT" : "UAV_STRIKE";
		Sector0ClientMod.openUavMissionScreen(launcherId, mode);
	}

	private static boolean isOnFootUavRightClickItem(String heldItemId) {
		if (heldItemId == null) {
			return false;
		}
		return EquipmentAssetRegistry.ID_UAV_TABLET.equals(heldItemId)
			|| EquipmentAssetRegistry.ID_RQ20_PUMA.equals(heldItemId)
			|| EquipmentAssetRegistry.ID_FPV_QUAD_10.equals(heldItemId)
			|| EquipmentAssetRegistry.ID_MAVIC_3T.equals(heldItemId)
			|| EquipmentAssetRegistry.ID_FPV_CONTROLLER.equals(heldItemId)
			|| EquipmentAssetRegistry.ID_MAVIC_RC.equals(heldItemId)
			|| EquipmentAssetRegistry.isLauncherItemId(heldItemId);
	}

	private static boolean isConfigurableDroneItemId(String heldItemId) {
		return EquipmentAssetRegistry.ID_FPV_QUAD_10.equals(heldItemId)
			|| EquipmentAssetRegistry.ID_MAVIC_3T.equals(heldItemId)
			|| EquipmentAssetRegistry.ID_RQ20_PUMA.equals(heldItemId);
	}

	private static boolean handleOnFootUavItemRightClick(
		LocalPlayer player,
		ClientWorldState worldState,
		String heldItemId,
		boolean shiftDown,
		Vec3 eyePos,
		Vec3 lookVec
	) {
		double[] eyeArr = {eyePos.x, eyePos.y, eyePos.z};
		float[] lookArr = {(float) lookVec.x, (float) lookVec.y, (float) lookVec.z};
		switch (heldItemId) {
			case EquipmentAssetRegistry.ID_UAV_TABLET -> {
				openUavMissionScreenForContext(player, worldState);
				return true;
			}
			case EquipmentAssetRegistry.ID_SHAHED_LAUNCHER_RAIL, EquipmentAssetRegistry.ID_LANCET_3_CATAPULT -> {
				Sector0Network.send(new UavEquipmentAction(1, 0, eyeArr, lookArr, heldItemId, false, "", false));
				return true;
			}
			case EquipmentAssetRegistry.ID_RQ20_PUMA -> {
				if (shiftDown || Sector0ClientMod.isLocalPumaDepletedOfBattery()) {
					Sector0ClientMod.openUavWorkbenchScreen(EquipmentAssetRegistry.ID_RQ20_PUMA);
				} else {
					Sector0Network.send(new UavEquipmentAction(2, 0, eyeArr, lookArr, EquipmentAssetRegistry.ID_RQ20_PUMA, true, "", false));
				}
				return true;
			}
			case EquipmentAssetRegistry.ID_FPV_QUAD_10, EquipmentAssetRegistry.ID_MAVIC_3T -> {
				if (shiftDown || !Sector0ClientMod.isLocalDronePrepped(heldItemId)) {
					Sector0ClientMod.openUavWorkbenchScreen(heldItemId);
				} else {
					Sector0Network.send(new UavEquipmentAction(
						3, 0, eyeArr, lookArr, heldItemId, true,
						Sector0ClientMod.localPreppedPayloadId(), Sector0ClientMod.localPreppedFiberSpool()
					));
				}
				return true;
			}
			case EquipmentAssetRegistry.ID_FPV_CONTROLLER, EquipmentAssetRegistry.ID_MAVIC_RC -> {
				String droneSpec = EquipmentAssetRegistry.ID_FPV_CONTROLLER.equals(heldItemId)
					? EquipmentAssetRegistry.ID_FPV_QUAD_10
					: EquipmentAssetRegistry.ID_MAVIC_3T;
				int activeMatchingId = findActiveFriendlyUavBySpec(worldState, droneSpec);
				if (activeMatchingId > 0) {
					Sector0Network.send(new UavCameraSwitch(UavCameraState.SWITCH_ENTER_FEED, activeMatchingId));
					return true;
				}
				if (Sector0ClientMod.isLocalDronePrepped(droneSpec)) {
					Sector0Network.send(new UavEquipmentAction(
						3, 0, eyeArr, lookArr, droneSpec, true,
						Sector0ClientMod.localPreppedPayloadId(), Sector0ClientMod.localPreppedFiberSpool()
					));
					return true;
				}
				if (player.isCreative() || hasItemInInventory(player, droneSpec)) {
					Sector0ClientMod.openUavWorkbenchScreen(droneSpec);
					return true;
				}
				return false;
			}
			default -> {
				return false;
			}
		}
	}

	private static UavLauncherClientState findNearestFriendlyLauncher(
		ClientWorldState worldState,
		LocalPlayer player,
		double maxDistM
	) {
		double px = player.getX();
		double py = player.getY();
		double pz = player.getZ();
		double maxSq = maxDistM * maxDistM;
		UavLauncherClientState best = null;
		double bestSq = maxSq;
		for (UavLauncherClientState l : worldState.uavLaunchers()) {
			if (l.teamId() != 1) {
				continue;
			}
			double[] pos = l.pos();
			double dx = pos[0] - px;
			double dy = pos[1] - py;
			double dz = pos[2] - pz;
			double dSq = dx * dx + dy * dy + dz * dz;
			if (dSq <= bestSq) {
				bestSq = dSq;
				best = l;
			}
		}
		return best;
	}

	private static UavClientEntity findNearestRecoverableFriendlyUav(
		ClientWorldState worldState,
		LocalPlayer player,
		double maxDistM
	) {
		double px = player.getX();
		double py = player.getY();
		double pz = player.getZ();
		double maxSq = maxDistM * maxDistM;
		UavClientEntity best = null;
		double bestSq = maxSq;
		for (UavClientEntity uav : worldState.activeUavs()) {
			if (uav.teamId() != 1) {
				continue;
			}
			String spec = uav.specId();
			if (!UavAssetRegistry.ID_MAVIC_3T.equals(spec) && !UavAssetRegistry.ID_RQ20_PUMA.equals(spec)) {
				continue;
			}
			var curr = uav.currEntry();
			float[] vel = curr.vel();
			double spdSq = (double) vel[0] * vel[0] + (double) vel[1] * vel[1] + (double) vel[2] * vel[2];
			if (spdSq > 3.5 * 3.5) {
				continue;
			}
			double[] pos = curr.pos();
			double dx = pos[0] - px;
			double dy = pos[1] - py;
			double dz = pos[2] - pz;
			double dSq = dx * dx + dy * dy + dz * dz;
			if (dSq <= bestSq) {
				bestSq = dSq;
				best = uav;
			}
		}
		return best;
	}

	private static int selectPreferredCameraUavId(ClientWorldState worldState, int lastAttachedId) {
		if (lastAttachedId > 0) {
			UavClientEntity last = worldState.activeUav(lastAttachedId).orElse(null);
			if (last != null && last.teamId() == 1 && UavCameraState.feedModeForSpec(last.specId()).isPresent()) {
				return last.uavId();
			}
		}
		int candidateId = -1;
		for (UavClientEntity uav : worldState.activeUavs()) {
			if (uav.teamId() == 1 && UavCameraState.feedModeForSpec(uav.specId()).isPresent()) {
				candidateId = uav.uavId();
			}
		}
		return candidateId;
	}

	private static int findActiveFriendlyUavBySpec(ClientWorldState worldState, String specId) {
		int matchId = -1;
		for (UavClientEntity uav : worldState.activeUavs()) {
			if (uav.teamId() == 1 && specId.equals(uav.specId())) {
				matchId = uav.uavId();
			}
		}
		return matchId;
	}

	private static boolean hasItemInInventory(LocalPlayer player, String itemId) {
		if (player == null || itemId == null) {
			return false;
		}
		if (itemId.equals(EquipmentAssetRegistry.resolveHeldItemId(player.getMainHandItem()).orElse(null))
			|| itemId.equals(EquipmentAssetRegistry.resolveHeldItemId(player.getOffhandItem()).orElse(null))) {
			return true;
		}
		var inv = player.getInventory();
		int size = inv.getContainerSize();
		for (int i = 0; i < size; i++) {
			String stackId = EquipmentAssetRegistry.resolveHeldItemId(inv.getItem(i)).orElse(null);
			if (itemId.equals(stackId)) {
				return true;
			}
		}
		return false;
	}

	private static String formatKeyLabel(KeyMapping km, String fallback) {
		if (km == null || km.isUnbound()) {
			return fallback;
		}
		String label = km.getTranslatedKeyMessage().getString();
		return (label == null || label.isBlank()) ? fallback : label.toUpperCase(Locale.ROOT);
	}

	private static void applyPttTransition(boolean active, boolean playAudio) {
		prevRadioPttDown = active;
		Sector0ClientMod.radioClientState().setLocalPttHeld(active);
		Sector0ClientMod.microphoneCapture().setTransmitting(active);
		Sector0Network.send(new RadioPttState(active));
		if (playAudio) {
			com.sector0.client.audio.Sector0AudioEngine.playRadioUiSound(
				active
					? com.sector0.client.audio.Sector0AudioEngine.RADIO_PTT_CLICK_IN
					: com.sector0.client.audio.Sector0AudioEngine.RADIO_PTT_CLICK_OUT,
				0.72f,
				1.0f
			);
		}
	}

	private static void clearCachedTargets() {
		cachedAimingCabRadioVehicleId = -1;
		cachedCabRadioAnchor = null;
		cachedHoldingEwJammer = false;
		cachedHoldingTacticalRadio = false;
		cachedAimingVehicleForEwMount = false;
		cachedTargetWorldJammerId = -1;
		cachedAimedMedicalTarget = null;
	}

	private static InventoryEntry resolveSelectedMedicalEntry(LocalPlayer player) {
		int slot = player.getInventory().getSelectedSlot();
		ItemStack stack = player.getMainHandItem();
		String id = EquipmentAssetRegistry.resolveHeldItemId(stack).orElse(null);
		if (id == null || !MedicalAssetRegistry.isMedicalOrProvision(id)) {
			return null;
		}
		int maxC = Math.max(1, MedicalAssetRegistry.readMaxCharges(stack));
		int c = MedicalAssetRegistry.readCharges(stack);
		if (c <= 0) {
			return null;
		}
		return new InventoryEntry(slot, id, c, maxC, stack.getCount());
	}

	private static AimedMedicalTarget findAimedMedicalTarget(
		Minecraft client,
		LocalPlayer localPlayer,
		ClientWorldState worldState,
		Vec3 eyePos,
		Vec3 lookVec
	) {
		final double maxDist = 2.5;
		AimedMedicalTarget best = null;
		double bestScore = Double.POSITIVE_INFINITY;

		// 1) Peer players within <= 2.5 m (living or Downed)
		if (client.level != null) {
			for (Player peer : client.level.players()) {
				if (peer == localPlayer || worldState.isEntityDead(peer.getId())) {
					continue;
				}
				double tx = peer.getX();
				double ty = peer.getY() + 1.1;
				double tz = peer.getZ();
				double dx = tx - eyePos.x;
				double dy = ty - eyePos.y;
				double dz = tz - eyePos.z;
				double dist = Math.sqrt(dx * dx + dy * dy + dz * dz);
				if (dist > maxDist || dist < 0.25) {
					continue;
				}
				double dot = (dx * lookVec.x + dy * lookVec.y + dz * lookVec.z) / dist;
				if (dot < 0.80) {
					continue;
				}
				double score = dist * (2.0 - dot);
				if (score < bestScore) {
					bestScore = score;
					best = new AimedMedicalTarget(
						MedicalClientState.TARGET_ALLY_PLAYER,
						peer.getId(),
						peer.getName().getString(),
						new double[] {tx, ty + 0.35, tz}
					);
				}
			}
		}

		// 2) Living or Downed RagdollNpcs within <= 2.5 m
		for (RagdollNpcClientState npc : worldState.ragdollNpcs()) {
			NpcPosture p = npc.posture();
			if (p == NpcPosture.DEAD_INTACT || p == NpcPosture.DEAD_CRUSHED || p == NpcPosture.DEAD_TORN_OPEN) {
				continue;
			}
			double[] pos = npc.pos();
			double tx = pos[0];
			double ty = pos[1] + 1.05;
			double tz = pos[2];
			double dx = tx - eyePos.x;
			double dy = ty - eyePos.y;
			double dz = tz - eyePos.z;
			double dist = Math.sqrt(dx * dx + dy * dy + dz * dz);
			if (dist > maxDist || dist < 0.20) {
				continue;
			}
			double dot = (dx * lookVec.x + dy * lookVec.y + dz * lookVec.z) / dist;
			if (dot < 0.78) {
				continue;
			}
			double score = dist * (2.0 - dot);
			if (score < bestScore) {
				bestScore = score;
				best = new AimedMedicalTarget(
					MedicalClientState.TARGET_RAGDOLL_NPC,
					npc.npcId(),
					"Боец #" + npc.npcId(),
					new double[] {tx, ty + 0.35, tz}
				);
			}
		}
		return best;
	}

	private static void resetEdges(boolean forceReleasePtt) {
		prevUseDown = false;
		prevShiftDown = false;
		prevMmbDown = false;
		prevAttackDown = false;
		prevUavTabDown = false;
		prevUavJumpDown = false;
		if (forceReleasePtt && prevRadioPttDown) {
			applyPttTransition(false, false);
		}
		for (int i = 0; i < prevAmmoSlotDown.length; i++) {
			prevAmmoSlotDown[i] = false;
		}
	}
}
