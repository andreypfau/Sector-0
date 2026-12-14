package com.sector0.client.input;

import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.gear.BackpackScreen;
import com.sector0.client.gear.GearAssetRegistry;
import com.sector0.client.hud.Sector0ShadersScreen;
import com.sector0.client.input.VehicleInputController.InputSnapshot;
import com.sector0.client.map.ArtilleryMapScreen;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.MedicalHoldController;
import com.sector0.client.medical.MedicalPoseAnimator.ProvisionLoopController;
import com.sector0.client.medical.ui.DragDropTrayWidget.InventoryEntry;
import com.sector0.client.medical.ui.MedicalInspectionScreen;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec.CabRadioDef;
import com.sector0.client.model.VehicleSpec.CabRadioStyle;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.EwJammerMountAction;
import com.sector0.client.protocol.Sector0Messages.FpvControlInput;
import com.sector0.client.protocol.Sector0Messages.GearActionRequest;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.protocol.Sector0Messages.PlayerCombatFlinch;
import com.sector0.client.protocol.Sector0Messages.PlayerMovementEvent;
import com.sector0.client.protocol.Sector0Messages.PlayerStanceRequest;
import com.sector0.client.protocol.Sector0Messages.RadioPttState;
import com.sector0.client.protocol.Sector0Messages.SpotTargetRequest;
import com.sector0.client.protocol.Sector0Messages.ThrowGrenade;
import com.sector0.client.protocol.Sector0Messages.UavCameraSwitch;
import com.sector0.client.protocol.Sector0Messages.UavEquipmentAction;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.UavGimbalControl;
import com.sector0.client.protocol.Sector0Messages.UavLauncherInteract;
import com.sector0.client.protocol.Sector0Messages.UavPayloadDrop;
import com.sector0.client.protocol.Sector0Messages.WeaponActionRequest;
import com.sector0.client.protocol.Sector0Messages.WeaponAttachSwapRequest;
import com.sector0.client.protocol.Sector0Messages.WeaponFireRequest;
import com.sector0.client.protocol.Sector0Messages.WeaponObstructionSync;
import com.sector0.client.qa.QaBridgeServer;
import com.sector0.client.qa.QaControlState;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.EquipmentWorldRenderer.GrenadeAnimPhase;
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
import com.sector0.client.uav.UavLauncherControlScreen;
import com.sector0.client.uav.UavLookTargetResolver;
import com.sector0.client.uav.UavLookTargetResolver.AimedLauncherTarget;
import com.sector0.client.uav.UavLookTargetResolver.AimedUavTarget;
import com.sector0.client.uav.UavMissionScreen;
import com.sector0.client.vfx.ConcussionController;
import com.sector0.client.weapon.WeaponAssetRegistry;
import com.sector0.client.weapon.WeaponCalloutRenderer;
import com.sector0.client.weapon.WeaponClientState;
import com.sector0.client.weapon.WeaponClientState.InventoryItemRef;
import com.sector0.client.weapon.WeaponClientState.SlotOption;
import com.sector0.client.weapon.WeaponProceduralPhysics;
import com.sector0.client.weapon.WeaponProceduralPhysics.WallObstructionResult;
import com.sector0.client.weapon.WeaponSpecLoader.AttachSlotKind;
import com.sector0.client.weapon.WeaponSpecLoader.EffectiveWeaponStats;
import com.sector0.client.weapon.WeaponSpecLoader.FireMode;
import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponDef;
import com.sector0.client.weapon.ui.MagPackingScreen;
import com.sector0.client.weapon.ui.MagPackingScreen.BoxOption;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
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
import net.minecraft.client.resources.sounds.SimpleSoundInstance;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;
import net.minecraft.world.phys.shapes.VoxelShape;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.joml.Vector3fc;
import org.lwjgl.sdl.SDLMouse;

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
	private static KeyMapping weaponProne;
	private static KeyMapping weaponReload;
	private static KeyMapping weaponFireMode;
	private static KeyMapping weaponTacticalToggle;
	private static KeyMapping weaponInfantryNvg;
	private static KeyMapping weaponMagCheck;
	private static KeyMapping weaponCustomize;
	private static KeyMapping weaponHoldBreath;
	private static KeyMapping weaponRoll;
	private static KeyMapping weaponInspect;
	private static KeyMapping weaponMeleeBash;
	private static KeyMapping gearPlateMenu;
	private static KeyMapping gearBackpackOpen;

	public static final int DEFAULT_KEY_PRONE = InputConstants.KEY_Z;
	public static final int DEFAULT_KEY_RELOAD = InputConstants.KEY_R;
	public static final int DEFAULT_KEY_FIRE_MODE = InputConstants.KEY_H;
	public static final int DEFAULT_KEY_TACTICAL_TOGGLE = InputConstants.KEY_U;
	public static final int DEFAULT_KEY_INFANTRY_NVG = InputConstants.KEY_K;
	public static final int DEFAULT_KEY_MAG_CHECK = InputConstants.KEY_J;
	public static final int DEFAULT_KEY_CUSTOMIZE = InputConstants.KEY_C;
	public static final int DEFAULT_KEY_HOLD_BREATH = InputConstants.KEY_LCONTROL;
	public static final int DEFAULT_KEY_ROLL = InputConstants.KEY_CAPSLOCK;
	public static final int DEFAULT_KEY_INSPECT = InputConstants.KEY_Y;
	public static final int DEFAULT_KEY_MELEE_BASH = InputConstants.KEY_V;
	public static final int DEFAULT_KEY_PLATE_SWAP = InputConstants.KEY_G;
	public static final int DEFAULT_KEY_BACKPACK_OPEN = InputConstants.KEY_B;
	public static final int DEFAULT_KEY_RADIO_PTT = InputConstants.KEY_LALT;
	public static final int DEFAULT_KEY_MEDICAL_INSPECT = InputConstants.KEY_GRAVE;
	public static final int DEFAULT_KEY_VANILLA_CHAT = InputConstants.KEY_T;
	public static final int DEFAULT_KEY_VANILLA_CROUCH = InputConstants.KEY_LSHIFT;

	public record KeybindEntry(String id, int defaultKeyCode, boolean onFootOnlyGated) {
	}

	/**
	 * Canonical conflict-free infantry keybind specification (Spec §9.1 + Block 2) exposed for automated verification.
	 */
	public static List<KeybindEntry> infantryWeaponKeybindMatrix() {
		return List.of(
			new KeybindEntry("key.sector0.prone", DEFAULT_KEY_PRONE, true),
			new KeybindEntry("key.sector0.reload", DEFAULT_KEY_RELOAD, true),
			new KeybindEntry("key.sector0.fire_mode", DEFAULT_KEY_FIRE_MODE, true),
			new KeybindEntry("key.sector0.tactical_toggle", DEFAULT_KEY_TACTICAL_TOGGLE, true),
			new KeybindEntry("key.sector0.infantry_nvg", DEFAULT_KEY_INFANTRY_NVG, true),
			new KeybindEntry("key.sector0.mag_check", DEFAULT_KEY_MAG_CHECK, true),
			new KeybindEntry("key.sector0.customize_weapon", DEFAULT_KEY_CUSTOMIZE, true),
			new KeybindEntry("key.sector0.hold_breath", DEFAULT_KEY_HOLD_BREATH, true),
			new KeybindEntry("key.sector0.combat_roll", DEFAULT_KEY_ROLL, true),
			new KeybindEntry("key.sector0.weapon_inspect", DEFAULT_KEY_INSPECT, true),
			new KeybindEntry("key.sector0.melee_bash", DEFAULT_KEY_MELEE_BASH, true)
		);
	}

	/**
	 * On-foot {@code V} triggers firearm {@code melee_bash} when holding a Sector-0 rifle,
	 * preserving UAV feed access via {@code lrfPing} when unarmed or holding a UAV controller/goggles.
	 */
	public static boolean shouldTriggerMeleeBashOverUavFeed(boolean holdingFirearm) {
		return holdingFirearm;
	}

	/**
	 * Resolves legacy {@code options.txt} keybind collisions from pre-Block-7 profiles
	 * (where {@code customize_weapon} and {@code backpack_open} collided on {@code H}, and {@code fire_mode} sat on {@code B})
	 * without overriding deliberate non-colliding custom user bindings.
	 */
	public static int resolveMigratedKeyCode(String translationKey, int boundKeyCode) {
		if ("key.sector0.customize_weapon".equals(translationKey) && boundKeyCode == InputConstants.KEY_H) {
			return DEFAULT_KEY_CUSTOMIZE;
		}
		if ("key.sector0.backpack_open".equals(translationKey) && boundKeyCode == InputConstants.KEY_H) {
			return DEFAULT_KEY_BACKPACK_OPEN;
		}
		if ("key.sector0.fire_mode".equals(translationKey) && boundKeyCode == InputConstants.KEY_B) {
			return DEFAULT_KEY_FIRE_MODE;
		}
		return boundKeyCode;
	}

	public static KeyMapping gearPlateMenuKey() {
		return gearPlateMenu;
	}

	public static KeyMapping gearBackpackOpenKey() {
		return gearBackpackOpen;
	}

	private static boolean keybindMigrationDone;
	private static int proneCrawlHoldTicks;
	private static float hotBarrelTickCooldownS;
	private static float hotBarrelSizzleCooldownS;
	private static double lastPronePosX = Double.NaN;
	private static double lastPronePosZ = Double.NaN;

	private static void migrateStaleKeybindCollisions(Minecraft client) {
		if (keybindMigrationDone || client == null || client.options == null) {
			return;
		}
		keybindMigrationDone = true;
		boolean changed = false;
		KeyMapping[] targets = new KeyMapping[] {weaponCustomize, gearBackpackOpen, weaponFireMode};
		for (KeyMapping km : targets) {
			if (km == null) {
				continue;
			}
			InputConstants.Key bound = KeyMappingHelper.getBoundKeyOf(km);
			if (bound != null && bound.getType() == InputConstants.Type.KEYBOARD) {
				int migrated = resolveMigratedKeyCode(km.getName(), bound.getValue());
				if (migrated != bound.getValue()) {
					km.setKey(InputConstants.Type.KEYBOARD.getOrCreate(migrated));
					changed = true;
				}
			}
		}
		// Final safety guard: never allow Backpack and Weapon Customize to share the same non-unbound key.
		if (gearBackpackOpen != null && weaponCustomize != null) {
			InputConstants.Key bpKey = KeyMappingHelper.getBoundKeyOf(gearBackpackOpen);
			InputConstants.Key custKey = KeyMappingHelper.getBoundKeyOf(weaponCustomize);
			if (bpKey != null && custKey != null && bpKey.equals(custKey) && !gearBackpackOpen.isUnbound()) {
				gearBackpackOpen.setKey(InputConstants.Type.KEYBOARD.getOrCreate(DEFAULT_KEY_BACKPACK_OPEN));
				weaponCustomize.setKey(InputConstants.Type.KEYBOARD.getOrCreate(DEFAULT_KEY_CUSTOMIZE));
				changed = true;
			}
		}
		if (changed) {
			KeyMapping.resetMapping();
			client.options.save();
		}
	}

	private static final SoundEvent SFX_BARREL_BUMP = SoundEvent.createVariableRangeEvent(
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "weapon.barrel_bump")
	);
	private static final SoundEvent SFX_REST_TOUCH = SoundEvent.createVariableRangeEvent(
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "weapon.rest_touch")
	);
	private static final SoundEvent SFX_HELMET_BUMP = SoundEvent.createVariableRangeEvent(
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "player.helmet_bump")
	);
	private static final SoundEvent SFX_PRONE_DROP = SoundEvent.createVariableRangeEvent(
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "player.prone_drop")
	);
	private static final SoundEvent SFX_NVG_ON = SoundEvent.createVariableRangeEvent(
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "weapon.nvg_toggle_on")
	);
	private static final SoundEvent SFX_NVG_OFF = SoundEvent.createVariableRangeEvent(
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "weapon.nvg_toggle_off")
	);
	private static final SoundEvent SFX_ATTACH_CLICK = SoundEvent.createVariableRangeEvent(
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "weapon.attach_click")
	);
	private static final SoundEvent SFX_MAG_CHECK = SoundEvent.createVariableRangeEvent(
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "weapon.mag_check")
	);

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
	private static boolean prevJumpDown;
	private static boolean prevArrowLeftOnFoot;
	private static boolean prevArrowRightOnFoot;
	private static float prevCustomizeGazeX = Float.NaN;
	private static float prevCustomizeGazeY = Float.NaN;
	private static boolean prevMountedCover;
	private static int coverMountDwellTicks;
	private static float lastPlayerYawDeg;
	private static float lastPlayerPitchDeg;
	private static boolean hasLastPlayerLook;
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
	private static final GrenadeInputController GRENADE_CONTROLLER = new GrenadeInputController();
	private static EwJammerEntry cachedAimedWorldJammer;
	private static AimedLauncherTarget cachedAimedLauncher;
	private static AimedUavTarget cachedAimedRecoverableUav;
	private static String cachedHeldEquipmentId;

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

	/**
	 * Pure-Java Option-1 RMB grenade state machine (unit-testable headlessly):
	 * Hold RMB pulls & holds pin in off-hand; tap LMB while holding RMB pops safety spoon (cooks);
	 * hotbar slot switch or R while uncooked sends {@code CancelPin (4)} and plays {@code PIN_REINSERTING};
	 * releasing RMB plays {@code THROW_WINDUP (0.15 s)} and fires {@code ThrowHigh (2)} / {@code ThrowUnderhand (3)}
	 * at the over-shoulder apex before {@code THROW_FOLLOW_THROUGH (0.15 s)}.
	 */
	public static final class GrenadeInputController {
		public static final float PIN_PULL_DURATION_S = 0.40f;
		public static final float COOK_MIN_ELAPSED_S = 0.30f;
		public static final float PIN_REINSERT_DURATION_S = 0.24f;
		public static final float THROW_WINDUP_DURATION_S = 0.18f;
		public static final float THROW_FOLLOW_THROUGH_DURATION_S = 0.32f;
		public static final float DEFAULT_TICK_DT_S = 0.05f;
		private static final float TIME_EPS_S = 1e-4f;

		private GrenadeAnimPhase phase = GrenadeAnimPhase.IDLE;
		private String activeGrenadeId;
		private boolean activeFromOffHand;
		private int activeHotbarSlot = -1;
		private float phaseElapsedS;
		private float totalPullElapsedS;
		private float reinsertStartPull01 = 1.0f;
		private boolean reinsertStow;
		private boolean cooked;
		private boolean pendingCook;
		private boolean underhand;
		private boolean throwPacketSent;
		private boolean lastStepReleasedUncookedThrow;

		public GrenadeAnimPhase phase() {
			return phase;
		}

		public String activeGrenadeId() {
			return activeGrenadeId;
		}

		public float phaseElapsedS() {
			return phaseElapsedS;
		}

		public float phaseDurationS() {
			return switch (phase) {
				case PIN_PULLING -> PIN_PULL_DURATION_S;
				case PIN_REINSERTING -> PIN_REINSERT_DURATION_S;
				case THROW_WINDUP -> THROW_WINDUP_DURATION_S;
				case THROW_FOLLOW_THROUGH -> THROW_FOLLOW_THROUGH_DURATION_S;
				case IDLE, PIN_HELD -> PIN_PULL_DURATION_S;
			};
		}

		public float pinPullProgress01() {
			return switch (phase) {
				case IDLE -> 0.0f;
				case PIN_PULLING -> Math.clamp(phaseElapsedS / PIN_PULL_DURATION_S, 0.0f, 1.0f);
				case PIN_HELD, THROW_WINDUP, THROW_FOLLOW_THROUGH -> 1.0f;
				case PIN_REINSERTING -> reinsertStartPull01 * Math.clamp(1.0f - (phaseElapsedS / PIN_REINSERT_DURATION_S), 0.0f, 1.0f);
			};
		}

		public boolean isPinActive() {
			return phase == GrenadeAnimPhase.PIN_PULLING
				|| phase == GrenadeAnimPhase.PIN_HELD
				|| (phase == GrenadeAnimPhase.THROW_WINDUP && !throwPacketSent);
		}

		public boolean isBlockingVanillaControls() {
			return switch (phase) {
				case PIN_PULLING, PIN_HELD, THROW_WINDUP, THROW_FOLLOW_THROUGH -> true;
				case PIN_REINSERTING -> !reinsertStow;
				case IDLE -> false;
			};
		}

		public boolean isCooked() {
			return isPinActive() && cooked;
		}

		public boolean isUnderhand() {
			return underhand;
		}

		public float reinsertStartPull01() {
			return reinsertStartPull01;
		}

		public boolean isReinsertStowing() {
			return phase == GrenadeAnimPhase.PIN_REINSERTING && reinsertStow;
		}

		public boolean isFromOffHand() {
			return activeFromOffHand;
		}

		public boolean isThrowPacketSent() {
			return throwPacketSent;
		}

		public boolean consumeReleasedUncookedThrowFlag() {
			boolean out = lastStepReleasedUncookedThrow;
			lastStepReleasedUncookedThrow = false;
			return out;
		}

		public void clear() {
			phase = GrenadeAnimPhase.IDLE;
			activeGrenadeId = null;
			activeFromOffHand = false;
			activeHotbarSlot = -1;
			phaseElapsedS = 0.0f;
			totalPullElapsedS = 0.0f;
			reinsertStartPull01 = 1.0f;
			reinsertStow = false;
			cooked = false;
			pendingCook = false;
			underhand = false;
			throwPacketSent = false;
			lastStepReleasedUncookedThrow = false;
		}

		public boolean flushCommittedThrow(
			double eyeX,
			double eyeY,
			double eyeZ,
			float lookX,
			float lookY,
			float lookZ,
			Consumer<ThrowGrenade> sender
		) {
			if (phase != GrenadeAnimPhase.THROW_WINDUP || throwPacketSent || activeGrenadeId == null) {
				return false;
			}
			throwPacketSent = true;
			int throwAction = underhand ? 3 : 2;
			if (sender != null) {
				sender.accept(new ThrowGrenade(
					activeGrenadeId,
					throwAction,
					new double[] {eyeX, eyeY, eyeZ},
					new float[] {lookX, lookY, lookZ}
				));
			}
			clear();
			return true;
		}

		public void cancelOnTransition(
			double eyeX,
			double eyeY,
			double eyeZ,
			float lookX,
			float lookY,
			float lookZ,
			Consumer<ThrowGrenade> sender
		) {
			if (isPinActive() && !cooked && activeGrenadeId != null && sender != null) {
				sender.accept(new ThrowGrenade(
					activeGrenadeId,
					4,
					new double[] {eyeX, eyeY, eyeZ},
					new float[] {lookX, lookY, lookZ}
				));
			}
			clear();
		}

		public void step(
			String heldItemId,
			int selectedSlot,
			double eyeX,
			double eyeY,
			double eyeZ,
			float lookX,
			float lookY,
			float lookZ,
			boolean useDown,
			boolean useRising,
			boolean attackDown,
			boolean attackRising,
			boolean shiftDown,
			boolean cancelRepairClicked,
			float dtSeconds,
			Consumer<ThrowGrenade> sender
		) {
			step(
				heldItemId,
				null,
				selectedSlot,
				eyeX, eyeY, eyeZ,
				lookX, lookY, lookZ,
				useDown, useRising, attackDown, attackRising, shiftDown, cancelRepairClicked,
				dtSeconds,
				sender
			);
		}

		public void step(
			String mainHandId,
			String offHandId,
			int selectedSlot,
			double eyeX,
			double eyeY,
			double eyeZ,
			float lookX,
			float lookY,
			float lookZ,
			boolean useDown,
			boolean useRising,
			boolean attackDown,
			boolean attackRising,
			boolean shiftDown,
			boolean cancelRepairClicked,
			float dtSeconds,
			Consumer<ThrowGrenade> sender
		) {
			lastStepReleasedUncookedThrow = false;
			float dt = Float.isFinite(dtSeconds) && dtSeconds > 0.0f ? dtSeconds : DEFAULT_TICK_DT_S;
			String mainGrenade = EquipmentAssetRegistry.isGrenadeItemId(mainHandId) ? mainHandId : null;
			String offGrenade = EquipmentAssetRegistry.isGrenadeItemId(offHandId) ? offHandId : null;
			double[] eyeArr = {eyeX, eyeY, eyeZ};
			float[] dirArr = {lookX, lookY, lookZ};

			switch (phase) {
				case IDLE -> {
					boolean offHandTwoHanded = EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(offHandId);
					boolean fromOffHand = mainHandId == null && offGrenade != null;
					String startGrenade = (mainGrenade != null && !offHandTwoHanded)
						? mainGrenade
						: (fromOffHand ? offGrenade : null);
					if (startGrenade != null && useDown && useRising) {
						phase = GrenadeAnimPhase.PIN_PULLING;
						activeGrenadeId = startGrenade;
						activeFromOffHand = fromOffHand;
						activeHotbarSlot = selectedSlot;
						phaseElapsedS = 0.0f;
						totalPullElapsedS = 0.0f;
						reinsertStartPull01 = 1.0f;
						reinsertStow = false;
						cooked = false;
						pendingCook = attackRising;
						underhand = shiftDown;
						throwPacketSent = false;
						if (sender != null) {
							sender.accept(new ThrowGrenade(startGrenade, 0, eyeArr, dirArr));
						}
					}
				}
				case PIN_PULLING, PIN_HELD -> {
					boolean slotKnown = activeHotbarSlot >= 0 && selectedSlot >= 0;
					boolean slotChanged = slotKnown && selectedSlot != activeHotbarSlot;
					// When cooked, the server consumes 1 grenade immediately from the active hand/slot,
					// so an empty active hand (even with an unrelated item in the other hand) is NOT a switch away.
					boolean switchedAway;
					if (activeFromOffHand) {
						switchedAway = cooked
							? (offHandId != null && !Objects.equals(activeGrenadeId, offHandId))
							: !Objects.equals(activeGrenadeId, offGrenade);
					} else if (cooked) {
						switchedAway = slotKnown
							? (slotChanged || (mainHandId != null && !Objects.equals(activeGrenadeId, mainHandId)))
							: (mainHandId != null && !Objects.equals(activeGrenadeId, mainHandId));
					} else {
						switchedAway = slotChanged || !Objects.equals(activeGrenadeId, mainGrenade);
					}

					if (switchedAway || (!cooked && cancelRepairClicked)) {
						if (!cooked) {
							if (activeGrenadeId != null && sender != null) {
								sender.accept(new ThrowGrenade(activeGrenadeId, 4, eyeArr, dirArr));
							}
							reinsertStartPull01 = (phase == GrenadeAnimPhase.PIN_HELD)
								? 1.0f
								: Math.clamp(phaseElapsedS / PIN_PULL_DURATION_S, 0.0f, 1.0f);
							reinsertStow = switchedAway;
							phase = GrenadeAnimPhase.PIN_REINSERTING;
							phaseElapsedS = 0.0f;
							pendingCook = false;
						} else {
							// Already cooked: server keeps ticking the live grenade; never emit CancelPin.
							clear();
						}
						return;
					}

					if (!useDown) {
						phase = GrenadeAnimPhase.THROW_WINDUP;
						phaseElapsedS = 0.0f;
						underhand = shiftDown;
						throwPacketSent = false;
						pendingCook = false;
						return;
					}

					phaseElapsedS += dt;
					totalPullElapsedS += dt;
					// Track live Shift hold so holding/releasing Shift smoothly previews underhand bowling windup!
					underhand = shiftDown;
					if (attackRising && !cooked) {
						pendingCook = true;
					}
					if (pendingCook && !cooked && totalPullElapsedS + TIME_EPS_S >= COOK_MIN_ELAPSED_S) {
						cooked = true;
						pendingCook = false;
						if (activeGrenadeId != null && sender != null) {
							sender.accept(new ThrowGrenade(activeGrenadeId, 1, eyeArr, dirArr));
						}
					}
					if (phase == GrenadeAnimPhase.PIN_PULLING && phaseElapsedS + TIME_EPS_S >= PIN_PULL_DURATION_S) {
						phase = GrenadeAnimPhase.PIN_HELD;
						phaseElapsedS = 0.0f;
					}
				}
				case PIN_REINSERTING -> {
					if (activeFromOffHand) {
						if (!Objects.equals(activeGrenadeId, offGrenade)) {
							reinsertStow = true;
						}
					} else {
						boolean slotChanged = activeHotbarSlot >= 0 && selectedSlot >= 0 && selectedSlot != activeHotbarSlot;
						if (slotChanged || !Objects.equals(activeGrenadeId, mainGrenade)) {
							reinsertStow = true;
						}
					}
					phaseElapsedS += dt;
					if (phaseElapsedS + TIME_EPS_S >= PIN_REINSERT_DURATION_S) {
						clear();
					}
				}
				case THROW_WINDUP -> {
					phaseElapsedS += dt;
					if (phaseElapsedS + TIME_EPS_S >= THROW_WINDUP_DURATION_S) {
						if (!throwPacketSent && activeGrenadeId != null) {
							throwPacketSent = true;
							int throwAction = underhand ? 3 : 2;
							if (sender != null) {
								sender.accept(new ThrowGrenade(activeGrenadeId, throwAction, eyeArr, dirArr));
							}
							if (!cooked) {
								lastStepReleasedUncookedThrow = true;
							}
						}
						phase = GrenadeAnimPhase.THROW_FOLLOW_THROUGH;
						phaseElapsedS = 0.0f;
					}
				}
				case THROW_FOLLOW_THROUGH -> {
					phaseElapsedS += dt;
					if (phaseElapsedS + TIME_EPS_S >= THROW_FOLLOW_THROUGH_DURATION_S) {
						clear();
					}
				}
			}
		}
	}

	/** Pure grenade peer body-sync resolver (tested headlessly so live peer sync can never silently break again). */
	public static PlayerMovementEvent resolveGrenadePeerMovementEvent(
		int movementFlags,
		GrenadeAnimPhase prevPhase,
		GrenadeAnimPhase curPhase,
		boolean prevCooked,
		boolean curCooked,
		boolean prevUnderhand,
		boolean curUnderhand
	) {
		if (curPhase == prevPhase && curCooked == prevCooked && curUnderhand == prevUnderhand) {
			return null;
		}
		if (curPhase == GrenadeAnimPhase.PIN_PULLING) {
			if (!prevCooked && curCooked) {
				byte uh = curUnderhand ? (byte) 1 : (byte) 0;
				return new PlayerMovementEvent(movementFlags, Sector0Messages.MOVEMENT_EVENT_GRENADE_COOK, uh, (byte) 0);
			}
			if (prevPhase != GrenadeAnimPhase.PIN_PULLING) {
				return new PlayerMovementEvent(movementFlags, Sector0Messages.MOVEMENT_EVENT_GRENADE_PIN, (byte) 0, (byte) 0);
			}
			return null;
		}
		if (curPhase == GrenadeAnimPhase.PIN_HELD || curPhase == GrenadeAnimPhase.THROW_WINDUP) {
			byte uh = curUnderhand ? (byte) 1 : (byte) 0;
			return new PlayerMovementEvent(movementFlags, Sector0Messages.MOVEMENT_EVENT_GRENADE_COOK, uh, (byte) 0);
		}
		if (curPhase == GrenadeAnimPhase.PIN_REINSERTING || curPhase == GrenadeAnimPhase.IDLE) {
			if (prevPhase == GrenadeAnimPhase.PIN_PULLING || prevPhase == GrenadeAnimPhase.PIN_HELD) {
				return new PlayerMovementEvent(movementFlags, Sector0Messages.MOVEMENT_EVENT_GRENADE_CANCEL, (byte) 0, (byte) 0);
			}
		}
		return null;
	}

	private static final Consumer<ThrowGrenade> LIVE_GRENADE_SENDER = Sector0Network::send;

	public static GrenadeInputController grenadeController() {
		return GRENADE_CONTROLLER;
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
		GRENADE_CONTROLLER.cancelOnTransition(eyeX, eyeY, eyeZ, lookX, lookY, lookZ, sender);
		syncGrenadeRendererFromController(null);
	}

	public static void handleGrenadeOnScreenOrPause(
		boolean incapacitated,
		double eyeX,
		double eyeY,
		double eyeZ,
		float lookX,
		float lookY,
		float lookZ,
		Consumer<ThrowGrenade> sender
	) {
		if (GRENADE_CONTROLLER.phase() == GrenadeAnimPhase.IDLE) {
			return;
		}
		Consumer<ThrowGrenade> netSend = sender != null ? sender : Sector0Network::send;
		if (!GRENADE_CONTROLLER.isCooked()) {
			cancelUncookedGrenadeOnTransition(eyeX, eyeY, eyeZ, lookX, lookY, lookZ, netSend);
		} else if (incapacitated) {
			clearGrenadeLocalState();
		} else if (GRENADE_CONTROLLER.phase() == GrenadeAnimPhase.THROW_WINDUP
			&& !GRENADE_CONTROLLER.isThrowPacketSent()) {
			GRENADE_CONTROLLER.flushCommittedThrow(eyeX, eyeY, eyeZ, lookX, lookY, lookZ, netSend);
			syncGrenadeRendererFromController(null);
		}
	}

	public static void clearGrenadeLocalState() {
		GRENADE_CONTROLLER.clear();
		EquipmentWorldRenderer.setLocalGrenadeAnimState(
			null, GrenadeAnimPhase.IDLE, 0.0f, GrenadeInputController.PIN_PULL_DURATION_S,
			0.0f, false, false, 1.0f, false, false
		);
	}

	private static void syncGrenadeRendererFromController(String uncookedThrowDebrisId) {
		if (uncookedThrowDebrisId != null) {
			EquipmentWorldRenderer.triggerLocalGrenadeSpoonDebris(uncookedThrowDebrisId);
		}
		EquipmentWorldRenderer.setLocalGrenadeAnimState(
			GRENADE_CONTROLLER.activeGrenadeId(),
			GRENADE_CONTROLLER.phase(),
			GRENADE_CONTROLLER.phaseElapsedS(),
			GRENADE_CONTROLLER.phaseDurationS(),
			GRENADE_CONTROLLER.pinPullProgress01(),
			GRENADE_CONTROLLER.isCooked(),
			GRENADE_CONTROLLER.isUnderhand(),
			GRENADE_CONTROLLER.reinsertStartPull01(),
			GRENADE_CONTROLLER.isReinsertStowing(),
			GRENADE_CONTROLLER.isFromOffHand()
		);
	}

	public static boolean shouldBlockVanillaAttack() {
		boolean seated = Sector0ClientMod.worldState().localSeat().isPresent();
		Minecraft mc = Minecraft.getInstance();
		String heldId = null;
		String mainId = null;
		if (mc != null && mc.player != null) {
			heldId = EquipmentAssetRegistry.resolveEquippedId(
				mc.player.getMainHandItem(), mc.player.getOffhandItem()
			).orElse(null);
			mainId = EquipmentAssetRegistry.resolveHeldItemId(mc.player.getMainHandItem()).orElse(null);
		}
		return shouldBlockVanillaAttack(seated, UavCameraState.shared(), heldId, GRENADE_CONTROLLER.isBlockingVanillaControls())
			|| WeaponAssetRegistry.isWeaponId(mainId);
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
			|| EquipmentAssetRegistry.isGrenadeItemId(heldSector0ItemId)
			|| WeaponAssetRegistry.isWeaponId(heldSector0ItemId);
	}

	public static boolean isGrenadePinActive() {
		return GRENADE_CONTROLLER.isPinActive();
	}

	public static boolean isGrenadeCooked() {
		return GRENADE_CONTROLLER.isCooked();
	}

	public static boolean isGrenadeBlockingVanillaControls() {
		return GRENADE_CONTROLLER.isBlockingVanillaControls();
	}

	public static boolean isAimingCabRadio(int vehicleId) {
		return cachedAimingCabRadioVehicleId >= 0 && cachedAimingCabRadioVehicleId == vehicleId;
	}

	public static boolean isHoldingEwJammerOnFoot() {
		return cachedHoldingEwJammer;
	}

	public static boolean isHoldingTacticalRadioOnFoot() {
		return cachedHoldingTacticalRadio && !GRENADE_CONTROLLER.isBlockingVanillaControls();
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

	public static AimedLauncherTarget aimedLauncher() {
		return cachedAimedLauncher;
	}

	public static AimedUavTarget aimedRecoverableUav() {
		return cachedAimedRecoverableUav;
	}

	public static String heldEquipmentItemId() {
		return cachedHeldEquipmentId;
	}

	public static String enterExitKeyLabel() {
		return formatKeyLabel(enterExit, "E");
	}

	public static String uavConnectKeyLabel() {
		return formatKeyLabel(lrfPing, "V");
	}

	public static KeyMapping radioPttKey() {
		return radioPtt;
	}

	public static AimedMedicalTarget aimedMedicalTarget() {
		return cachedAimedMedicalTarget;
	}

	public static KeyMapping medicalInspectKey() {
		return medicalInspect;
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
		if (seated || uavCam.shouldSuppressVanillaControls() || GRENADE_CONTROLLER.isBlockingVanillaControls()) {
			return true;
		}
		if (cachedTargetWorldJammerId > 0) {
			return true;
		}
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.player == null) {
			return false;
		}
		String mainId = EquipmentAssetRegistry.resolveHeldItemId(mc.player.getMainHandItem()).orElse(null);
		boolean holdingActiveMainItem = MedicalAssetRegistry.isMedicalOrProvision(mainId)
			|| WeaponAssetRegistry.isWeaponId(mainId)
			|| WeaponAssetRegistry.isMagazineId(mainId)
			|| WeaponAssetRegistry.isAmmoBoxId(mainId)
			|| (mainId != null && !mainId.isBlank());
		if (!holdingActiveMainItem && isAimingAtInteractiveBlock(mc)) {
			// Always allow opening doors, trapdoors, fence gates, levers & buttons when not holding an active Sector-0 item in main hand!
			return false;
		}
		String heldId = EquipmentAssetRegistry.resolveEquippedId(
			mc.player.getMainHandItem(), mc.player.getOffhandItem()
		).orElse(null);
		if (shouldBlockVanillaUseItem(false, uavCam, cachedTargetWorldJammerId, heldId)) {
			return true;
		}
		return holdingActiveMainItem;
	}

	private static boolean isAimingAtInteractiveBlock(Minecraft mc) {
		if (mc == null || mc.level == null || !(mc.hitResult instanceof net.minecraft.world.phys.BlockHitResult bhr)) {
			return false;
		}
		if (bhr.getType() != net.minecraft.world.phys.HitResult.Type.BLOCK) {
			return false;
		}
		net.minecraft.world.level.block.Block b = mc.level.getBlockState(bhr.getBlockPos()).getBlock();
		return b instanceof net.minecraft.world.level.block.DoorBlock
			|| b instanceof net.minecraft.world.level.block.TrapDoorBlock
			|| b instanceof net.minecraft.world.level.block.FenceGateBlock
			|| b instanceof net.minecraft.world.level.block.LeverBlock
			|| b instanceof net.minecraft.world.level.block.ButtonBlock
			|| b instanceof net.minecraft.world.level.block.RepeaterBlock
			|| b instanceof net.minecraft.world.level.block.ComparatorBlock
			|| b instanceof net.minecraft.world.level.block.DaylightDetectorBlock
			|| b instanceof net.minecraft.world.level.block.NoteBlock
			|| b instanceof net.minecraft.world.level.block.CopperBulbBlock;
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
			Category weaponCategory = Category.register(
				Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "weapons")
			);
			weaponProne = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.prone", DEFAULT_KEY_PRONE, weaponCategory)
			);
			weaponReload = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.reload", DEFAULT_KEY_RELOAD, weaponCategory)
			);
			weaponFireMode = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.fire_mode", DEFAULT_KEY_FIRE_MODE, weaponCategory)
			);
			weaponTacticalToggle = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.tactical_toggle", DEFAULT_KEY_TACTICAL_TOGGLE, weaponCategory)
			);
			weaponInfantryNvg = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.infantry_nvg", DEFAULT_KEY_INFANTRY_NVG, weaponCategory)
			);
			weaponMagCheck = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.mag_check", DEFAULT_KEY_MAG_CHECK, weaponCategory)
			);
			weaponCustomize = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.customize_weapon", DEFAULT_KEY_CUSTOMIZE, weaponCategory)
			);
			weaponHoldBreath = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.hold_breath", DEFAULT_KEY_HOLD_BREATH, weaponCategory)
			);
			weaponRoll = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.combat_roll", DEFAULT_KEY_ROLL, weaponCategory)
			);
			weaponInspect = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.weapon_inspect", DEFAULT_KEY_INSPECT, weaponCategory)
			);
			weaponMeleeBash = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.melee_bash", DEFAULT_KEY_MELEE_BASH, weaponCategory)
			);
			// Tactical gear now lives natively inside the Inventory (E) armor slots; standalone G/П keybind retired.
			gearPlateMenu = null;
			gearBackpackOpen = KeyMappingHelper.registerKeyMapping(
				new KeyMapping("key.sector0.backpack_open", DEFAULT_KEY_BACKPACK_OPEN, weaponCategory)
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
			worldState.medicalHold().clear();
			drainAllClicks();
			resetEdges(true);
			clearGrenadeLocalState();
			Sector0ClientMod.provisionLoopController().resetSilent();
			EquipmentWorldRenderer.setControllerStickInput(0.0f, 0.0f, 0.0f, 0.0f);
			clearCachedTargets();
			return;
		}
		migrateStaleKeybindCollisions(client);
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
		if (!client.isWindowActive() || client.isPaused() || uavCam.isActive()
			|| (client.gui.screen() != null && !(client.gui.screen() instanceof MedicalInspectionScreen))) {
			worldState.medicalHold().cancel(Sector0Network::send);
		}
		if (client.gui.screen() != null || client.isPaused()) {
			if (!client.isPaused()) {
				// Release held combat/movement inputs without halting active reloads, draws, or gear animations!
				Sector0ClientMod.weaponClientState().releaseTransientInputsForOpenScreen();
				var provCtrl = Sector0ClientMod.provisionLoopController();
				if (provCtrl.isActive()) {
					provCtrl.tick(0.05f, false, false, false, true);
				}
			}
			if (GRENADE_CONTROLLER.phase() != GrenadeAnimPhase.IDLE) {
				Vec3 eye = player.getEyePosition(1.0f);
				Vec3 look = player.getViewVector(1.0f);
				handleGrenadeOnScreenOrPause(
					RadioInteractionResolver.isIncapacitated(worldState, player.getId()),
					eye.x, eye.y, eye.z,
					(float) look.x, (float) look.y, (float) look.z,
					Sector0Network::send
				);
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
				boolean wasImpactHold = uavCam.isImpactStaticHoldActive();
				uavCam.detach();
				if (!wasImpactHold && activeId > 0) {
					Sector0Network.send(new UavCameraSwitch(UavCameraState.SWITCH_EXIT_FEED, activeId));
				}
				EquipmentWorldRenderer.setControllerStickInput(0.0f, 0.0f, 0.0f, 0.0f);
				onExternalUavCameraExit(client);
			}
			if (GRENADE_CONTROLLER.phase() != GrenadeAnimPhase.IDLE) {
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
			WeaponClientState ws = Sector0ClientMod.weaponClientState();
			ws.setAdsActive(false);
			ws.setHoldBreathActive(false);
			ws.setSprintActive(false);
			ws.setTacSprinting(false);
			if (ws.isCustomizeMode()) {
				ws.setCustomizeMode(false, -1);
			}
			if (GRENADE_CONTROLLER.phase() != GrenadeAnimPhase.IDLE) {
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

		String mainHandId = seatedBefore
			? null
			: EquipmentAssetRegistry.resolveHeldItemId(player.getMainHandItem()).orElse(null);
		String offHandId = seatedBefore
			? null
			: EquipmentAssetRegistry.resolveHeldItemId(player.getOffhandItem()).orElse(null);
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
			EquipmentWorldRenderer.triggerEquipmentAction(
				EquipmentWorldRenderer.EquipmentActionKind.SWITCH_TOGGLE,
				EquipmentAssetRegistry.ID_EW_JAMMER_DOME
			);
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
		double blockHitDist = Double.POSITIVE_INFINITY;
		if (!seatedBefore && !incapacitated) {
			BlockHitResult shortClip = client.level.clip(
				new ClipContext(eyePos, eyePos.add(lookVec.scale(5.2)), ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, player)
			);
			blockHitDist = shortClip.getType() != HitResult.Type.MISS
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

		AimedLauncherTarget aimedLauncher = (!seatedBefore && !incapacitated)
			? UavLookTargetResolver.raycastLookTargetLauncher(
				worldState.uavLaunchers(),
				eyePos.x, eyePos.y, eyePos.z,
				lookVec.x, lookVec.y, lookVec.z,
				UavLookTargetResolver.LAUNCHER_LOOK_MAX_RANGE_M,
				blockHitDist,
				player.getX(), player.getY(), player.getZ(),
				UavLookTargetResolver.LAUNCHER_SERVER_INTERACT_MAX_CENTER_M
			)
			: null;
		AimedUavTarget aimedRecoverableUav = (!seatedBefore && !incapacitated)
			? UavLookTargetResolver.raycastLookTargetRecoverableUav(
				worldState.activeUavs(),
				eyePos.x, eyePos.y, eyePos.z,
				lookVec.x, lookVec.y, lookVec.z,
				UavLookTargetResolver.RECOVERABLE_UAV_LOOK_MAX_RANGE_M,
				blockHitDist
			)
			: null;
		if (aimedLauncher != null && aimedRecoverableUav != null) {
			if (aimedRecoverableUav.distM() < aimedLauncher.distM()) {
				aimedLauncher = null;
			} else {
				aimedRecoverableUav = null;
			}
		}
		cachedAimedLauncher = aimedLauncher;
		cachedAimedRecoverableUav = aimedRecoverableUav;
		cachedHeldEquipmentId = (!seatedBefore && !incapacitated) ? heldItemId : null;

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
				case ATTACH_EW_TO_VEHICLE -> {
					Sector0Network.send(new EwJammerMountAction(
						0, 0, fRes.vehicleId(),
						new double[] {eyePos.x, eyePos.y, eyePos.z},
						new float[] {(float) lookVec.x, (float) lookVec.y, (float) lookVec.z}
					));
					EquipmentWorldRenderer.triggerEquipmentAction(
						EquipmentWorldRenderer.EquipmentActionKind.PLACE_MOUNT,
						EquipmentAssetRegistry.ID_EW_JAMMER_DOME
					);
				}
				case PLACE_EW_ON_GROUND -> {
					Sector0Network.send(new EwJammerMountAction(
						1, 0, 0,
						new double[] {eyePos.x, eyePos.y, eyePos.z},
						new float[] {(float) lookVec.x, (float) lookVec.y, (float) lookVec.z}
					));
					EquipmentWorldRenderer.triggerEquipmentAction(
						EquipmentWorldRenderer.EquipmentActionKind.PLACE_MOUNT,
						EquipmentAssetRegistry.ID_EW_JAMMER_DOME
					);
				}
				case PICKUP_WORLD_EW -> {
					Sector0Network.send(new EwJammerMountAction(
						2, fRes.jammerId(), 0,
						new double[] {eyePos.x, eyePos.y, eyePos.z},
						new float[] {(float) lookVec.x, (float) lookVec.y, (float) lookVec.z}
					));
					EquipmentWorldRenderer.triggerEquipmentAction(
						EquipmentWorldRenderer.EquipmentActionKind.RECOVER_HOIST,
						EquipmentAssetRegistry.ID_EW_JAMMER_DOME
					);
				}
				default -> {}
			}
			cabDoorsPressed = false;
		} else if (cabDoorsPressed && !seatedBefore && !incapacitated
			&& !Sector0ClientMod.weaponClientState().isCustomizeMode() && cachedAimedMedicalTarget != null) {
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

		boolean useDown = client.options.keyUse.isDown() || qa.fireSecondary();
		boolean useRising = (useDown && !prevUseDown) || qa.useItem();
		boolean attackDown = client.options.keyAttack.isDown();
		boolean attackRising = attackDown && !prevAttackDown;
		boolean shiftDown = client.hasShiftDown() || client.options.keyShift.isDown() || qa.shiftHeld();

		if (!seatedBefore && !incapacitated) {
			boolean holdingFirearmForV = Sector0ClientMod.weaponClientState().isHoldingFirearm();
			boolean meleeSharesLrfKey = lrfPing != null && weaponMeleeBash != null && lrfPing.same(weaponMeleeBash);
			if (meleeSharesLrfKey && shouldTriggerMeleeBashOverUavFeed(holdingFirearmForV)) {
				drainKeyClicks(lrfPing);
			} else if (consumeAllClicks(lrfPing)) {
				boolean wearingGoggles = EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(
					EquipmentAssetRegistry.resolveHeldItemId(player.getItemBySlot(EquipmentSlot.HEAD)).orElse(null)
				);
				int connectId = UavLookTargetResolver.resolveConnectableUavIdForDevice(
					worldState.activeUavs(), heldItemId, wearingGoggles, uavCam.lastAttachedUavId(), aimedRecoverableUav
				);
				if (connectId > 0) {
					Sector0Network.send(new UavCameraSwitch(UavCameraState.SWITCH_ENTER_FEED, connectId));
				}
			}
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
			if (!seatedBefore) {
				drainKeyClicks(lrfPing);
			}
			drainKeyClicks(uavTablet);
			drainKeyClicks(uavCameraFeed);
			drainKeyClicks(uavNext);
			drainKeyClicks(uavPrev);
			drainKeyClicks(uavPayloadDrop);
		}

		boolean suppressRepairKey = false;
		if (!seatedBefore && !incapacitated) {
			boolean cancelRepairClicked = isGrenadePinActive() && !isGrenadeCooked()
				&& ((fieldRepair != null && fieldRepair.consumeClick())
					|| (weaponReload != null && weaponReload.consumeClick()));
			suppressRepairKey = cancelRepairClicked;
			int selectedSlot = player.getInventory().getSelectedSlot();
			stepOnFootGrenade(
				mainHandId,
				offHandId,
				selectedSlot,
				eyePos.x, eyePos.y, eyePos.z,
				(float) lookVec.x, (float) lookVec.y, (float) lookVec.z,
				useDown, useRising, attackDown, attackRising, shiftDown, cancelRepairClicked,
				LIVE_GRENADE_SENDER
			);
			if (EquipmentAssetRegistry.isGrenadeItemId(heldItemId) || GRENADE_CONTROLLER.isBlockingVanillaControls()) {
				while (client.options.keyAttack.consumeClick()) {}
				while (client.options.keyUse.consumeClick()) {}
			}
		} else {
			if (GRENADE_CONTROLLER.phase() != GrenadeAnimPhase.IDLE && seatedBefore) {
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
			if (aimedLauncher != null) {
				UavLauncherClientState launcher = aimedLauncher.launcher();
				drainVanillaMapping(client.options.keySwapOffhand);
				while (client.options.keyInventory.consumeClick()) {}
				if (shiftDown) {
					if (UavLauncherControlScreen.canPackUp(launcher)) {
						Sector0Network.send(new UavLauncherInteract(launcher.launcherId(), 3, 0.0f));
						EquipmentWorldRenderer.triggerEquipmentAction(
							EquipmentWorldRenderer.EquipmentActionKind.RECOVER_HOIST,
							launcher.specId()
						);
					}
				} else if (launcher.state() == UavLauncherClientState.STATE_EMPTY
					&& UavLookTargetResolver.isMatchingDroneItemForLauncher(heldItemId, launcher.specId())) {
					Sector0Network.send(new UavLauncherInteract(launcher.launcherId(), 2, 0.0f));
					EquipmentWorldRenderer.triggerEquipmentAction(
						EquipmentWorldRenderer.EquipmentActionKind.PLACE_MOUNT,
						heldItemId
					);
					Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_TOGGLE_CLUNK, 0.78f, 1.0f);
				} else {
					Sector0Network.send(new UavLauncherInteract(launcher.launcherId(), 0, 0.0f));
					Sector0ClientMod.openUavLauncherControlScreen(launcher.launcherId());
				}
				enterPressed = false;
			} else if (aimedRecoverableUav != null) {
				UavClientEntity uav = aimedRecoverableUav.uav();
				drainVanillaMapping(client.options.keySwapOffhand);
				while (client.options.keyInventory.consumeClick()) {}
				Sector0Network.send(new UavEquipmentAction(
					4,
					uav.uavId(),
					new double[] {eyePos.x, eyePos.y, eyePos.z},
					new float[] {(float) lookVec.x, (float) lookVec.y, (float) lookVec.z},
					uav.specId(),
					false, "", false
				));
				EquipmentWorldRenderer.triggerEquipmentAction(
					EquipmentWorldRenderer.EquipmentActionKind.RECOVER_HOIST,
					uav.specId()
				);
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

		// Infantry firearms, diegetic customization (H/F), prone posture (Z), NVG (K), and mag-packing (RMB).
		boolean weaponConsumedRmb = handleOnFootWeaponAndStanceInput(
			client, player, worldState, assets, seatedBefore, incapacitated,
			shiftDown, useDown, useRising, cabDoorsPressed, qa, eyePos, lookVec, nowMs
		);
		if (weaponConsumedRmb) {
			cabDoorsPressed = false;
		}

		RightClickResolution rmbRes = RadioInteractionResolver.resolveRightClick(
			incapacitated,
			seatedBefore,
			hasCabInterior && optics.isFirstPersonCab(),
			seatedVehicle != null ? seatedVehicle.vehicleId() : -1,
			aimingCabRadio,
			heldItemId,
			targetWorldJammerId
		);
		boolean grenadeOwnsRmb = GRENADE_CONTROLLER.isBlockingVanillaControls()
			|| (!seatedBefore && !incapacitated && EquipmentAssetRegistry.isGrenadeItemId(heldItemId));
		boolean rmbHandledByEquipment = false;
		if (!grenadeOwnsRmb && rmbRes.action() != RightClickAction.FALLBACK_VANILLA_OR_VEHICLE && rmbRes.action() != RightClickAction.NONE) {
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
							EquipmentWorldRenderer.triggerEquipmentAction(
								EquipmentWorldRenderer.EquipmentActionKind.THROW_HEAVE,
								EquipmentAssetRegistry.ID_EW_JAMMER_DOME
							);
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
		} else if (!seatedBefore && !incapacitated && !grenadeOwnsRmb && isOnFootUavRightClickItem(heldItemId)) {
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

		MedicalHoldController hold = worldState.medicalHold();
		if (!grenadeOwnsRmb && !weaponConsumedRmb && !rmbHandledByEquipment && !seatedBefore
			&& !incapacitated && MedicalAssetRegistry.isMedicalItem(heldMedMain)) {
			// Suppress vanilla clicks but keep the physical down state for subsequent samples.
			drainKeyClicks(client.options.keyUse);
			rmbHandledByEquipment = true;
			boolean enabled = client.isWindowActive() && client.gui.screen() == null && !attackDown
				&& !client.options.keyJump.isDown() && !client.options.keyDrop.isDown() && !enterPressed
				&& !Sector0ClientMod.parkourController().isActive() && !Sector0ClientMod.weaponClientState().physics().isRolling();
			if (enabled && useRising && useDown) Sector0ClientMod.medicalHintProfile().markFirstPickupSeen(heldMedMain);
			hold.sample(useRising, useDown, enabled && useDown ? new MedicalHoldController.Selection(
				MedicalClientState.TARGET_SELF, player.getId(), hold.selfZone(), player.getInventory().getSelectedSlot(),
				heldMedMain, player.getMainHandItem()) : null, Sector0Network::send);
		} else {
			hold.cancel(Sector0Network::send);
		}

		// On-foot single-click / hold RMB Tarkov provision consumption loop (0x2A).
		var provCtrl = Sector0ClientMod.provisionLoopController();
		if (!grenadeOwnsRmb && !seatedBefore && !incapacitated && heldMedMain != null && MedicalAssetRegistry.isProvisionItem(heldMedMain)) {
			boolean useClicked = false;
			while (client.options.keyUse.consumeClick()) {
				useClicked = true;
			}
			int slot = player.getInventory().getSelectedSlot();
			if (provCtrl.isActive() && (slot != provCtrl.itemSlot() || !heldMedMain.equals(provCtrl.itemId()))) {
				provCtrl.cancel();
			}
			ItemStack stack = player.getMainHandItem();
			int charges = MedicalAssetRegistry.readCharges(stack);
			boolean isDrink = MedicalAssetRegistry.isDrinkProvision(heldMedMain);
			boolean statFull = worldState.localDetailedMedical()
				.map(d -> {
					if (MedicalAssetRegistry.ID_ENERGY_DRINK.equals(heldMedMain)) {
						return d.hydration() >= 99.5f && d.energy() >= 99.5f;
					}
					return isDrink ? d.hydration() >= 99.5f : d.energy() >= 99.5f;
				})
				.orElse(false);
			if ((useRising || useClicked) && charges > 0) {
				Sector0ClientMod.medicalHintProfile().markFirstPickupSeen(heldMedMain);
				provCtrl.beginOrContinue(slot, heldMedMain, true, useDown, statFull, charges);
			}
			if (provCtrl.isActive()) {
				boolean lmbDown = client.options.keyAttack.isDown();
				boolean sprinting = player.isSprinting() || client.options.keySprint.isDown();
				provCtrl.tick(0.05f, useDown, lmbDown, sprinting, statFull || charges <= 0);
			}
		} else if (provCtrl.isActive()) {
			boolean finishingExhaustedClose = !seatedBefore && !incapacitated
				&& provCtrl.phase() == ProvisionLoopController.Phase.CLOSING
				&& provCtrl.localRemainingCharges() == 0
				&& player.getMainHandItem().isEmpty()
				&& player.getInventory().getSelectedSlot() == provCtrl.itemSlot();
			if (finishingExhaustedClose) {
				boolean lmbDown = client.options.keyAttack.isDown();
				boolean sprinting = player.isSprinting() || client.options.keySprint.isDown();
				provCtrl.tick(0.05f, false, lmbDown, sprinting, true);
			} else {
				provCtrl.cancel();
			}
		}

		boolean arrowLeft = seatedBefore && InputConstants.isKeyDown(InputConstants.KEY_LEFT);
		boolean arrowRight = seatedBefore && InputConstants.isKeyDown(InputConstants.KEY_RIGHT);
		boolean arrowUp = seatedBefore && InputConstants.isKeyDown(InputConstants.KEY_UP);
		boolean arrowDown = seatedBefore && InputConstants.isKeyDown(InputConstants.KEY_DOWN);
		int quadrantAzStep = (arrowRight ? 1 : 0) - (arrowLeft ? 1 : 0);
		int quadrantElStep = (arrowUp ? 1 : 0) - (arrowDown ? 1 : 0);
		boolean anyArrowDown = arrowLeft || arrowRight || arrowUp || arrowDown;

		boolean allowRmbBoardFallback = !grenadeOwnsRmb && !weaponConsumedRmb && !rmbHandledByEquipment
			&& rmbRes.action() == RightClickAction.FALLBACK_VANILLA_OR_VEHICLE;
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
			.lrfPingPressed((seatedBefore && lrfPing.consumeClick()) || qa.lrfPing())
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
		drainInfantryWeaponClicks();
		pendingScrollDelta = 0;
	}

	private static KeyMapping registerKey(String translationKey, Category category) {
		Integer keyCode = DEFAULT_KEY_CODES.get(translationKey);
		if (keyCode == null) {
			throw new IllegalStateException("Missing default key code for " + translationKey);
		}
		return KeyMappingHelper.registerKeyMapping(new KeyMapping(translationKey, keyCode, category));
	}

	private static void drainInfantryWeaponClicks() {
		if (weaponProne != null) {
			while (weaponProne.consumeClick()) {}
		}
		if (weaponReload != null) {
			while (weaponReload.consumeClick()) {}
		}
		if (weaponFireMode != null) {
			while (weaponFireMode.consumeClick()) {}
		}
		if (weaponTacticalToggle != null) {
			while (weaponTacticalToggle.consumeClick()) {}
		}
		if (weaponInfantryNvg != null) {
			while (weaponInfantryNvg.consumeClick()) {}
		}
		if (weaponMagCheck != null) {
			while (weaponMagCheck.consumeClick()) {}
		}
		if (weaponCustomize != null) {
			while (weaponCustomize.consumeClick()) {}
		}
		if (weaponRoll != null) {
			while (weaponRoll.consumeClick()) {}
		}
		if (weaponInspect != null) {
			while (weaponInspect.consumeClick()) {}
		}
		if (weaponMeleeBash != null) {
			while (weaponMeleeBash.consumeClick()) {}
		}
		if (gearPlateMenu != null) {
			while (gearPlateMenu.consumeClick()) {}
		}
		if (gearBackpackOpen != null) {
			while (gearBackpackOpen.consumeClick()) {}
		}
	}

	private static boolean handleOnFootWeaponAndStanceInput(
		Minecraft client,
		LocalPlayer player,
		ClientWorldState worldState,
		VehicleAssetRegistry vehicleAssets,
		boolean seatedBefore,
		boolean incapacitated,
		boolean shiftDown,
		boolean useDown,
		boolean useRising,
		boolean cabDoorsPressed,
		QaControlState.VehicleFrame qa,
		Vec3 eyePos,
		Vec3 lookVec,
		long nowMs
	) {
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		if (seatedBefore || incapacitated) {
			drainInfantryWeaponClicks();
			ws.setAdsActive(false);
			ws.setHoldBreathActive(false);
			ws.setSprintActive(false);
			ws.setTacSprinting(false);
			if (ws.isCustomizeMode()) {
				ws.setCustomizeMode(false, -1);
			}
			hasLastPlayerLook = false;
			return false;
		}

		// Feed mouse look delta into weapon weight lag only when 1P render loop isn't already stepping per-frame
		if (hasLastPlayerLook && !ws.isRenderFrameDriven(System.nanoTime())) {
			float dYaw = player.getYRot() - lastPlayerYawDeg;
			float dPitch = player.getXRot() - lastPlayerPitchDeg;
			float ergo = 58.0f;
			if (ws.isHoldingFirearm()) {
				ergo = Sector0ClientMod.weaponAssetRegistry().catalog()
					.effectiveStats(ws.heldWeaponId(), ws.equippedAttachments(), ws.tacticalMode()).ergo();
			}
			ws.physics().addMouseLookDelta(dYaw, dPitch, ergo);
		}
		lastPlayerYawDeg = player.getYRot();
		lastPlayerPitchDeg = player.getXRot();
		hasLastPlayerLook = true;

		// Drain incoming 0x3B PlayerCombatFlinch packets (e.g. victim of melee bash or armor ricochet)
		for (PlayerCombatFlinch flinch : worldState.drainPendingCombatFlinches()) {
			ws.applyCombatFlinch(flinch, player.getYRot());
		}

		// Tick timed put_away hotbar swap queue & flush 0x36 HolsterStart / DrawStart events
		if ((client.gui != null && client.gui.screen() != null) || GRENADE_CONTROLLER.isBlockingVanillaControls()) {
			ws.cancelPendingHotbarSwitch();
		} else {
			int readySlot = ws.tickHotbarQueue(0.05f);
			if (readySlot >= 0 && readySlot < 9) {
				player.getInventory().setSelectedSlot(readySlot);
			}
		}
		if (ws.consumePendingHolsterPacket()) {
			Sector0Network.send(new PlayerMovementEvent(
				buildCurrentMovementFlags(ws), Sector0Messages.MOVEMENT_EVENT_HOLSTER_START, (byte) 0, (byte) 0
			));
		}

		WeaponCatalog catalog = Sector0ClientMod.weaponAssetRegistry().catalog();
		ItemStack mainStack = player.getMainHandItem();
		String mainId = WeaponAssetRegistry.resolveHeldItemId(mainStack).orElse(null);
		String heldWeaponId = WeaponAssetRegistry.isWeaponId(mainId) ? mainId : "";
		if (!heldWeaponId.isEmpty()) {
			String[] nbtAtt = WeaponAssetRegistry.readWeaponAttachmentsFromNbt(mainStack, catalog);
			int nbtChamber = WeaponAssetRegistry.readWeaponChamberAmmoId(mainStack);
			int nbtMagCnt = WeaponAssetRegistry.readMagRounds(mainStack).length;
			String magIdNbt = nbtAtt[AttachSlotKind.MAG.index()];
			int nbtMagCap = catalog.attachment(magIdNbt).map(a -> a.capacity()).orElse(30);
			boolean nbtBoltOpen = WeaponAssetRegistry.readWeaponBoltOpen(mainStack);
			int nbtFireMode = WeaponAssetRegistry.readWeaponFireModeTag(mainStack);
			int heldSlot = player.getInventory().getSelectedSlot();
			long itemNonce = WeaponAssetRegistry.readItemNonce(mainStack);
			ws.syncHeldItemFromPlayer(
				heldWeaponId, nbtAtt, nbtChamber, nbtMagCnt, nbtMagCap, nbtBoltOpen, nbtFireMode, heldSlot, itemNonce
			);
		} else {
			ws.syncHeldItemFromPlayer("", null);
		}
		if (ws.consumePendingDrawPacket()) {
			Sector0Network.send(new PlayerMovementEvent(
				buildCurrentMovementFlags(ws), Sector0Messages.MOVEMENT_EVENT_DRAW_START, (byte) 0, (byte) 0
			));
		}

		// Block 5/8C Tactical Gear: Armor & plates live natively inside Inventory (E); Open/Close Backpack (B) & Right-Click Equip/Swap
		boolean noScreenOpen = client.gui == null || client.gui.screen() == null;
		if (noScreenOpen && qa.smoke()) {
			if (ws.isCustomizeMode()) {
				ws.setCustomizeMode(false, -1);
				Sector0Network.send(new WeaponActionRequest(WeaponClientState.ACTION_TOGGLE_CUSTOMIZE, (byte) -1));
			}
			drainKeyClicks(weaponCustomize);
			client.gui.setScreen(new net.minecraft.client.gui.screens.inventory.InventoryScreen(client.player));
			return true;
		}
		if (noScreenOpen && ((gearBackpackOpen != null && gearBackpackOpen.consumeClick()) || qa.headlights())) {
			if (ws.isCustomizeMode()) {
				ws.setCustomizeMode(false, -1);
				Sector0Network.send(new WeaponActionRequest(WeaponClientState.ACTION_TOGGLE_CUSTOMIZE, (byte) -1));
			}
			drainKeyClicks(weaponCustomize);
			var gearSync = worldState.localPlayerGear().orElse(null);
			if (gearSync != null && !gearSync.backpackId().isEmpty()) {
				boolean isOpen = (gearSync.gearFlags() & Sector0Messages.GEAR_FLAG_BACKPACK_OPEN) != 0;
				Sector0ClientMod.gearClientState().setPendingLocalItemHint(gearSync.backpackId());
				Sector0Network.send(new GearActionRequest(
					isOpen ? Sector0Messages.GEAR_ACTION_CLOSE_BACKPACK : Sector0Messages.GEAR_ACTION_OPEN_BACKPACK,
					0, 0, 0
				));
				return true;
			} else {
				ws.showToast("Нет надетого рюкзака", 0xFFE6B44C, nowMs);
			}
		}
		if (noScreenOpen && (useRising || qa.useItem())) {
			String heldGearId = EquipmentAssetRegistry.resolveHeldItemId(mainStack).orElse("");
			if (EquipmentAssetRegistry.isGearItemId(heldGearId)) {
				int selSlot = player.getInventory().getSelectedSlot();
				Sector0ClientMod.gearClientState().setPendingLocalItemHint(heldGearId);
				if (GearAssetRegistry.isHelmet(heldGearId)) {
					Sector0Network.send(new GearActionRequest(Sector0Messages.GEAR_ACTION_EQUIP_HELMET, selSlot, 0, 0));
					return true;
				} else if (GearAssetRegistry.isVest(heldGearId)) {
					Sector0Network.send(new GearActionRequest(Sector0Messages.GEAR_ACTION_EQUIP_VEST, selSlot, 0, 0));
					return true;
				} else if (GearAssetRegistry.isBackpack(heldGearId)) {
					Sector0Network.send(new GearActionRequest(Sector0Messages.GEAR_ACTION_EQUIP_BACKPACK, selSlot, 0, 0));
					return true;
				} else if (GearAssetRegistry.isPlate(heldGearId)) {
					var gearSync = worldState.localPlayerGear().orElse(null);
					if (gearSync != null && !gearSync.vestId().isEmpty()
						&& (shiftDown || gearSync.frontPlateId().isEmpty())) {
						Sector0Network.send(new GearActionRequest(Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE, selSlot, 0, 0));
					} else {
						client.gui.setScreen(new net.minecraft.client.gui.screens.inventory.InventoryScreen(client.player));
					}
					return true;
				}
			}
		}

		// Infantry NVG toggle (K on foot, or QA sensorToggle pulse) -> authoritative server 0x37 GEAR_ACTION_TOGGLE_NVG
		if ((weaponInfantryNvg != null && weaponInfantryNvg.consumeClick()) || qa.sensorToggle()) {
			var gearSync = worldState.localPlayerGear().orElse(null);
			boolean hasNvgHelmet = gearSync != null
				&& GearAssetRegistry.lookupSpec(gearSync.helmetId()).map(GearAssetRegistry.GearSpec::nvgMount).orElse(false);
			if (hasNvgHelmet || player.isCreative()) {
				Sector0Network.send(new GearActionRequest(Sector0Messages.GEAR_ACTION_TOGGLE_NVG, 0, 0, 0));
			} else {
				ws.showToast("Нужен шлем с креплением ПНВ (6Б47 / FAST)", 0xFFE6B44C, nowMs);
			}
		}

		// Tactical Prone (Z) + Crouch (LShift) + Stand (Space) with ceiling clearance validation
		boolean qaJumpDown = QaBridgeServer.isActive() && QaBridgeServer.controlState().sampleMovementHolds(nowMs).jump();
		boolean jumpDown = client.options.keyJump.isDown() || qaJumpDown;
		boolean jumpRising = jumpDown && !prevJumpDown;
		boolean shiftRising = shiftDown && !prevShiftDown;
		prevJumpDown = jumpDown;

		PlayerStance curStance = ws.getLocalStance();
		if ((weaponProne != null && weaponProne.consumeClick()) || qa.stabilizer()) {
			if (curStance == PlayerStance.PRONE) {
				tryRiseFromProne(client, player, ws, PlayerStance.STANDING, nowMs);
			} else {
				Vec3 dm = player.getDeltaMovement();
				boolean fromSprint = player.isSprinting() || (Math.hypot(dm.x, dm.z) * 20.0 > 4.6);
				ws.setLocalStancePredicted(PlayerStance.PRONE, fromSprint);
				Sector0Network.send(new PlayerStanceRequest(PlayerStance.PRONE.wireTag(), fromSprint));
				playWeaponUiSound(client, SFX_PRONE_DROP, 1.0f);
				if (client.level != null) {
					Sector0ClientMod.particleEmitter().emitTacticalMovementDust(
						client.level, player.getX(), player.getY(), player.getZ(),
						fromSprint ? 0.90f : 0.45f, fromSprint ? 6 : 3
					);
				}
			}
		} else if (curStance == PlayerStance.PRONE) {
			if (shiftRising) {
				tryRiseFromProne(client, player, ws, PlayerStance.CROUCHING, nowMs);
			} else if (jumpRising) {
				tryRiseFromProne(client, player, ws, PlayerStance.STANDING, nowMs);
			}
		} else {
			PlayerStance desiredUpright = shiftDown ? PlayerStance.CROUCHING : PlayerStance.STANDING;
			if (desiredUpright != curStance) {
				ws.setLocalStancePredicted(desiredUpright, false);
				Sector0Network.send(new PlayerStanceRequest(desiredUpright.wireTag(), false));
			}
		}
		Vec3 dmNow = player.getDeltaMovement();
		double posDispMps = (Double.isFinite(lastPronePosX) && Double.isFinite(lastPronePosZ))
			? Math.hypot(player.getX() - lastPronePosX, player.getZ() - lastPronePosZ) * 20.0
			: 0.0;
		lastPronePosX = player.getX();
		lastPronePosZ = player.getZ();
		double horizMps = Math.max(Math.hypot(dmNow.x, dmNow.z) * 20.0, posDispMps);
		boolean moveKeyDown = client.options.keyUp.isDown() || client.options.keyDown.isDown()
			|| client.options.keyLeft.isDown() || client.options.keyRight.isDown();
		// Rock-solid crawl hysteresis combining WASD intent + displacement + 6-tick hold (zero crawl<->idle flicker on LAN sync!)
		boolean nowCrawling = false;
		boolean suppressRollSlideCrawl = ws.physics().isPostRollCrawlGraceActive() && !moveKeyDown;
		if (ws.getLocalStance() == PlayerStance.PRONE && !ws.physics().isRolling() && !suppressRollSlideCrawl) {
			if ((moveKeyDown && (horizMps > 0.02 || proneCrawlHoldTicks > 0)) || horizMps > 0.24) {
				proneCrawlHoldTicks = 6;
				nowCrawling = true;
			} else if (proneCrawlHoldTicks > 0 && (moveKeyDown || horizMps > 0.04)) {
				proneCrawlHoldTicks--;
				nowCrawling = true;
			} else {
				proneCrawlHoldTicks = 0;
			}
		} else {
			proneCrawlHoldTicks = 0;
		}
		ws.setLocalCrawling(nowCrawling);

		// Organic hot-barrel thermal cooling ticks & faint hot-steel sizzle when holding a heated firearm
		hotBarrelTickCooldownS = Math.max(0.0f, hotBarrelTickCooldownS - 0.05f);
		hotBarrelSizzleCooldownS = Math.max(0.0f, hotBarrelSizzleCooldownS - 0.05f);
		if (ws.isHoldingFirearm()) {
			float barrelHeat = ws.heat01();
			if (barrelHeat >= 0.22f && hotBarrelTickCooldownS <= 0.0f) {
				float intensity = Math.clamp((barrelHeat - 0.20f) / 0.80f, 0.0f, 1.0f);
				float vol = 0.18f + 0.42f * intensity;
				float pitch = 0.90f + (float) ((nowMs % 17L) * 0.012f);
				playWeaponUiSound(client, Sector0AudioEngine.WEAPON_BARREL_HOT_TICK, pitch, vol);
				hotBarrelTickCooldownS = 2.6f - 1.75f * intensity + ((nowMs % 7L) * 0.08f);
			}
			boolean wetOrSuperhot = barrelHeat >= 0.46f
				|| (barrelHeat >= 0.26f && (player.isInWater() || (client.level != null && client.level.isRainingAt(player.blockPosition()))));
			if (wetOrSuperhot && hotBarrelSizzleCooldownS <= 0.0f) {
				float intensity = Math.clamp((barrelHeat - 0.24f) / 0.76f, 0.15f, 1.0f);
				playWeaponUiSound(client, Sector0AudioEngine.WEAPON_BARREL_HOT_SIZZLE, 0.95f + (nowMs % 5L) * 0.025f, 0.22f + 0.36f * intensity);
				hotBarrelSizzleCooldownS = 3.2f - 1.4f * intensity;
			}
		}

		// 3-Move Parkour: track airborne Space release for 2-block wall climb & step active smooth kinematic arc
		ParkourController parkour = Sector0ClientMod.parkourController();
		com.sector0.client.state.DetachedTurretSim.SolidBlockQuery solidParkour = client.level != null
			? (bx, by, bz) -> !client.level.getBlockState(new BlockPos(bx, by, bz))
				.getCollisionShape(client.level, new BlockPos(bx, by, bz)).isEmpty()
			: null;
		boolean creativeOrSpec = player.isCreative() || player.isSpectator();
		if (!player.onGround() && jumpRising && parkour.isReadyForAirborneDoubleSpace()
			&& solidParkour != null && !player.isInWater() && !player.isSpectator()
			&& !ws.physics().isRolling() && ws.getLocalStance() != PlayerStance.PRONE) {
			ParkourController.ProbeResult climb2b = ParkourController.probeAirborneClimb2B(
				player.getX(), player.getY(), player.getZ(), player.getYRot(), solidParkour
			);
			if (climb2b.isValid()
				&& (creativeOrSpec || ws.canLocalParkour(climb2b.kind().legStaminaCost(), climb2b.kind().armStaminaCost()))
				&& parkour.start(climb2b, player.getX(), player.getY(), player.getZ(), ws.totalGearKg())) {
				ws.consumeLocalParkour(creativeOrSpec, climb2b.kind().legStaminaCost(), climb2b.kind().armStaminaCost());
				ws.cancelForParkour();
				if (ws.isCustomizeMode()) {
					ws.setCustomizeMode(false, -1);
					Sector0Network.send(new WeaponActionRequest(WeaponClientState.ACTION_TOGGLE_CUSTOMIZE, (byte) -1));
				}
				byte dxQ = (byte) Math.clamp(Math.round(climb2b.dirX() * 127.0f), -127, 127);
				byte dzQ = (byte) Math.clamp(Math.round(climb2b.dirZ() * 127.0f), -127, 127);
				Sector0Network.send(new PlayerMovementEvent(
					buildCurrentMovementFlags(ws), Sector0Messages.MOVEMENT_EVENT_CLIMB_2B, dxQ, dzQ
				));
				playWeaponUiSound(client, Sector0AudioEngine.PLAYER_CLIMB_HEAVE, 1.0f);
			}
		}
		parkour.updateAirborneSpaceState(player.onGround(), jumpDown);
		ws.pollLandingTransition(
			player.onGround() || parkour.isActive(),
			parkour.isLandingAudioSuppressed() ? 0.0f : (float) (dmNow.y * 20.0)
		);

		// Tactical Combat Roll (CapsLock or QA fpe pulse) — works ARMED AND UNARMED, standing, crouching, or prone!
		// Prone barrel roll direction is driven strictly by A/D (default right when neither held).
		boolean rollPressed = (weaponRoll != null && weaponRoll.consumeClick()) || qa.fpe();
		if (rollPressed && player.onGround() && !player.isInWater() && ws.canLocalRoll()) {
			float moveFwd = (client.options.keyUp.isDown() ? 1.0f : 0.0f) - (client.options.keyDown.isDown() ? 1.0f : 0.0f);
			float moveRight = (client.options.keyRight.isDown() ? 1.0f : 0.0f) - (client.options.keyLeft.isDown() ? 1.0f : 0.0f);
			boolean isProneRoll = ws.getLocalStance() == PlayerStance.PRONE;
			float effRight;
			if (isProneRoll) {
				effRight = moveRight < -0.15f ? -1.0f : 1.0f;
			} else {
				effRight = (Math.abs(moveRight) < 0.15f && Math.abs(moveFwd) < 0.15f) ? 0.35f : moveRight;
			}
			float effFwd = isProneRoll
				? 0.0f
				: ((Math.abs(moveRight) < 0.15f && Math.abs(moveFwd) < 0.15f) ? 1.0f : moveFwd);
			float yawRad = (float) Math.toRadians(player.getYRot());
			float fwdX = -(float) Math.sin(yawRad);
			float fwdZ = (float) Math.cos(yawRad);
			float rightX = -(float) Math.cos(yawRad);
			float rightZ = -(float) Math.sin(yawRad);
			float worldDirX = fwdX * effFwd + rightX * effRight;
			float worldDirZ = fwdZ * effFwd + rightZ * effRight;
			if (ws.physics().tryStartCombatRoll(isProneRoll, isProneRoll ? effRight : moveRight, moveFwd, worldDirX, worldDirZ)) {
				ws.onLocalRollConsumed();
				ws.setAdsActive(false);
				ws.setHoldBreathActive(false);
				ws.triggerRollTuck(isProneRoll);
				if (ws.isCustomizeMode()) {
					ws.setCustomizeMode(false, -1);
					Sector0Network.send(new WeaponActionRequest(WeaponClientState.ACTION_TOGGLE_CUSTOMIZE, (byte) -1));
				}
				byte rdxQ = (byte) Math.clamp(Math.round(ws.physics().rollWorldDirX() * 127.0f), -127, 127);
				byte rdzQ = (byte) Math.clamp(Math.round(ws.physics().rollWorldDirZ() * 127.0f), -127, 127);
				Sector0Network.send(new PlayerMovementEvent(
					buildCurrentMovementFlags(ws), Sector0Messages.MOVEMENT_EVENT_ROLL, rdxQ, rdzQ
				));
				playWeaponUiSound(client, Sector0AudioEngine.PLAYER_ROLL_WHOOSH, isProneRoll ? 1.04f : 0.95f);
				if (client.level != null) {
					Sector0ClientMod.particleEmitter().emitTacticalMovementDust(
						client.level, player.getX(), player.getY(), player.getZ(),
						isProneRoll ? 0.60f : 0.85f, isProneRoll ? 4 : 6
					);
				}
			}
		}
		if (ws.physics().isRolling()) {
			float impSpd = ws.physics().rollImpulseSpeedMps();
			if (impSpd > 0.05f && player.onGround()) {
				double tickSpd = impSpd / 20.0;
				double rawDx = ws.physics().rollWorldDirX() * tickSpd;
				double rawDz = ws.physics().rollWorldDirZ() * tickSpd;
				double[] safeDisp = WeaponProceduralPhysics.clampRollDisplacementAgainstWalls(
					player.getX(), player.getY(), player.getZ(), rawDx, rawDz, ws.physics().isRollProne(),
					(bx, by, bz) -> !client.level.getBlockState(new BlockPos(bx, by, bz)).getCollisionShape(client.level, new BlockPos(bx, by, bz)).isEmpty()
				);
				player.setDeltaMovement(safeDisp[0], Math.min(dmNow.y, 0.0), safeDisp[1]);
			}
		}

		if (GRENADE_CONTROLLER.isBlockingVanillaControls()) {
			ws.setSprintActive(false);
			ws.setTacSprinting(false);
			return false;
		}

		// Open tactile 3D MagPackingScreen on RMB when holding a magazine or ammo box
		if (WeaponAssetRegistry.isMagazineId(mainId) || WeaponAssetRegistry.isAmmoBoxId(mainId)) {
			boolean useClicked = false;
			while (client.options.keyUse.consumeClick()) {
				useClicked = true;
			}
			client.options.keyUse.setDown(false);
			if (useRising || useClicked) {
				openMagPackingScreenForHeldItem(client, player, mainId, catalog, ws, nowMs);
				return true;
			}
		}

		if (!ws.isHoldingFirearm()) {
			drainInfantryWeaponClicks();
			ws.setAdsActive(false);
			ws.setHoldBreathActive(false);
			ws.setLocalMounted(false);
			ws.setTacSprinting(false);
			// Track unarmed sprint and sync 0x36 so unarmed sprinting drains leg stamina and holstering clears server flags.
			boolean unarmedSprint = !ws.isLegExhausted()
				&& (player.isSprinting() || (client.options.keySprint.isDown() && horizMps > 3.5));
			if (ws.isLegExhausted() && player.isSprinting()) {
				player.setSprinting(false);
			}
			ws.setSprintActive(unarmedSprint);
			int unarmedMovFlags = buildCurrentMovementFlags(ws);
			if (ws.shouldSendMovementSync(unarmedMovFlags, nowMs)) {
				Sector0Network.send(new PlayerMovementEvent(
					unarmedMovFlags, Sector0Messages.MOVEMENT_EVENT_STATE_UPDATE, (byte) 0, (byte) 0
				));
			}
			return false;
		}

		// Live 3-ray Wall Obstruction + Cover Mount solver
		float effBarrelLen = catalog.effectiveBarrelLenM(ws.heldWeaponId(), ws.equippedAttachments());
		WallObstructionResult obsRes = probeWallObstruction(
			client, player, worldState, vehicleAssets, eyePos, lookVec, effBarrelLen, ws.getLocalStance() == PlayerStance.PRONE
		);
		ws.physics().stepSmoothedObstruction(obsRes.obstruction01(), 0.05f);
		if (ws.updateWallObstruction(obsRes.obstruction01(), obsRes.pose())) {
			playWeaponUiSound(client, SFX_BARREL_BUMP, 1.0f);
		}

		boolean rawRmb = isRawMouseButtonDown(client, false) || useDown || qa.opticsToggle() || qa.fireSecondary();
		boolean rawLmb = isRawMouseButtonDown(client, true) || client.options.keyAttack.isDown() || qa.firePrimary();
		boolean lmbClicked = false;
		while (client.options.keyAttack.consumeClick()) {
			lmbClicked = true;
		}
		client.options.keyAttack.setDown(false);
		boolean rmbClicked = false;
		while (client.options.keyUse.consumeClick()) {
			rmbClicked = true;
		}
		client.options.keyUse.setDown(false);

		boolean lmbNow = rawLmb || lmbClicked;
		boolean rmbNow = rawRmb || rmbClicked;
		// Always block vanilla F offhand swap while holding a two-handed firearm
		boolean swapOffhandPressed = false;
		while (client.options.keySwapOffhand.consumeClick()) {
			swapOffhandPressed = true;
		}
		client.options.keySwapOffhand.setDown(false);

		// Sprint-to-fire / sprint-to-ADS / reload-disables-sprint (no frictionless sprint-gliding mid-reload!)
		if ((lmbNow || rmbNow || ws.isReloading()) && player.isSprinting()) {
			player.setSprinting(false);
		}
		boolean sprinting = !lmbNow && !rmbNow && !ws.isCustomizeMode() && !ws.isReloading()
			&& (player.isSprinting() || (client.options.keySprint.isDown() && horizMps > 3.5));
		boolean sprintStartedThisTick = sprinting && !ws.isSprintActive();
		if (ws.isLegExhausted()) {
			sprinting = false;
			if (player.isSprinting()) {
				player.setSprinting(false);
			}
		}
		ws.setSprintActive(sprinting);
		// Low-ready sprint only: keep tacSprinting false so neither 1P nor 3P ever snaps to high-port muzzle-up!
		ws.setTacSprinting(false);
		if (sprinting) {
			ws.cancelInspectIfActive();
		}
		if (lmbNow || rmbNow) {
			ws.cancelInspectIfActive();
		}

		// Toggle diegetic C customize mode (or QA hunterKiller pulse)
		int selectedHotbar = player.getInventory().getSelectedSlot();
		if ((weaponCustomize != null && weaponCustomize.consumeClick()) || qa.hunterKiller()) {
			boolean nextCust = !ws.isCustomizeMode();
			ws.setCustomizeMode(nextCust, selectedHotbar);
			prevCustomizeGazeX = Float.NaN;
			prevCustomizeGazeY = Float.NaN;
			Sector0Network.send(new WeaponActionRequest(WeaponClientState.ACTION_TOGGLE_CUSTOMIZE, (byte) -1));
		}

		if (ws.isCustomizeMode()) {
			boolean cancelCust = lmbClicked || rmbClicked || sprinting || selectedHotbar != ws.customizeWeaponSlot();
			if (cancelCust) {
				ws.setCustomizeMode(false, -1);
				Sector0Network.send(new WeaponActionRequest(WeaponClientState.ACTION_TOGGLE_CUSTOMIZE, (byte) -1));
			} else {
				// Look-driven slot selection: update only when gaze actually moves so arrow/QA slot cycling sticks!
				int sw = client.getWindow().getGuiScaledWidth();
				int sh = client.getWindow().getGuiScaledHeight();
				float gazeX = WeaponClientState.customizeGazeScreenX(sw, ws.customizeGazeX());
				float gazeY = WeaponClientState.customizeGazeScreenY(sh, ws.customizeGazeY());
				if (!Float.isFinite(prevCustomizeGazeX) || !Float.isFinite(prevCustomizeGazeY)) {
					prevCustomizeGazeX = gazeX;
					prevCustomizeGazeY = gazeY;
				} else if (Math.hypot(gazeX - prevCustomizeGazeX, gazeY - prevCustomizeGazeY) > 1.5f) {
					ws.pickNearestSlotAtScreen(gazeX, gazeY, 260.0f).ifPresent(ws::setSelectedSlotKind);
					prevCustomizeGazeX = gazeX;
					prevCustomizeGazeY = gazeY;
				}

				boolean leftArr = InputConstants.isKeyDown(InputConstants.KEY_LEFT);
				boolean rightArr = InputConstants.isKeyDown(InputConstants.KEY_RIGHT);
				boolean stepPrev = (leftArr && !prevArrowLeftOnFoot) || (seatPrev != null && seatPrev.consumeClick()) || qa.seatPrev();
				boolean stepNext = (rightArr && !prevArrowRightOnFoot) || (seatNext != null && seatNext.consumeClick()) || qa.seatNext();
				prevArrowLeftOnFoot = leftArr;
				prevArrowRightOnFoot = rightArr;
				if (stepPrev) {
					ws.cycleSelectedSlot(-1);
				} else if (stepNext) {
					ws.cycleSelectedSlot(1);
				}

				// Mouse wheel cycles compatible modifications on the looked-at slot (F / Shift+F kept as keyboard fallback).
				int scrollSwap = ws.consumeCustomizeScrollDelta();
				int swapDir = scrollSwap != 0
					? (scrollSwap > 0 ? 1 : -1)
					: ((cabDoorsPressed || swapOffhandPressed) ? (shiftDown ? -1 : 1) : 0);
				if (swapDir != 0) {
					AttachSlotKind targetSlot = ws.selectedSlotKind();
					List<InventoryItemRef> invItems = WeaponCalloutRenderer.scanCompatibleInventoryItems(player.getInventory());
					List<SlotOption> opts = WeaponClientState.resolveCompatibleSlotOptions(
						catalog, ws.heldWeaponId(), targetSlot, ws.equippedAttachment(targetSlot), invItems
					);
					WeaponClientState.resolveNextSwapOption(opts, swapDir).ifPresent(opt -> {
						int targetInvSlot = opt.isEmptyDetach() ? -1 : opt.invSlot();
						if (targetInvSlot >= -1) {
							Sector0Network.send(new WeaponAttachSwapRequest(
								selectedHotbar, targetSlot.wireTag(), (byte) targetInvSlot
							));
							playWeaponUiSound(
								client,
								opt.isEmptyDetach() ? Sector0AudioEngine.WEAPON_ATTACH_DETACH : SFX_ATTACH_CLICK,
								1.0f
							);
						}
					});
				}
			}
			// Consume unused weapon clicks while in customize mode
			if (weaponReload != null) { while (weaponReload.consumeClick()) {} }
			if (weaponFireMode != null) { while (weaponFireMode.consumeClick()) {} }
			if (weaponTacticalToggle != null) { while (weaponTacticalToggle.consumeClick()) {} }
			if (weaponMagCheck != null) { while (weaponMagCheck.consumeClick()) {} }
			ws.setAdsActive(false);
			ws.setHoldBreathActive(false);
			ws.setLocalMounted(false);
			return true;
		}

		// Combat weapon actions (R reload, H fire mode, U/Shift+U tactical, J mag check, Y inspect, V melee bash)
		if ((weaponReload != null && weaponReload.consumeClick()) || qa.repair()) {
			ws.cancelInspectIfActive();
			Sector0Network.send(new WeaponActionRequest(WeaponClientState.ACTION_RELOAD_START, (byte) -1));
		}
		if (weaponFireMode != null && weaponFireMode.consumeClick()) {
			Sector0Network.send(new WeaponActionRequest(WeaponClientState.ACTION_CYCLE_FIRE_MODE, (byte) -1));
		}
		if (weaponTacticalToggle != null && weaponTacticalToggle.consumeClick()) {
			int act = shiftDown ? WeaponClientState.ACTION_CYCLE_TACTICAL_MODE : WeaponClientState.ACTION_TOGGLE_TACTICAL;
			Sector0Network.send(new WeaponActionRequest(act, (byte) -1));
		}
		if (weaponMagCheck != null && weaponMagCheck.consumeClick()) {
			if (ws.triggerMagCheck(nowMs)) {
				Sector0Network.send(new WeaponActionRequest(WeaponClientState.ACTION_MAG_CHECK, (byte) -1));
				playWeaponUiSound(client, SFX_MAG_CHECK, 1.0f);
			}
		}
		if ((weaponInspect != null && weaponInspect.consumeClick()) || qa.headlights()) {
			if (ws.triggerInspect(nowMs)) {
				Sector0Network.send(new PlayerMovementEvent(
					buildCurrentMovementFlags(ws), Sector0Messages.MOVEMENT_EVENT_INSPECT, (byte) 0, (byte) 0
				));
			}
		}
		if ((weaponMeleeBash != null && weaponMeleeBash.consumeClick()) || qa.lrfPing()) {
			if (ws.canLocalMeleeBash() && ws.triggerMeleeBash(nowMs)) {
				ws.onLocalMeleeBashConsumed();
				Sector0Network.send(new PlayerMovementEvent(
					buildCurrentMovementFlags(ws), Sector0Messages.MOVEMENT_EVENT_MELEE_BASH, (byte) 0, (byte) 0
				));
				boolean bashHitSolid = client.crosshairPickEntity != null
					&& client.crosshairPickEntity.distanceToSqr(player) <= 2.35 * 2.35;
				if (!bashHitSolid && client.level != null) {
					HitResult bashClip = client.level.clip(new ClipContext(
						eyePos, eyePos.add(lookVec.scale(2.1)), ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, player
					));
					bashHitSolid = bashClip.getType() != HitResult.Type.MISS;
				}
				if (bashHitSolid) {
					playWeaponUiSound(client, SFX_BARREL_BUMP, 1.12f);
				} else {
					playWeaponUiSound(client, Sector0AudioEngine.PLAYER_ROLL_WHOOSH, 1.26f);
				}
			}
		}

		// ADS (RMB) + Hold Breath (LCtrl) + ACOG 1x Backup Irons (LCtrl + RMB rising edge, or QA zoomCycle pulse)
		boolean holdBreathDown = weaponHoldBreath != null && weaponHoldBreath.isDown();
		if (((holdBreathDown && (useRising || rmbClicked)) || qa.zoomCycle())
			&& "optic_acog_ta31".equals(ws.equippedAttachment(AttachSlotKind.OPTIC))) {
			ws.toggleBackupIrons();
		}
		boolean rollBlocksAds = ws.physics().isRolling()
			&& (!ws.physics().isRollProne() || !ws.physics().canFireFromStance());
		boolean canAds = !ws.isLocalCrawling() && !ws.isReloading() && !rollBlocksAds && ws.canLocalAds();
		ws.setAdsActive(rmbNow && canAds);
		ws.setHoldBreathActive(holdBreathDown && ws.isAdsActive() && ws.canLocalHoldBreath());

		// Cover mount detection with 0.35 s dwell + velocity hysteresis (0.15 enter / 0.35 break) to eliminate chatter
		boolean movingForMount = prevMountedCover ? (horizMps > 0.35) : (horizMps > 0.15);
		boolean rawMount = probeCoverMountInLevel(client, player, ws.getLocalStance(), ws.isAdsActive(), movingForMount, eyePos, lookVec);
		if (rawMount) {
			coverMountDwellTicks = Math.min(20, coverMountDwellTicks + 1);
		} else {
			coverMountDwellTicks = 0;
		}
		boolean mounted = prevMountedCover ? rawMount : (coverMountDwellTicks >= 7);
		ws.setLocalMounted(mounted);
		if (mounted && !prevMountedCover) {
			playWeaponUiSound(client, SFX_REST_TOUCH, 1.0f);
		}
		prevMountedCover = mounted;

		// Periodic/delta WeaponObstructionSync (0x35) + 0x36 PlayerMovementEvent heartbeat (5 Hz)
		if (ws.shouldSendObstructionSync(nowMs)) {
			Sector0Network.send(new WeaponObstructionSync(
				Math.clamp(Math.round(ws.obstruction01() * 255.0f), 0, 255),
				Math.clamp(Math.round(ws.adsProgress01() * 255.0f), 0, 255),
				ws.buildTacticalFlags()
			));
		}
		int movFlags = buildCurrentMovementFlags(ws);
		if (ws.shouldSendMovementSync(movFlags, nowMs)) {
			Sector0Network.send(new PlayerMovementEvent(
				movFlags, Sector0Messages.MOVEMENT_EVENT_STATE_UPDATE, (byte) 0, (byte) 0
			));
		}

		// Firing (LMB) — blocked if crawling, dive/draw/put_away/melee lockout, reloading, or still raising from sprint!
		if (!lmbNow) {
			ws.setSemiTriggerLatched(false);
			ws.setDryFireLatched(false);
		} else if (!ws.isDrawOrPutAwayLocked() && ws.isSprintToFireReady() && WeaponClientState.canEmitWeaponFireRequest(
			true, ws.isCustomizeMode(), ws.isReloading(), ws.obstruction01(), ws.physics().canFireFromStance()
		)) {
			if (!ws.hasRoundToFire()) {
				// Empty chamber & empty magazine: single crisp dry hammer click, ZERO recoil / bolt cycle / air-shooting!
				if (!ws.isDryFireLatched()) {
					ws.onDryFireClick();
					playWeaponUiSound(client, Sector0AudioEngine.WEAPON_DRY_FIRE, 1.0f);
					ws.showToast("Пусто  •  [R] Перезарядка", 0xFFE5B44B, nowMs);
				}
			} else {
				WeaponDef def = catalog.weapon(ws.heldWeaponId()).orElse(null);
				long minInterval = def != null ? def.shotIntervalMs() : 92L;
				boolean triggerReady = ws.fireMode() == FireMode.AUTO || !ws.isSemiTriggerLatched();
				if (triggerReady && (nowMs - ws.lastShotSentMs()) >= minInterval) {
					if (ws.fireMode() == FireMode.SEMI) {
						ws.setSemiTriggerLatched(true);
					}
					// Use live 1P Camera position & forward axis (matching rendered weaponViewPose) so bullets exit
					// strictly from the rendered barrel without left/right drift; keep eye+look in F5 third-person.
					Vec3 fireEye = eyePos;
					Vec3 fireLook = lookVec;
					if (client.options != null && client.options.getCameraType().isFirstPerson()
						&& client.gameRenderer != null && client.gameRenderer.mainCamera() != null) {
						Camera mainCam = client.gameRenderer.mainCamera();
						Vec3 camPos = mainCam.position();
						Vector3fc camFwd = mainCam.forwardVector();
						double fl = Math.sqrt(
							(double) camFwd.x() * camFwd.x()
								+ (double) camFwd.y() * camFwd.y()
								+ (double) camFwd.z() * camFwd.z()
						);
						if (camPos != null && Double.isFinite(camPos.x) && Double.isFinite(camPos.y) && Double.isFinite(camPos.z)
							&& Double.isFinite(fl) && fl > 1e-4) {
							fireEye = camPos;
							fireLook = new Vec3(camFwd.x() / fl, camFwd.y() / fl, camFwd.z() / fl);
						}
					}
					double[] muzzleWorld = ws.hasLastMuzzleTransform()
						? ws.lastMuzzleWorldPos().clone()
						: new double[] {
							fireEye.x + fireLook.x * 0.55,
							fireEye.y + fireLook.y * 0.55 - 0.05,
							fireEye.z + fireLook.z * 0.55
						};
					// If barrel is pressed flush into/against a wall, clamp muzzle cleanly onto the near face so shots
					// still fire directly from the barrel into the wall with zero side skew.
					boolean wallPressedMuzzle = false;
					if (client.level != null) {
						Vec3 muzzleVec = new Vec3(muzzleWorld[0], muzzleWorld[1], muzzleWorld[2]);
						Vec3 eyeToMuzzle = muzzleVec.subtract(fireEye);
						double eyeToMuzzleLen = eyeToMuzzle.length();
						if (eyeToMuzzleLen > 0.05) {
							BlockHitResult muzzleClip = client.level.clip(
								new ClipContext(fireEye, muzzleVec, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, player)
							);
							if (muzzleClip.getType() != HitResult.Type.MISS) {
								Vec3 hitLoc = muzzleClip.getLocation();
								Vec3 dirM = eyeToMuzzle.scale(1.0 / eyeToMuzzleLen);
								double safeDist = Math.max(0.05, hitLoc.distanceTo(fireEye) - 0.035);
								Vec3 safeMuzzle = fireEye.add(dirM.scale(safeDist));
								muzzleWorld[0] = safeMuzzle.x;
								muzzleWorld[1] = safeMuzzle.y;
								muzzleWorld[2] = safeMuzzle.z;
								wallPressedMuzzle = true;
							}
						}
					}
					// Converge barrel trajectory cleanly onto the exact crosshair world hit point (> 0.20 m)
					Vec3 aimEnd = fireEye.add(fireLook.scale(160.0));
					Vec3 aimPoint = aimEnd;
					if (client.level != null) {
						BlockHitResult aimHit = client.level.clip(
							new ClipContext(fireEye, aimEnd, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, player)
						);
						if (aimHit.getType() != HitResult.Type.MISS && aimHit.getLocation().distanceToSqr(fireEye) > 0.04) {
							aimPoint = aimHit.getLocation();
						}
					}
					Vec3 toTarget = new Vec3(
						aimPoint.x - muzzleWorld[0],
						aimPoint.y - muzzleWorld[1],
						aimPoint.z - muzzleWorld[2]
					);
					Vec3 normAim = (!wallPressedMuzzle && toTarget.lengthSqr() > 1e-4)
						? toTarget.normalize()
						: fireLook;
					// Never let ultra-close convergence flip backward behind camera look direction
					if (normAim.dot(fireLook) < 0.35) {
						normAim = fireLook;
					}
					float[] aimDir = new float[] {(float) normAim.x, (float) normAim.y, (float) normAim.z};
					int obsQ = Math.clamp(Math.round(ws.obstruction01() * 255.0f), 0, 255);
					int seq = ws.nextShotSeq();
					Sector0Network.send(new WeaponFireRequest(
						seq, muzzleWorld, aimDir, ws.adsProgress01() > 0.5f, ws.isLocalMounted(), obsQ
					));
					// Spawn immediate zero-latency local muzzle flash at live barrel tip so strafing NEVER leaves
					// flashes floating ~0.4 m to the side while waiting for server round-trip echo!
					int predWeaponKind = WeaponAssetRegistry.weaponKindWire(ws.heldWeaponId());
					String predMuzzleAtt = ws.equippedAttachment(AttachSlotKind.MUZZLE);
					boolean predSupp = predMuzzleAtt != null
						&& (predMuzzleAtt.contains("suppressor") || predMuzzleAtt.contains("supp") || predMuzzleAtt.contains("rc2"));
					int predMuzzleKind = predSupp ? 3 : (predMuzzleAtt != null && !predMuzzleAtt.isEmpty() ? 1 : 0);
					Sector0ClientMod.muzzleBlastPool().spawnSmallArmsMuzzleFlash(
						muzzleWorld[0], muzzleWorld[1], muzzleWorld[2],
						aimDir[0] * 850.0f, aimDir[1] * 850.0f, aimDir[2] * 850.0f,
						predWeaponKind, predMuzzleKind, predSupp
					);
					ws.recordLocalPredictedShotFlash(nowMs);
					EffectiveWeaponStats eff = catalog.effectiveStats(ws.heldWeaponId(), ws.equippedAttachments(), ws.tacticalMode());
					float medRecoil = worldState.localDetailedMedical()
						.map(d -> d.weaponMods().recoilMult())
						.orElse(1.0f);
					float pseudoRng = ((seq * 1103515245 + 12345) & 0xFFFF) / 32767.5f - 1.0f;
					ws.onLocalShotFired(def, eff.recoilVMult(), eff.recoilHMult(), medRecoil, pseudoRng, nowMs);
				}
			}
		} else {
			// Never latch semi-auto trigger while blocked by roll/lockout so holding LMB/RMB fires cleanly once ready.
			ws.setSemiTriggerLatched(false);
		}

		return true;
	}

	private static void tryRiseFromProne(
		Minecraft client,
		LocalPlayer player,
		WeaponClientState ws,
		PlayerStance target,
		long nowMs
	) {
		double clearance = measureCeilingClearanceM(client, player);
		if (target == PlayerStance.STANDING && clearance < PlayerStance.STANDING.hitboxHeightM()) {
			if (clearance >= PlayerStance.CROUCHING.hitboxHeightM()) {
				ws.setLocalStancePredicted(PlayerStance.CROUCHING, false);
				Sector0Network.send(new PlayerStanceRequest(PlayerStance.CROUCHING.wireTag(), false));
				return;
			}
			ws.showToast("Слишком низкий потолок", 0xFFE5B44B, nowMs);
			playWeaponUiSound(client, SFX_HELMET_BUMP, 1.0f);
			return;
		}
		if (target == PlayerStance.CROUCHING && clearance < PlayerStance.CROUCHING.hitboxHeightM()) {
			ws.showToast("Слишком низкий потолок", 0xFFE5B44B, nowMs);
			playWeaponUiSound(client, SFX_HELMET_BUMP, 1.0f);
			return;
		}
		ws.setLocalStancePredicted(target, false);
		Sector0Network.send(new PlayerStanceRequest(target.wireTag(), false));
	}

	private static double measureCeilingClearanceM(Minecraft client, LocalPlayer player) {
		if (client == null || client.level == null || player == null) {
			return 2.0;
		}
		Vec3 feet = new Vec3(player.getX(), player.getY() + 0.08, player.getZ());
		double minClear = 2.2;
		double[] offsets = {0.0, 0.22, -0.22};
		for (double ox : offsets) {
			for (double oz : offsets) {
				Vec3 s = feet.add(ox, 0.0, oz);
				Vec3 e = s.add(0.0, 2.2, 0.0);
				BlockHitResult hit = client.level.clip(
					new ClipContext(s, e, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, player)
				);
				if (hit.getType() != HitResult.Type.MISS) {
					minClear = Math.min(minClear, hit.getLocation().y - player.getY());
				}
			}
		}
		return minClear;
	}

	private static WallObstructionResult probeWallObstruction(
		Minecraft client,
		LocalPlayer player,
		ClientWorldState worldState,
		VehicleAssetRegistry vehicleAssets,
		Vec3 eyePos,
		Vec3 lookVec,
		float effBarrelLenM,
		boolean prone
	) {
		Vec3 probeLook = lookVec;
		if (prone && probeLook.y < -0.04) {
			// Keep prone obstruction rays level above grass blocks underfoot so crawling never falsely retracts the rifle!
			probeLook = new Vec3(probeLook.x, -0.04, probeLook.z).normalize();
		}
		Vec3 upWorld = new Vec3(0.0, 1.0, 0.0);
		Vec3 right = probeLook.cross(upWorld);
		right = right.lengthSqr() > 1e-6 ? right.normalize() : new Vec3(1.0, 0.0, 0.0);
		Vec3 up = right.cross(probeLook).normalize();
		Vec3 shoulder = eyePos.add(right.scale(prone ? 0.08 : 0.14)).add(up.scale(prone ? 0.0 : -0.08));
		if (prone) {
			// Anchor prone obstruction rays cleanly at eye level so lying on stairs/half-slabs never snags the lower step!
			shoulder = new Vec3(shoulder.x, Math.max(shoulder.y, Math.max(eyePos.y, player.getY() + 0.42)), shoulder.z);
		}
		double rayLen = effBarrelLenM + 0.05;
		float spread = prone ? (WeaponProceduralPhysics.OBSTRUCTION_RAY_SPREAD_M * 0.45f) : WeaponProceduralPhysics.OBSTRUCTION_RAY_SPREAD_M;

		float dCenter = castObstructionRay(client, player, worldState, vehicleAssets, shoulder, probeLook, rayLen);
		float dLeft = castObstructionRay(client, player, worldState, vehicleAssets, shoulder.add(right.scale(-spread)).add(up.scale(spread)), probeLook, rayLen);
		float dRight = castObstructionRay(client, player, worldState, vehicleAssets, shoulder.add(right.scale(spread)).add(up.scale(prone ? 0.0 : -spread)), probeLook, rayLen);

		// Upward clearance probe for High-Ready vs Side-Tuck
		float upClear = 1.0f;
		Vec3 upEnd = shoulder.add(0.0, 0.70, 0.0);
		BlockHitResult upHit = client.level.clip(
			new ClipContext(shoulder, upEnd, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, player)
		);
		if (upHit.getType() != HitResult.Type.MISS) {
			upClear = (float) upHit.getLocation().distanceTo(shoulder);
		}
		return WeaponProceduralPhysics.solveWallObstruction(effBarrelLenM, dCenter, dLeft, dRight, upClear);
	}

	private static float castObstructionRay(
		Minecraft client,
		LocalPlayer player,
		ClientWorldState worldState,
		VehicleAssetRegistry vehicleAssets,
		Vec3 start,
		Vec3 dir,
		double maxDist
	) {
		double best = Double.POSITIVE_INFINITY;
		BlockHitResult hit = client.level.clip(
			new ClipContext(start, start.add(dir.scale(maxDist)), ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, player)
		);
		if (hit.getType() != HitResult.Type.MISS) {
			best = Math.min(best, hit.getLocation().distanceTo(start));
		}
		OptionalDouble vehDist = VehicleCollisionHelper.raycastOtherVehicleDistance(
			start.x, start.y, start.z,
			dir.x, dir.y, dir.z,
			maxDist, Integer.MIN_VALUE, worldState, vehicleAssets, Sector0WorldRenderer.frameTimeNs()
		);
		if (vehDist.isPresent()) {
			best = Math.min(best, vehDist.getAsDouble());
		}
		return Double.isFinite(best) ? (float) best : Float.POSITIVE_INFINITY;
	}

	private static boolean probeCoverMountInLevel(
		Minecraft client,
		LocalPlayer player,
		PlayerStance stance,
		boolean adsActive,
		boolean moving,
		Vec3 eyePos,
		Vec3 lookVec
	) {
		if (!adsActive || moving || stance == PlayerStance.PRONE || client.level == null) {
			return false;
		}
		Vec3 horizFwd = new Vec3(lookVec.x, 0.0, lookVec.z);
		if (horizFwd.lengthSqr() < 1e-6) {
			return false;
		}
		horizFwd = horizFwd.normalize();

		// Check forward sightline >= 1.2 m
		BlockHitResult sightHit = client.level.clip(
			new ClipContext(eyePos, eyePos.add(lookVec.scale(1.6)), ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, player)
		);
		float sightClearM = sightHit.getType() == HitResult.Type.MISS
			? 1.6f
			: (float) sightHit.getLocation().distanceTo(eyePos);

		// Probe solid waist/chest-high block directly below the barrel at 0.55 m ahead
		float supportDist = 0.55f;
		Vec3 downStart = eyePos.add(horizFwd.scale(supportDist)).add(0.0, -0.05, 0.0);
		Vec3 downEnd = downStart.add(0.0, -0.60, 0.0);
		BlockHitResult supHit = client.level.clip(
			new ClipContext(downStart, downEnd, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, player)
		);
		boolean hasSupport = supHit.getType() != HitResult.Type.MISS;
		float dropM = hasSupport ? (float) (eyePos.y - supHit.getLocation().y) : 99.0f;

		return WeaponProceduralPhysics.detectCoverMount(
			stance, adsActive, moving, hasSupport, supportDist, dropM, sightClearM
		);
	}

	private static void openMagPackingScreenForHeldItem(
		Minecraft client,
		LocalPlayer player,
		String heldId,
		WeaponCatalog catalog,
		WeaponClientState ws,
		long nowMs
	) {
		int heldSlot = player.getInventory().getSelectedSlot();
		int magSlot;
		String magId;
		int boxSlot = -1;
		String boxId = "";
		int boxAmmoId = 0;
		int boxCount = 0;
		int boxCap = 30;

		if (WeaponAssetRegistry.isMagazineId(heldId)) {
			magSlot = heldSlot;
			magId = heldId;
			List<BoxOption> boxes = MagPackingScreen.scanCompatibleBoxes(player.getInventory(), magId, catalog);
			if (!boxes.isEmpty()) {
				BoxOption first = boxes.getFirst();
				boxSlot = first.invSlot();
				boxId = first.boxId();
				boxAmmoId = first.ammoId();
				boxCount = first.count();
				boxCap = first.capacity();
			}
		} else {
			boxSlot = heldSlot;
			boxId = heldId;
			ItemStack boxStack = player.getMainHandItem();
			boxAmmoId = WeaponAssetRegistry.readAmmoBoxAmmoId(boxStack);
			boxCount = WeaponAssetRegistry.readAmmoBoxCount(boxStack);
			boxCap = catalog.ammoBox(boxId).map(b -> b.capacity()).orElse(30);
			magSlot = MagPackingScreen.findFirstCompatibleMagazineSlot(player.getInventory(), boxId, catalog);
			if (magSlot < 0) {
				ws.showToast("Нет подходящего магазина в инвентаре", 0xFFE5B44B, nowMs);
				return;
			}
			magId = WeaponAssetRegistry.resolveHeldItemId(player.getInventory().getItem(magSlot)).orElse("");
		}

		ItemStack magStack = player.getInventory().getItem(magSlot);
		byte[] initialRounds = WeaponAssetRegistry.readMagRounds(magStack);
		int magCap = catalog.attachment(magId).map(a -> a.capacity()).orElse(30);
		client.gui.setScreen(new MagPackingScreen(
			magSlot, magId, magCap, initialRounds,
			boxSlot, boxId, boxAmmoId, boxCount, boxCap
		));
	}

	private static boolean isRawMouseButtonDown(Minecraft client, boolean left) {
		if (client == null || client.mouseHandler == null || !client.mouseHandler.isMouseGrabbed()) {
			return false;
		}
		try {
			int mask = SDLMouse.nSDL_GetMouseState(0L, 0L);
			return (mask & (left ? SDLMouse.SDL_BUTTON_LMASK : SDLMouse.SDL_BUTTON_RMASK)) != 0;
		} catch (Throwable ignored) {
			return false;
		}
	}

	private static void playWeaponUiSound(Minecraft client, SoundEvent ev, float pitch) {
		playWeaponUiSound(client, ev, pitch, 0.85f);
	}

	private static void playWeaponUiSound(Minecraft client, SoundEvent ev, float pitch, float volume) {
		if (client != null && client.getSoundManager() != null && ev != null) {
			client.getSoundManager().play(SimpleSoundInstance.forUI(ev, pitch, Math.clamp(volume, 0.05f, 1.0f)));
		}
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
			boolean wasImpactHold = uavCam.isImpactStaticHoldActive();
			uavCam.detach();
			if (!wasImpactHold && activeUavId > 0) {
				Sector0Network.send(new UavCameraSwitch(UavCameraState.SWITCH_EXIT_FEED, activeUavId));
			}
			EquipmentWorldRenderer.setControllerStickInput(0.0f, 0.0f, 0.0f, 0.0f);
			onExternalUavCameraExit(client);
			return;
		}
		if (uavCam.isImpactStaticHoldActive()) {
			EquipmentWorldRenderer.setControllerStickInput(0.0f, 0.0f, 0.0f, 0.0f);
			return;
		}
		if (consumeAllClicks(uavNext)) {
			Sector0Network.send(new UavCameraSwitch(UavCameraState.SWITCH_CYCLE_NEXT, activeUavId));
		}
		if (consumeAllClicks(uavPrev)) {
			Sector0Network.send(new UavCameraSwitch(UavCameraState.SWITCH_CYCLE_PREV, activeUavId));
		}

		var qaUav = QaBridgeServer.controlState().sampleVehicleTick(nowMs);
		if (consumeAllClicks(sensorMode)) {
			uavCam.toggleFlir();
		}
		if (consumeAllClicks(zoomCycle) || qaUav.zoomCycle()) {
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
		boolean armToggleClicked = consumeAllClicks(deployToggle);
		boolean lrfClicked = consumeAllClicks(lrfPing);
		boolean clearLockClicked = consumeAllClicks(hunterKiller);
		boolean spotClicked = consumeAllClicks(spotTarget) || mmbRising;

		CameraFeedMode mode = uavCam.feedMode();
		int gimbalAction = 0;
		int fpvFlags = 0;

		if (armToggleClicked && (mode == CameraFeedMode.FPV_CAM || mode == CameraFeedMode.MAVIC_GIMBAL)) {
			uavCam.toggleMotorsArmed();
		}
		if (mode == CameraFeedMode.FPV_CAM) {
			boolean pageUpDown = InputConstants.isKeyDown(InputConstants.KEY_PAGEUP);
			boolean pageDownDown = InputConstants.isKeyDown(InputConstants.KEY_PAGEDOWN);
			if (pageUpDown != pageDownDown) {
				uavCam.adjustFpvCamTilt(pageUpDown ? 2.5f : -2.5f);
			}
		}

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

		if ((mode == CameraFeedMode.FPV_CAM || mode == CameraFeedMode.MAVIC_GIMBAL) && uavCam.isMotorsArmed()) {
			fpvFlags |= Sector0Flags.FPV_INPUT_FLAG_MOTORS_ARMED;
		}

		if (mode == CameraFeedMode.FPV_CAM || mode == CameraFeedMode.MAVIC_GIMBAL) {
			EquipmentWorldRenderer.setControllerStickInput(
				uavCam.getLeftStickX(), uavCam.getLeftStickY(), uavCam.getRightStickX(), uavCam.getRightStickY()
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
		int selectedSlot,
		double eyeX,
		double eyeY,
		double eyeZ,
		float lookX,
		float lookY,
		float lookZ,
		boolean useDown,
		boolean useRising,
		boolean attackDown,
		boolean attackRising,
		boolean shiftDown,
		boolean cancelRepairClicked,
		Consumer<ThrowGrenade> sender
	) {
		stepOnFootGrenade(
			heldItemId,
			null,
			selectedSlot,
			eyeX, eyeY, eyeZ,
			lookX, lookY, lookZ,
			useDown, useRising, attackDown, attackRising, shiftDown, cancelRepairClicked,
			sender
		);
	}

	public static void stepOnFootGrenade(
		String mainHandId,
		String offHandId,
		int selectedSlot,
		double eyeX,
		double eyeY,
		double eyeZ,
		float lookX,
		float lookY,
		float lookZ,
		boolean useDown,
		boolean useRising,
		boolean attackDown,
		boolean attackRising,
		boolean shiftDown,
		boolean cancelRepairClicked,
		Consumer<ThrowGrenade> sender
	) {
		Consumer<ThrowGrenade> netSend = sender != null ? sender : LIVE_GRENADE_SENDER;
		boolean liveNetworkSync = (sender == null || sender == LIVE_GRENADE_SENDER);
		String prevId = GRENADE_CONTROLLER.activeGrenadeId();
		GrenadeAnimPhase prevPhase = GRENADE_CONTROLLER.phase();
		boolean prevCooked = GRENADE_CONTROLLER.isCooked();
		boolean prevUnderhand = GRENADE_CONTROLLER.isUnderhand();
		GRENADE_CONTROLLER.step(
			mainHandId,
			offHandId,
			selectedSlot,
			eyeX, eyeY, eyeZ,
			lookX, lookY, lookZ,
			useDown, useRising, attackDown, attackRising, shiftDown, cancelRepairClicked,
			GrenadeInputController.DEFAULT_TICK_DT_S,
			netSend
		);
		String debrisId = GRENADE_CONTROLLER.consumeReleasedUncookedThrowFlag() ? prevId : null;
		syncGrenadeRendererFromController(debrisId);
		GrenadeAnimPhase curPhase = GRENADE_CONTROLLER.phase();
		boolean curCooked = GRENADE_CONTROLLER.isCooked();
		boolean curUnderhand = GRENADE_CONTROLLER.isUnderhand();
		// Sync 3P grenade pin-pull / overhand cook / live Shift underhand windup / cancel across peers (live mode!).
		if (liveNetworkSync) {
			WeaponClientState ws = Sector0ClientMod.weaponClientState();
			PlayerMovementEvent peerEvt = resolveGrenadePeerMovementEvent(
				buildCurrentMovementFlags(ws),
				prevPhase, curPhase, prevCooked, curCooked, prevUnderhand, curUnderhand
			);
			if (peerEvt != null) {
				Sector0Network.send(peerEvt);
			}
		}
	}

	private static boolean canOpenUavMissionScreen(LocalPlayer player, ClientWorldState worldState) {
		if (player == null) {
			return false;
		}
		if (player.isCreative()
			|| hasItemInInventory(player, EquipmentAssetRegistry.ID_UAV_TABLET)
			|| hasItemInInventory(player, EquipmentAssetRegistry.ID_RQ20_PUMA)) {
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
		boolean carriesPuma = hasItemInInventory(player, EquipmentAssetRegistry.ID_RQ20_PUMA);
		String mode = (launcherId < 0 && (hasActivePuma || carriesPuma))
			? UavMissionScreen.MODE_RECON_ORBIT
			: UavMissionScreen.MODE_UAV_STRIKE;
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
				EquipmentWorldRenderer.triggerEquipmentAction(
					EquipmentWorldRenderer.EquipmentActionKind.PLACE_MOUNT,
					heldItemId
				);
				return true;
			}
			case EquipmentAssetRegistry.ID_RQ20_PUMA -> {
				if (shiftDown || Sector0ClientMod.isLocalPumaDepletedOfBattery()) {
					Sector0ClientMod.openUavWorkbenchScreen(EquipmentAssetRegistry.ID_RQ20_PUMA);
				} else {
					sendHandLaunchPumaAndClearPrep(eyeArr, lookArr, Sector0Network::send);
					EquipmentWorldRenderer.triggerEquipmentAction(
						EquipmentWorldRenderer.EquipmentActionKind.PUMA_LAUNCH,
						EquipmentAssetRegistry.ID_RQ20_PUMA
					);
				}
				return true;
			}
			case EquipmentAssetRegistry.ID_FPV_QUAD_10, EquipmentAssetRegistry.ID_MAVIC_3T -> {
				if (shiftDown) {
					Sector0ClientMod.openUavWorkbenchScreen(heldItemId);
				} else {
					boolean hasBatOrCreative = player.isCreative() || hasItemInInventory(player, EquipmentAssetRegistry.ID_UAV_BATTERY);
					sendGroundQuadPlaceAndClearPrep(heldItemId, eyeArr, lookArr, hasBatOrCreative, Sector0Network::send);
					EquipmentWorldRenderer.triggerEquipmentAction(
						EquipmentWorldRenderer.EquipmentActionKind.PLACE_MOUNT,
						heldItemId
					);
				}
				return true;
			}
			case EquipmentAssetRegistry.ID_FPV_CONTROLLER, EquipmentAssetRegistry.ID_MAVIC_RC -> {
				String droneSpec = EquipmentAssetRegistry.ID_FPV_CONTROLLER.equals(heldItemId)
					? EquipmentAssetRegistry.ID_FPV_QUAD_10
					: EquipmentAssetRegistry.ID_MAVIC_3T;
				int activeMatchingId = UavLookTargetResolver.resolveConnectableUavIdForDevice(
					worldState.activeUavs(), heldItemId, false, UavCameraState.shared().lastAttachedUavId(), cachedAimedRecoverableUav
				);
				if (activeMatchingId > 0) {
					Sector0Network.send(new UavCameraSwitch(UavCameraState.SWITCH_ENTER_FEED, activeMatchingId));
					EquipmentWorldRenderer.triggerEquipmentAction(
						EquipmentWorldRenderer.EquipmentActionKind.GOGGLES_FLIP,
						EquipmentAssetRegistry.ID_FPV_GOGGLES
					);
					return true;
				}
				if (Sector0ClientMod.isLocalDronePrepped(droneSpec)) {
					sendGroundQuadPlaceAndClearPrep(droneSpec, eyeArr, lookArr, true, Sector0Network::send);
					EquipmentWorldRenderer.triggerEquipmentAction(
						EquipmentWorldRenderer.EquipmentActionKind.PLACE_MOUNT,
						droneSpec
					);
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

	public static boolean sendGroundQuadPlaceAndClearPrep(
		String droneSpec,
		double[] eyeArr,
		float[] lookArr,
		boolean hasBatteryOrCreative,
		Consumer<ClientMessage> sender
	) {
		boolean prepped = Sector0ClientMod.isLocalDronePrepped(droneSpec);
		sender.accept(UavLookTargetResolver.buildGroundQuadPlaceAction(
			droneSpec, eyeArr, lookArr, prepped,
			Sector0ClientMod.localPreppedPayloadId(), Sector0ClientMod.localPreppedFiberSpool(),
			hasBatteryOrCreative
		));
		if (Objects.equals(droneSpec, Sector0ClientMod.localPreppedDroneId())) {
			Sector0ClientMod.clearLocalPreppedDroneConfig();
		}
		return true;
	}

	public static boolean sendHandLaunchPumaAndClearPrep(
		double[] eyeArr,
		float[] lookArr,
		Consumer<ClientMessage> sender
	) {
		sender.accept(new UavEquipmentAction(2, 0, eyeArr, lookArr, EquipmentAssetRegistry.ID_RQ20_PUMA, true, "", false));
		if (Objects.equals(EquipmentAssetRegistry.ID_RQ20_PUMA, Sector0ClientMod.localPreppedDroneId())) {
			Sector0ClientMod.clearLocalPreppedDroneConfig();
		}
		return true;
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
		cachedAimedWorldJammer = null;
		cachedAimedLauncher = null;
		cachedAimedRecoverableUav = null;
		cachedHeldEquipmentId = null;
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

	private static int buildCurrentMovementFlags(WeaponClientState ws) {
		int flags = 0;
		if (ws.isSprintActive()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_SPRINTING;
		}
		if (ws.isTacSprinting()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_TAC_SPRINTING;
		}
		if (ws.isHoldBreathActive()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_HOLD_BREATH;
		}
		if (ws.isAdsActive()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_ADS_HELD;
		}
		if (ws.isLocalMounted()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_MOUNTED;
		}
		return flags;
	}

	/**
	 * Advances active parkour world coordinates at {@code END_CLIENT_TICK} (after {@code player.tick()} has latched
	 * previous-tick {@code xo/yo/zo}) so Minecraft's {@code Mth.lerp(partialTick, xo, x)} interpolates parkour smoothly
	 * at 144+ FPS instead of snapping at 20 Hz.
	 */
	public static void stepParkourEndTick(Minecraft client, com.sector0.client.state.DetachedTurretSim.SolidBlockQuery solid) {
		if (client == null || client.player == null || client.level == null) {
			return;
		}
		ParkourController parkour = Sector0ClientMod.parkourController();
		boolean wasParkourActive = parkour.isActive();
		double[] prevRenderPos = wasParkourActive ? parkour.evaluatePositionAt(parkour.progress01()) : null;
		double[] parkourPos = parkour.step(1.0f / 20.0f, solid);
		if (parkourPos != null) {
			if (wasParkourActive && !parkour.isActive() && prevRenderPos != null) {
				// Anchor xo/yo/zo to the last 144 Hz rendered parkour position so final-tick handoff
				// into vanilla Mth.lerp(partialTick, xo, x) has ZERO backward/upward pop!
				client.player.xo = prevRenderPos[0];
				client.player.yo = prevRenderPos[1];
				client.player.zo = prevRenderPos[2];
			}
			client.player.setPos(parkourPos[0], parkourPos[1], parkourPos[2]);
			client.player.setDeltaMovement(0.0, 0.0, 0.0);
			client.player.resetFallDistance();
			WeaponClientState ws = Sector0ClientMod.weaponClientState();
			if (parkour.pollEffortGruntAtExertionPeak(System.currentTimeMillis(), ws.legStamina01(), ws.totalGearKg())) {
				Sector0ClientMod.audioEngine().playWeaponFoley(
					client, Sector0AudioEngine.PLAYER_VOICE_CLIMB_GRUNT, 0.44f, 0.96f + (System.nanoTime() & 0x7) * 0.012f
				);
			}
		}
		if (wasParkourActive && !parkour.isActive()) {
			float exitMps = parkour.exitMomentumMps();
			if (exitMps > 0.1f) {
				double tickCarry = exitMps / 20.0;
				client.player.setDeltaMovement(parkour.dirX() * tickCarry, 0.0, parkour.dirZ() * tickCarry);
			}
			Sector0ClientMod.weaponClientState().triggerParkourFinishRaise();
		}
	}

	private static void resetEdges(boolean forceReleasePtt) {
		proneCrawlHoldTicks = 0;
		hotBarrelTickCooldownS = 0.0f;
		hotBarrelSizzleCooldownS = 0.0f;
		lastPronePosX = Double.NaN;
		lastPronePosZ = Double.NaN;
		prevUseDown = false;
		prevShiftDown = false;
		prevJumpDown = false;
		prevArrowLeftOnFoot = false;
		prevArrowRightOnFoot = false;
		prevCustomizeGazeX = Float.NaN;
		prevCustomizeGazeY = Float.NaN;
		prevMountedCover = false;
		coverMountDwellTicks = 0;
		hasLastPlayerLook = false;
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
