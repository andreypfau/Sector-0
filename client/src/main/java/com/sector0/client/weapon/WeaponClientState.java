package com.sector0.client.weapon;

import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.MagPackSessionSync;
import com.sector0.client.protocol.Sector0Messages.PlayerCombatFlinch;
import com.sector0.client.protocol.Sector0Messages.PlayerStaminaSync;
import com.sector0.client.protocol.Sector0Messages.PlayerStanceSync;
import com.sector0.client.protocol.Sector0Messages.PlayerWeaponVisualSync;
import com.sector0.client.protocol.Sector0Messages.WeaponHitFeedback;
import com.sector0.client.protocol.Sector0Messages.WeaponStateSync;
import com.sector0.client.weapon.WeaponProceduralPhysics.ObstructionPose;
import com.sector0.client.weapon.WeaponProceduralPhysics.PhysioAimInput;
import com.sector0.client.weapon.WeaponSpecLoader.AttachSlotKind;
import com.sector0.client.weapon.WeaponSpecLoader.AttachmentDef;
import com.sector0.client.weapon.WeaponSpecLoader.FireMode;
import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
import com.sector0.client.weapon.WeaponSpecLoader.TacticalMode;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.EnumMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Authoritative client-side presentation state for Sector-0 firearms, modular customization,
 * tactical posture ({@code Stand / Crouch / Prone}), infantry NVG toggle ({@code K}),
 * diegetic toasts, and remote peer weapon visuals.
 */
public final class WeaponClientState {
	public static final int ACTION_RELOAD_START = 0;
	public static final int ACTION_RELOAD_CANCEL = 1;
	public static final int ACTION_CYCLE_FIRE_MODE = 2;
	public static final int ACTION_TOGGLE_TACTICAL = 3;
	public static final int ACTION_CYCLE_TACTICAL_MODE = 4;
	public static final int ACTION_MAG_CHECK = 5;
	public static final int ACTION_TOGGLE_CUSTOMIZE = 6;

	public static final int MAG_OP_OPEN_SESSION = 0;
	public static final int MAG_OP_CLOSE_SESSION = 1;
	public static final int MAG_OP_SWITCH_BOX_SLOT = 2;
	public static final int MAG_OP_LOAD_ONE = 3;
	public static final int MAG_OP_UNLOAD_ONE = 4;

	public static final int TACTICAL_FLAG_INFANTRY_NVG = 1 << 3;
	public static final long TOAST_DURATION_MS = 2200L;

	public static final int FOLEY_MAG_OUT = 0;
	public static final int FOLEY_MAG_IN = 1;
	public static final int FOLEY_AK_BOLT_RACK = 2;
	public static final int FOLEY_M4_BOLT_RELEASE = 3;
	public static final int FOLEY_BOLT_LOCK_M4 = 4;
	public static final int FOLEY_SELECTOR_CLICK = 5;
	public static final int FOLEY_TACTICAL_SWITCH = 6;
	public static final int FOLEY_DRAW = 7;
	public static final int FOLEY_PUT_AWAY = 8;
	public static final int FOLEY_MAG_SEAT = 9;
	public static final int FOLEY_BOLT_CLOSE = 10;
	public static final int FOLEY_BOLT_BACK = 11;
	public static final int FOLEY_PISTOL_SLIDE_PULL = 12;
	public static final int FOLEY_PISTOL_SLIDE_RELEASE = 13;
	public static final int FOLEY_CUSTOM_PROFILE = 14;

	public static final float RELOAD_DRY_MAG_PHASE_END = 0.62f;
	public static final float RELOAD_TAC_MAG_PHASE_END = 0.88f;

	public record WeaponFoleyCue(int kind, boolean isM4, int weaponKind, String customSoundEvent) {
		public WeaponFoleyCue(int kind, boolean isM4) {
			this(kind, isM4, isM4 ? 1 : 0, null);
		}
		public WeaponFoleyCue(int kind, boolean isM4, int weaponKind) {
			this(kind, isM4, weaponKind, null);
		}
	}

	public static final float PUT_AWAY_DURATION_S = 0.38f;
	public static final float DRAW_DURATION_S = 0.70f;
	public static final float DRAW_FIRST_DURATION_S = 1.30f;
	public static final float DRAW_FIRST_FIRE_LOCKOUT_S = 1.10f;
	public static final float BOLT_CYCLE_DURATION_S = 1.28f;
	public static final float MELEE_BASH_DURATION_S = 0.48f;
	public static final float TAC_SPRINT_MAX_DURATION_S = 4.0f;

	public enum WeaponActionAnim {
		IDLE,
		EQUIP,
		DRAW_FIRST,
		PUT_AWAY,
		FIRE,
		BOLT_CYCLE,
		RELOAD_TACTICAL,
		RELOAD_DRY,
		RELOAD_START,
		RELOAD_EMPTY_START,
		RELOAD_LOOP,
		RELOAD_END,
		RELOAD_CANCEL,
		MAG_CHECK,
		INSPECT,
		INSPECT_EMPTY,
		FIRE_MODE_SWITCH,
		TACTICAL_TOGGLE,
		MELEE_BASH,
		ATTACH_SWAP,
		ROLL_TUCK
	}

	public record ProjectedSlotAnchor(
		AttachSlotKind slot,
		float screenX,
		float screenY,
		boolean visible
	) {
	}

	public record RemoteStanceState(
		int entityId,
		PlayerStance stance,
		int transitionMs,
		boolean crawling,
		long updatedAtMs
	) {
	}

	public record InventoryItemRef(int invSlot, String itemId, int magCount) {
	}

	/**
	 * One selectable option for a weapon attachment slot: either {@code invSlot == -1} ({@code [∅ Снять]})
	 * or a real item currently in the player's inventory or already mounted on the rifle.
	 */
	public record SlotOption(
		int invSlot,
		String itemId,
		boolean equipped,
		int magCount
	) {
		public boolean isEmptyDetach() {
			return itemId == null || itemId.isEmpty();
		}
	}

	public record DiegeticToast(String text, int accentArgb, long expiresAtMs) {
	}

	public record JumpFeedback(boolean allowed, float heightMult, float horizMult, int effortTier) {
		public static final JumpFeedback BLOCKED = new JumpFeedback(false, 0.0f, 0.0f, 3);
	}

	private final WeaponProceduralPhysics physics = new WeaponProceduralPhysics();
	private final WeaponAnimationGraph animGraph = new WeaponAnimationGraph();
	private final Set<Long> drawnWeaponNonces = ConcurrentHashMap.newKeySet();
	private final Map<Integer, RemoteStanceState> remoteStances = new ConcurrentHashMap<>();
	private final Map<Integer, PlayerWeaponVisualSync> remoteWeaponVisuals = new ConcurrentHashMap<>();
	private final EnumMap<AttachSlotKind, ProjectedSlotAnchor> slotAnchors = new EnumMap<>(AttachSlotKind.class);
	private final ArrayDeque<WeaponFoleyCue> pendingFoleyCues = new ArrayDeque<>(16);

	private WeaponStateSync latestWeaponState;
	private MagPackSessionSync latestMagPackSync;
	private WeaponHitFeedback latestHitFeedback;

	private String heldWeaponId = "";
	private int lastHeldSlotIndex = -1;
	private long lastHeldItemNonce;
	private final String[] activeAttachments = new String[] {"", "", "", "", ""};
	private int chamberAmmoId;
	private int magCount;
	private int magCap = 30;
	private FireMode fireMode = FireMode.SEMI;
	private TacticalMode tacticalMode = TacticalMode.OFF;
	private boolean boltLockedOpen;
	private boolean ejectPortFlapOpen;
	private float heat01;
	private int reloadState;
	private int reloadRemainingMs;

	private PlayerStance localStance = PlayerStance.STANDING;
	private boolean localCrawling;
	private boolean localMounted;
	private boolean adsActive;
	private float adsProgress01;
	private boolean backupIronsActive;
	private boolean holdBreathActive;
	private boolean infantryNvgActive;

	private float obstruction01;
	private ObstructionPose obstructionPose = ObstructionPose.CLEAR;
	private boolean barrelBumpedThisContact;
	private boolean sprintActive;
	private boolean tacSprintActive;
	private float tacSprintBlend01;
	private float tacSprintElapsedS;
	private int pendingHotbarSlot = -1;
	private float hotbarPutAwayRemainingS;
	private boolean pendingHolsterPacket;
	private boolean pendingDrawPacket;
	private float meleeCooldownS;
	private float drawLockoutS;
	private float cameraBonePitchDeg;
	private float cameraBoneYawDeg;
	private float cameraBoneRollDeg;
	private float cameraBoneOffsetXM;
	private float cameraBoneOffsetYM;
	private float cameraBoneOffsetZM;
	private float flinchPitchDeg;
	private float flinchYawDeg;
	private float flinchRollDeg;
	private long lastMovementSyncMs;
	private int lastSentMovementFlags = -1;
	private boolean wasGroundedForAnim = true;
	private float prevAirVelYMps = 0.0f;
	private boolean prevAdsForGraph;
	private boolean prevWallRetractForGraph;
	private boolean prevMountedForGraph;
	private boolean foleySelectorFired;
	private boolean foleyTacticalFired;

	private boolean customizeMode;
	private int customizeWeaponSlot = -1;
	private AttachSlotKind selectedSlotKind = AttachSlotKind.OPTIC;
	private float customizeProgress01;
	private float customizeGazeX;
	private float customizeGazeY;
	private int pendingCustomizeScrollDelta;
	private float attachSwapAnimS;
	private AttachSlotKind lastSwappedSlot;

	private WeaponActionAnim actionAnim = WeaponActionAnim.IDLE;
	private float actionAnimTimeS;
	private float actionAnimDurationS;
	private boolean foleyMagReleaseFired;
	private boolean foleyMagOutFired;
	private boolean foleyMagInFired;
	private boolean foleyMagSeatFired;
	private boolean foleyBoltBackFired;
	private boolean foleyBoltForwardFired;
	private boolean foleyBoltRackFired;
	private boolean graphEvaluatedThisAction;
	private float boltKickU;
	private float triggerPull01;
	private float pendingBoltCycleDelayS;
	private boolean pendingBoltCasingEject;
	private boolean pendingSpentBoltCasing;

	private int shotSeq;
	private long lastShotSentMs;
	private int pendingLocalPredictedFlashes;
	private long lastLocalPredictedFlashMs;
	private long fpMuzzleFlashStartNs;
	private int fpMuzzleFlashVariant;
	private float fpMuzzleFlashRollRad;
	private int fpMuzzleFlashFlipBits;
	private boolean fpMuzzleFlashSuppressed;
	private boolean semiTriggerLatched;
	private boolean dryFireLatched;
	private long lastObstructionSyncMs;
	private int lastSyncedObstructionQ = -1;
	private int lastSyncedAdsQ = -1;
	private int lastSyncedTacFlags = -1;

	private final double[] lastMuzzleWorldPos = new double[3];
	private final float[] lastMuzzleForwardDir = new float[] {0.0f, 0.0f, -1.0f};
	private boolean hasLastMuzzleTransform;
	private final double[] lastEjectPortWorldPos = new double[3];
	private boolean hasLastEjectPortPos;

	// Projected 3D magnified ocular lens screen circle (OpenGL bottom-left UV space) for s0_weapon_fx.fsh
	private float lensScreenU = 0.5f;
	private float lensScreenV = 0.5f;
	private float lensScreenRadiusY;
	private boolean lensProjectedVisible;

	private DiegeticToast activeToast;
	private String pendingRejectToast;

	// Per-frame 60-144 Hz visual physics clock & cached tick environment inputs
	private long lastRenderFrameNs;
	private float lastFrameYawDeg;
	private float lastFramePitchDeg;
	private boolean hasLastFrameLook;
	private float cachedAdsTimeMult = 1.0f;
	private float cachedMedAdsMult = 1.0f;
	private float cachedHorizSpeedMps;
	private boolean cachedInRain;
	private boolean cachedInWater;

	// Block 3: Strictly diegetic client-predicted dual stamina (zero HUD elements) + 5-channel physio context
	private float legStamina = 100.0f;
	private float armStamina = 100.0f;
	private float jumpFatigueStack = 0.0f;
	private float jumpCooldownS = 0.0f;
	private float staminaRollCooldownS = 0.0f;
	private float landingSlowRemainingS = 0.0f;
	private float landingSlowMult = 1.0f;
	private boolean legExhausted = false;
	private boolean armExhausted = false;
	private float totalGearKg = 0.0f;
	private boolean staminaCreativeExempt = false;
	private float cachedWeaponErgo = 60.0f;
	private float cachedArmInjuryDrainMult = 1.0f;
	private boolean cachedOnGround = true;
	private boolean cachedBleeding = false;
	private float cachedHydration01 = 1.0f;
	private float cachedEnergy01 = 1.0f;
	private float cachedEffectivePain01 = 0.0f;
	private float cachedLeftArmHpRatio = 1.0f;
	private float cachedRightArmHpRatio = 1.0f;
	private boolean cachedLeftArmFractured = false;
	private boolean cachedRightArmFractured = false;
	private float cachedConcussion01 = 0.0f;
	private float cachedAdrenaline01 = 0.0f;
	private float cachedMorphine01 = 0.0f;
	private int pendingJumpEffortTier = 0;

	// Unified 1P=3P unarmed combat & block-mining action state (stepped smoothly at render FPS)
	private int unarmedActionKind = Sector0Messages.BODY_ACTION_NONE;
	private float unarmedActionElapsedS = 0.0f;
	private float unarmedActionDurationS = 0.0f;
	private boolean unarmedPunchLeftNext = false;
	private long lastUnarmedMineSyncMs = 0L;

	public WeaponProceduralPhysics physics() {
		return physics;
	}

	public WeaponAnimationGraph animationGraph() {
		return animGraph;
	}

	public synchronized void clear() {
		physics.reset();
		animGraph.reset();
		drawnWeaponNonces.clear();
		remoteStances.clear();
		remoteWeaponVisuals.clear();
		slotAnchors.clear();
		pendingFoleyCues.clear();
		latestWeaponState = null;
		latestMagPackSync = null;
		latestHitFeedback = null;
		heldWeaponId = "";
		lastHeldSlotIndex = -1;
		lastHeldItemNonce = 0L;
		Arrays.fill(activeAttachments, "");
		chamberAmmoId = 0;
		magCount = 0;
		magCap = 30;
		fireMode = FireMode.SEMI;
		tacticalMode = TacticalMode.OFF;
		boltLockedOpen = false;
		ejectPortFlapOpen = false;
		heat01 = 0.0f;
		reloadState = 0;
		reloadRemainingMs = 0;
		localStance = PlayerStance.STANDING;
		localCrawling = false;
		localMounted = false;
		adsActive = false;
		adsProgress01 = 0.0f;
		backupIronsActive = false;
		holdBreathActive = false;
		infantryNvgActive = false;
		obstruction01 = 0.0f;
		obstructionPose = ObstructionPose.CLEAR;
		barrelBumpedThisContact = false;
		sprintActive = false;
		tacSprintActive = false;
		tacSprintBlend01 = 0.0f;
		tacSprintElapsedS = 0.0f;
		pendingHotbarSlot = -1;
		hotbarPutAwayRemainingS = 0.0f;
		pendingHolsterPacket = false;
		pendingDrawPacket = false;
		meleeCooldownS = 0.0f;
		drawLockoutS = 0.0f;
		cameraBonePitchDeg = 0.0f;
		cameraBoneYawDeg = 0.0f;
		cameraBoneRollDeg = 0.0f;
		cameraBoneOffsetXM = 0.0f;
		cameraBoneOffsetYM = 0.0f;
		cameraBoneOffsetZM = 0.0f;
		lastCameraBoneUpdateNs = 0L;
		flinchPitchDeg = 0.0f;
		flinchYawDeg = 0.0f;
		flinchRollDeg = 0.0f;
		lastMovementSyncMs = 0L;
		lastSentMovementFlags = -1;
		wasGroundedForAnim = true;
		prevAirVelYMps = 0.0f;
		prevAdsForGraph = false;
		prevWallRetractForGraph = false;
		prevMountedForGraph = false;
		foleySelectorFired = false;
		foleyTacticalFired = false;
		customizeMode = false;
		customizeWeaponSlot = -1;
		selectedSlotKind = AttachSlotKind.OPTIC;
		customizeProgress01 = 0.0f;
		attachSwapAnimS = 0.0f;
		lastSwappedSlot = null;
		actionAnim = WeaponActionAnim.IDLE;
		actionAnimTimeS = 0.0f;
		actionAnimDurationS = 0.0f;
		foleyMagReleaseFired = false;
		foleyMagOutFired = false;
		foleyMagInFired = false;
		foleyMagSeatFired = false;
		foleyBoltBackFired = false;
		foleyBoltForwardFired = false;
		foleyBoltRackFired = false;
		graphEvaluatedThisAction = false;
		boltKickU = 0.0f;
		triggerPull01 = 0.0f;
		pendingBoltCycleDelayS = 0.0f;
		pendingBoltCasingEject = false;
		pendingSpentBoltCasing = false;
		shotSeq = 0;
		lastShotSentMs = 0L;
		pendingLocalPredictedFlashes = 0;
		lastLocalPredictedFlashMs = 0L;
		fpMuzzleFlashStartNs = 0L;
		fpMuzzleFlashVariant = 0;
		fpMuzzleFlashRollRad = 0.0f;
		fpMuzzleFlashFlipBits = 0;
		fpMuzzleFlashSuppressed = false;
		semiTriggerLatched = false;
		dryFireLatched = false;
		lastObstructionSyncMs = 0L;
		lastSyncedObstructionQ = -1;
		lastSyncedAdsQ = -1;
		lastSyncedTacFlags = -1;
		hasLastMuzzleTransform = false;
		hasLastEjectPortPos = false;
		lensScreenU = 0.5f;
		lensScreenV = 0.5f;
		lensScreenRadiusY = 0.0f;
		lensProjectedVisible = false;
		activeToast = null;
		pendingRejectToast = null;
		lastRenderFrameNs = 0L;
		hasLastFrameLook = false;
		cachedAdsTimeMult = 1.0f;
		cachedMedAdsMult = 1.0f;
		cachedHorizSpeedMps = 0.0f;
		cachedInRain = false;
		cachedInWater = false;
		legStamina = 100.0f;
		armStamina = 100.0f;
		jumpFatigueStack = 0.0f;
		jumpCooldownS = 0.0f;
		staminaRollCooldownS = 0.0f;
		landingSlowRemainingS = 0.0f;
		landingSlowMult = 1.0f;
		legExhausted = false;
		armExhausted = false;
		totalGearKg = 0.0f;
		staminaCreativeExempt = false;
		cachedWeaponErgo = 60.0f;
		cachedArmInjuryDrainMult = 1.0f;
		cachedOnGround = true;
		cachedBleeding = false;
		cachedHydration01 = 1.0f;
		cachedEnergy01 = 1.0f;
		cachedEffectivePain01 = 0.0f;
		cachedLeftArmHpRatio = 1.0f;
		cachedRightArmHpRatio = 1.0f;
		cachedLeftArmFractured = false;
		cachedRightArmFractured = false;
		cachedConcussion01 = 0.0f;
		cachedAdrenaline01 = 0.0f;
		cachedMorphine01 = 0.0f;
		pendingJumpEffortTier = 0;
		unarmedActionKind = Sector0Messages.BODY_ACTION_NONE;
		unarmedActionElapsedS = 0.0f;
		unarmedActionDurationS = 0.0f;
		unarmedPunchLeftNext = false;
		lastUnarmedMineSyncMs = 0L;
	}

	public synchronized void onWeaponStateSync(WeaponStateSync sync, long nowMs) {
		if (sync == null) {
			return;
		}
		WeaponStateSync prev = this.latestWeaponState;
		this.latestWeaponState = sync;
		this.heldWeaponId = sync.weaponId();
		this.chamberAmmoId = sync.chamberAmmoId();
		this.magCount = sync.magCount();
		this.magCap = Math.max(1, sync.magCap());
		FireMode nextMode = FireMode.fromWireTag(sync.fireMode());
		TacticalMode nextTac = TacticalMode.fromWireTag(sync.tacticalMode());
		boolean wasBoltLocked = this.boltLockedOpen;
		this.boltLockedOpen = sync.boltLockedOpen();
		if (!wasBoltLocked && this.boltLockedOpen && WeaponAssetRegistry.hasBoltHoldOpenId(sync.weaponId())) {
			enqueueFoleyCue(FOLEY_BOLT_LOCK_M4, isCurrentWeaponM4());
		}
		float syncedHeat = Math.clamp(sync.heatQ() / 255.0f, 0.0f, 1.0f);
		float mergedHeat = Math.max(physics.heat01(), syncedHeat);
		physics.setHeat01(mergedHeat);
		this.heat01 = mergedHeat;
		this.reloadState = sync.reloadState();
		this.reloadRemainingMs = sync.reloadRemainingMs();

		List<String> incoming = sync.equippedAttachments();
		for (int i = 0; i < 5; i++) {
			String nextAtt = i < incoming.size() ? incoming.get(i) : "";
			String normNext = nextAtt == null ? "" : nextAtt;
			boolean changed = !Objects.equals(activeAttachments[i], normNext);
			if (changed && i == AttachSlotKind.OPTIC.index()) {
				this.backupIronsActive = false;
			}
			if (prev != null && changed) {
				lastSwappedSlot = AttachSlotKind.fromWireTag(i);
				attachSwapAnimS = 0.42f;
			}
			activeAttachments[i] = normNext;
		}
		if (activeAttachments[AttachSlotKind.MAG.index()].isEmpty() && !sync.magId().isEmpty()) {
			activeAttachments[AttachSlotKind.MAG.index()] = sync.magId();
		}

		if (prev != null && prev.fireMode() != sync.fireMode()) {
			startActionAnim(WeaponActionAnim.FIRE_MODE_SWITCH, 0.28f);
			showToast(nextMode == FireMode.AUTO ? "Режим: АВТО" : "Режим: ОДИН.", 0xFFE5B44B, nowMs);
		}
		if (prev != null && prev.tacticalMode() != sync.tacticalMode()) {
			startActionAnim(WeaponActionAnim.TACTICAL_TOGGLE, 0.22f);
		}
		int newReloadPhase = Sector0Messages.reloadStatePhase(sync.reloadState());
		int prevReloadPhase = prev == null ? Sector0Messages.RELOAD_PHASE_IDLE : Sector0Messages.reloadStatePhase(prev.reloadState());
		if (newReloadPhase != Sector0Messages.RELOAD_PHASE_IDLE
			&& (prev == null || prev.reloadState() != sync.reloadState())) {
			pendingBoltCycleDelayS = 0.0f;
			float dur = sync.reloadRemainingMs() > 0 ? sync.reloadRemainingMs() / 1000.0f : 2.15f;
			WeaponActionAnim reloadAnim = switch (newReloadPhase) {
				case Sector0Messages.RELOAD_PHASE_DRY -> WeaponActionAnim.RELOAD_DRY;
				case Sector0Messages.RELOAD_PHASE_CYCLIC_START -> WeaponActionAnim.RELOAD_START;
				case Sector0Messages.RELOAD_PHASE_CYCLIC_EMPTY_START -> WeaponActionAnim.RELOAD_EMPTY_START;
				case Sector0Messages.RELOAD_PHASE_CYCLIC_LOOP -> WeaponActionAnim.RELOAD_LOOP;
				case Sector0Messages.RELOAD_PHASE_CYCLIC_END -> WeaponActionAnim.RELOAD_END;
				case Sector0Messages.RELOAD_PHASE_CYCLIC_CANCEL -> WeaponActionAnim.RELOAD_CANCEL;
				default -> WeaponActionAnim.RELOAD_TACTICAL;
			};
			startActionAnim(reloadAnim, dur);
		} else if (newReloadPhase == Sector0Messages.RELOAD_PHASE_IDLE && isReloadAction(actionAnim)) {
			clearActionAnimInternal();
			animGraph.cancelAction(0.08f);
		}
		if (sync.rejectReason() == 10) {
			this.pendingRejectToast = "Нет запасного магазина";
			showToast(this.pendingRejectToast, 0xFFE5B44B, nowMs);
		} else if (sync.rejectReason() == 11) {
			this.pendingRejectToast = "Обойма уже полная";
			showToast(this.pendingRejectToast, 0xFFE5B44B, nowMs);
		}
		this.fireMode = nextMode;
		this.tacticalMode = nextTac;
	}

	public synchronized void onMagPackSessionSync(MagPackSessionSync sync, long nowMs) {
		this.latestMagPackSync = sync;
		if (sync != null && sync.rejectReason() != 0) {
			String msg = switch (sync.rejectReason()) {
				case 1 -> "Слишком быстро";
				case 2 -> "Слоты изменены — сессия закрыта";
				case 3 -> "Несовместимый калибр";
				case 4 -> "Магазин полон";
				case 5 -> "Пачка пуста";
				case 6 -> "Магазин пуст";
				case 7 -> "Пачка полна";
				case 8 -> "Другой тип патронов";
				default -> null;
			};
			if (msg != null) {
				showToast(msg, 0xFFE04848, nowMs);
			}
		}
	}

	public synchronized void onPlayerStanceSync(PlayerStanceSync sync, int localEntityId, long nowMs) {
		if (sync == null) {
			return;
		}
		PlayerStance parsed = PlayerStance.fromWireTag(sync.stance());
		remoteStances.put(sync.entityId(), new RemoteStanceState(
			sync.entityId(), parsed, sync.transitionMs(), sync.crawling(), nowMs
		));
		if (localEntityId != Integer.MIN_VALUE && sync.entityId() == localEntityId) {
			if (parsed != this.localStance) {
				float durS = sync.transitionMs() > 0 ? sync.transitionMs() / 1000.0f : 0.42f;
				physics.beginStanceTransition(this.localStance, parsed, durS, false);
				this.localStance = parsed;
			}
			this.localCrawling = sync.crawling();
		}
	}

	public synchronized void onPlayerWeaponVisualSync(PlayerWeaponVisualSync sync, int localEntityId) {
		if (sync == null) {
			return;
		}
		remoteWeaponVisuals.put(sync.entityId(), sync);
	}

	public synchronized void onWeaponHitFeedback(WeaponHitFeedback feedback, long nowMs) {
		this.latestHitFeedback = feedback;
	}

	public synchronized void syncHeldItemFromPlayer(String weaponId, String[] fallbackAttachments) {
		syncHeldItemFromPlayer(weaponId, fallbackAttachments, -1, -1, -1, false, -1, -1, 0L);
	}

	public synchronized void syncHeldItemFromPlayer(
		String weaponId,
		String[] fallbackAttachments,
		int nbtChamberAmmoId,
		int nbtMagCount,
		int nbtMagCap,
		boolean nbtBoltOpen,
		int nbtFireModeTag
	) {
		syncHeldItemFromPlayer(
			weaponId, fallbackAttachments,
			nbtChamberAmmoId, nbtMagCount, nbtMagCap, nbtBoltOpen, nbtFireModeTag,
			-1, 0L
		);
	}

	public synchronized void syncHeldItemFromPlayer(
		String weaponId,
		String[] fallbackAttachments,
		int nbtChamberAmmoId,
		int nbtMagCount,
		int nbtMagCap,
		boolean nbtBoltOpen,
		int nbtFireModeTag,
		int heldSlotIndex,
		long itemNonce
	) {
		String norm = weaponId == null ? "" : weaponId;
		boolean idChanged = !norm.equals(this.heldWeaponId);
		boolean slotChanged = !norm.isEmpty() && heldSlotIndex >= 0 && this.lastHeldSlotIndex >= 0
			&& heldSlotIndex != this.lastHeldSlotIndex;
		boolean nonceChanged = !norm.isEmpty() && itemNonce != 0L && this.lastHeldItemNonce != 0L
			&& itemNonce != this.lastHeldItemNonce;
		if (idChanged || slotChanged || nonceChanged) {
			this.heldWeaponId = norm;
			this.latestWeaponState = null;
			this.ejectPortFlapOpen = false;
			this.backupIronsActive = false;
			this.customizeMode = false;
			this.customizeWeaponSlot = -1;
			this.semiTriggerLatched = false;
			this.dryFireLatched = false;
			this.reloadState = 0;
			this.reloadRemainingMs = 0;
			this.pendingBoltCycleDelayS = 0.0f;
			this.pendingBoltCasingEject = false;
			this.pendingSpentBoltCasing = false;
			this.heat01 = 0.0f;
			this.prevAdsForGraph = false;
			this.prevWallRetractForGraph = false;
			this.prevMountedForGraph = false;
			animGraph.cancelAdditive("ads_in", 0.0f);
			animGraph.cancelAdditive("ads_out", 0.0f);
			animGraph.cancelAdditive("wall_retract", 0.0f);
			animGraph.cancelAdditive("cover_mount", 0.0f);
			physics.setHeat01(0.0f);
			if (!norm.isEmpty()) {
				if (heldSlotIndex >= 0) {
					this.lastHeldSlotIndex = heldSlotIndex;
				}
				if (itemNonce != 0L) {
					this.lastHeldItemNonce = itemNonce;
				}
				this.pendingHotbarSlot = -1;
				this.hotbarPutAwayRemainingS = 0.0f;
				boolean firstDraw = itemNonce != 0L && drawnWeaponNonces.add(itemNonce);
				if (firstDraw) {
					this.drawLockoutS = Math.max(this.drawLockoutS, DRAW_FIRST_FIRE_LOCKOUT_S);
					startActionAnim(WeaponActionAnim.DRAW_FIRST, DRAW_FIRST_DURATION_S);
				} else {
					this.drawLockoutS = Math.max(this.drawLockoutS, DRAW_DURATION_S);
					startActionAnim(WeaponActionAnim.EQUIP, DRAW_DURATION_S);
				}
				this.pendingDrawPacket = true;
				if (fallbackAttachments != null && fallbackAttachments.length == 5) {
					System.arraycopy(fallbackAttachments, 0, this.activeAttachments, 0, 5);
				}
				if (nbtChamberAmmoId >= 0) {
					this.chamberAmmoId = nbtChamberAmmoId;
				}
				if (nbtMagCount >= 0) {
					this.magCount = nbtMagCount;
				}
				if (nbtMagCap > 0) {
					this.magCap = nbtMagCap;
				}
				this.boltLockedOpen = nbtBoltOpen;
				if (nbtFireModeTag >= 0) {
					this.fireMode = FireMode.fromWireTag(nbtFireModeTag);
				}
			} else {
				this.lastHeldSlotIndex = -1;
				this.lastHeldItemNonce = 0L;
				Arrays.fill(this.activeAttachments, "");
				this.chamberAmmoId = 0;
				this.magCount = 0;
				this.boltLockedOpen = false;
				this.adsActive = false;
				this.adsProgress01 = 0.0f;
				this.hasLastMuzzleTransform = false;
				this.hasLastEjectPortPos = false;
				clearActionAnimInternal();
				animGraph.cancelAction(0.0f);
			}
		} else if (!norm.isEmpty()) {
			if (heldSlotIndex >= 0) {
				this.lastHeldSlotIndex = heldSlotIndex;
			}
			if (itemNonce != 0L) {
				this.lastHeldItemNonce = itemNonce;
			}
			if (latestWeaponState == null) {
				if (fallbackAttachments != null && fallbackAttachments.length == 5) {
					System.arraycopy(fallbackAttachments, 0, this.activeAttachments, 0, 5);
				}
				if (nbtChamberAmmoId >= 0) {
					this.chamberAmmoId = nbtChamberAmmoId;
				}
				if (nbtMagCount >= 0) {
					this.magCount = nbtMagCount;
				}
				if (nbtMagCap > 0) {
					this.magCap = nbtMagCap;
				}
				this.boltLockedOpen = nbtBoltOpen;
			}
		}
	}

	/**
	 * Tracks hotbar slot index and item nonce on the 1P render loop so switching between two identical
	 * rifles immediately triggers the {@link WeaponActionAnim#EQUIP} draw animation.
	 */
	public synchronized void syncHeldSlotAndNonce(String weaponId, int heldSlotIndex, long itemNonce) {
		if (weaponId == null || weaponId.isEmpty() || !weaponId.equals(this.heldWeaponId)) {
			return;
		}
		boolean slotChanged = heldSlotIndex >= 0 && this.lastHeldSlotIndex >= 0 && heldSlotIndex != this.lastHeldSlotIndex;
		boolean nonceChanged = itemNonce != 0L && this.lastHeldItemNonce != 0L && itemNonce != this.lastHeldItemNonce;
		if (heldSlotIndex >= 0) {
			this.lastHeldSlotIndex = heldSlotIndex;
		}
		if (itemNonce != 0L) {
			this.lastHeldItemNonce = itemNonce;
		}
		if (slotChanged || nonceChanged) {
			this.latestWeaponState = null;
			this.ejectPortFlapOpen = false;
			this.backupIronsActive = false;
			this.customizeMode = false;
			this.customizeWeaponSlot = -1;
			this.semiTriggerLatched = false;
			this.dryFireLatched = false;
			this.reloadState = 0;
			this.reloadRemainingMs = 0;
			this.pendingBoltCycleDelayS = 0.0f;
			this.pendingBoltCasingEject = false;
			this.pendingSpentBoltCasing = false;
			this.heat01 = 0.0f;
			this.prevAdsForGraph = false;
			this.prevWallRetractForGraph = false;
			this.prevMountedForGraph = false;
			animGraph.cancelAdditive("ads_in", 0.0f);
			animGraph.cancelAdditive("ads_out", 0.0f);
			animGraph.cancelAdditive("wall_retract", 0.0f);
			animGraph.cancelAdditive("cover_mount", 0.0f);
			physics.setHeat01(0.0f);
			boolean firstDraw = itemNonce != 0L && drawnWeaponNonces.add(itemNonce);
			if (firstDraw) {
				this.drawLockoutS = Math.max(this.drawLockoutS, DRAW_FIRST_FIRE_LOCKOUT_S);
				startActionAnim(WeaponActionAnim.DRAW_FIRST, DRAW_FIRST_DURATION_S);
			} else {
				this.drawLockoutS = Math.max(this.drawLockoutS, DRAW_DURATION_S);
				startActionAnim(WeaponActionAnim.EQUIP, DRAW_DURATION_S);
			}
			this.pendingDrawPacket = true;
		}
	}

	/**
	 * Shifts the stored previous-frame look angles by self-applied camera recoil so {@code addMouseLookDelta}
	 * does not mistake camera recoil for mouse input and pull weapon lag downward against recoil.
	 */
	public synchronized void compensateCameraRecoilLookDelta(float yawDeg, float pitchDeg) {
		if (!hasLastFrameLook) {
			return;
		}
		if (Float.isFinite(yawDeg)) {
			lastFrameYawDeg += yawDeg;
		}
		if (Float.isFinite(pitchDeg)) {
			lastFramePitchDeg += pitchDeg;
		}
	}

	public synchronized boolean hasRoundToFire() {
		return !heldWeaponId.isEmpty() && !boltLockedOpen && (chamberAmmoId > 0 || magCount > 0);
	}

	public synchronized void onDryFireClick() {
		this.triggerPull01 = 0.85f;
		this.dryFireLatched = true;
	}

	public synchronized boolean isDryFireLatched() {
		return dryFireLatched;
	}

	public synchronized void setDryFireLatched(boolean latched) {
		this.dryFireLatched = latched;
	}

	public synchronized boolean isRenderFrameDriven(long nowNs) {
		return lastRenderFrameNs != 0L && (nowNs - lastRenderFrameNs) < 120_000_000L;
	}

	/**
	 * Advances all procedural weapon physics, ADS/customize blends, movement kinematics, and mouse look lag
	 * at full render frame rate (60-144+ Hz) instead of choppy 20 Hz game ticks.
	 */
	public synchronized void stepRenderFrame(
		long nowNs,
		float playerYawDeg,
		float playerPitchDeg,
		float effectiveErgo,
		float strafeMps,
		float forwardMps,
		float velYMps,
		boolean onGround
	) {
		if (nowNs <= 0L) {
			return;
		}
		float dtS;
		if (lastRenderFrameNs == 0L || (nowNs - lastRenderFrameNs) > 150_000_000L) {
			dtS = 1.0f / 60.0f;
			hasLastFrameLook = false;
		} else {
			long deltaNs = nowNs - lastRenderFrameNs;
			if (deltaNs < 500_000L) {
				return; // already stepped this render frame
			}
			dtS = Math.clamp(deltaNs * 1e-9f, 0.0005f, 0.05f);
		}
		lastRenderFrameNs = nowNs;

		if (hasLastFrameLook && Float.isFinite(playerYawDeg) && Float.isFinite(playerPitchDeg)) {
			float dYaw = playerYawDeg - lastFrameYawDeg;
			while (dYaw > 180.0f) {
				dYaw -= 360.0f;
			}
			while (dYaw < -180.0f) {
				dYaw += 360.0f;
			}
			float dPitch = playerPitchDeg - lastFramePitchDeg;
			physics.addMouseLookDelta(dYaw, dPitch, effectiveErgo);
		}
		if (Float.isFinite(playerYawDeg) && Float.isFinite(playerPitchDeg)) {
			lastFrameYawDeg = playerYawDeg;
			lastFramePitchDeg = playerPitchDeg;
			hasLastFrameLook = true;
		}

		float horizMps = (float) Math.hypot(strafeMps, forwardMps);
		cachedHorizSpeedMps = horizMps;
		boolean sprintPose = sprintActive && !customizeMode && adsProgress01 < 0.15f
			&& !isReloading() && actionAnim != WeaponActionAnim.BOLT_CYCLE;
		physics.stepMovementKinematics(dtS, sprintPose, isLocalCrawling(), strafeMps, forwardMps, velYMps, onGround);
		physics.stepSmoothedObstruction(obstruction01, dtS);
		if (heldWeaponId.isEmpty()
			|| actionAnim == WeaponActionAnim.PUT_AWAY
			|| actionAnim == WeaponActionAnim.EQUIP
			|| actionAnim == WeaponActionAnim.DRAW_FIRST) {
			float camDecay = (float) Math.exp(-dtS / 0.06f);
			cameraBonePitchDeg *= camDecay;
			cameraBoneYawDeg *= camDecay;
			cameraBoneRollDeg *= camDecay;
			cameraBoneOffsetXM *= camDecay;
			cameraBoneOffsetYM *= camDecay;
			cameraBoneOffsetZM *= camDecay;
		}
		advanceTimersInternal(dtS, cachedAdsTimeMult, cachedMedAdsMult, horizMps, cachedInRain, cachedInWater);
	}

	public synchronized void stepVisualTimers(
		float dtS,
		float adsTimeMult,
		float medAdsSpeedMult,
		float horizSpeedMps,
		boolean inRain,
		boolean inWater
	) {
		cachedAdsTimeMult = Float.isFinite(adsTimeMult) && adsTimeMult > 0.0f ? adsTimeMult : 1.0f;
		cachedMedAdsMult = Float.isFinite(medAdsSpeedMult) && medAdsSpeedMult > 0.0f ? medAdsSpeedMult : 1.0f;
		cachedHorizSpeedMps = Float.isFinite(horizSpeedMps) ? Math.max(0.0f, horizSpeedMps) : 0.0f;
		cachedInRain = inRain;
		cachedInWater = inWater;
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		// Skip tick-stepping when 1P render loop is actively stepping smoothly at monitor FPS.
		if (isRenderFrameDriven(System.nanoTime())) {
			return;
		}
		advanceTimersInternal(dtS, cachedAdsTimeMult, cachedMedAdsMult, cachedHorizSpeedMps, inRain, inWater);
	}

	private void advanceTimersInternal(
		float dtS,
		float adsTimeMult,
		float medAdsSpeedMult,
		float horizSpeedMps,
		boolean inRain,
		boolean inWater
	) {
		float targetAds = (adsActive && !customizeMode && !sprintActive && canLocalAds()
			&& !(localStance == PlayerStance.PRONE && localCrawling)) ? 1.0f : 0.0f;
		if (unarmedActionKind != Sector0Messages.BODY_ACTION_NONE && unarmedActionDurationS > 1e-4f) {
			unarmedActionElapsedS += dtS;
			if (unarmedActionElapsedS >= unarmedActionDurationS) {
				unarmedActionKind = Sector0Messages.BODY_ACTION_NONE;
				unarmedActionElapsedS = 0.0f;
				unarmedActionDurationS = 0.0f;
			}
		}
		if (armExhausted && !staminaCreativeExempt && adsActive) {
			adsActive = false;
			holdBreathActive = false;
			targetAds = 0.0f;
		}
		if (!canLocalHoldBreath() && holdBreathActive) {
			holdBreathActive = false;
		}
		stepLocalStaminaPrediction(dtS, horizSpeedMps);
		physics.stepPhysioAim(dtS, new PhysioAimInput(
			cachedEffectivePain01,
			cachedLeftArmHpRatio,
			cachedRightArmHpRatio,
			cachedLeftArmFractured,
			cachedRightArmFractured,
			legStamina / 100.0f,
			armStamina / 100.0f,
			legExhausted && !staminaCreativeExempt,
			armExhausted && !staminaCreativeExempt,
			cachedEnergy01,
			cachedConcussion01,
			cachedAdrenaline01,
			cachedMorphine01,
			localMounted,
			localStance == PlayerStance.PRONE,
			adsProgress01
		));
		float effectiveMedAdsMult = Math.max(0.35f, medAdsSpeedMult * physics.physioAdsSpeedMult());
		boolean curAdsDesired = !heldWeaponId.isEmpty() && targetAds > 0.5f;
		if (curAdsDesired != prevAdsForGraph) {
			if (curAdsDesired) {
				animGraph.cancelAdditive("ads_out", 0.05f);
				animGraph.setHeldAdditive("ads_in", true, 0.75f, 0.10f);
			} else {
				animGraph.setHeldAdditive("ads_in", false, 0.75f, 0.10f);
				if (!heldWeaponId.isEmpty()) {
					animGraph.triggerAdditive("ads_out", 0.75f);
				}
			}
			prevAdsForGraph = curAdsDesired;
		}
		boolean curWallRetract = !heldWeaponId.isEmpty() && obstruction01 >= 0.40f;
		if (curWallRetract != prevWallRetractForGraph) {
			animGraph.setHeldAdditive("wall_retract", curWallRetract, 0.65f, heldWeaponId.isEmpty() ? 0.0f : 0.18f);
			prevWallRetractForGraph = curWallRetract;
		}
		boolean curMounted = !heldWeaponId.isEmpty() && localMounted;
		if (curMounted != prevMountedForGraph) {
			animGraph.setHeldAdditive("cover_mount", curMounted, 0.90f, heldWeaponId.isEmpty() ? 0.0f : 0.12f);
			prevMountedForGraph = curMounted;
		}
		float safeAdsDur = Math.max(0.10f, 0.22f * adsTimeMult / effectiveMedAdsMult);
		float adsStep = dtS / safeAdsDur;
		if (adsProgress01 < targetAds) {
			adsProgress01 = Math.min(targetAds, adsProgress01 + adsStep);
		} else if (adsProgress01 > targetAds) {
			adsProgress01 = Math.max(targetAds, adsProgress01 - adsStep * 1.3f);
		}

		float targetCust = customizeMode ? 1.0f : 0.0f;
		float custRate = dtS / (customizeMode ? 0.30f : 0.20f);
		if (customizeProgress01 < targetCust) {
			customizeProgress01 = Math.min(targetCust, customizeProgress01 + custRate);
		} else if (customizeProgress01 > targetCust) {
			customizeProgress01 = Math.max(targetCust, customizeProgress01 - custRate);
		}

		if (attachSwapAnimS > 0.0f) {
			attachSwapAnimS = Math.max(0.0f, attachSwapAnimS - dtS);
		}
		if (meleeCooldownS > 0.0f) {
			meleeCooldownS = Math.max(0.0f, meleeCooldownS - dtS);
		}
		if (drawLockoutS > 0.0f) {
			drawLockoutS = Math.max(0.0f, drawLockoutS - dtS);
		}
		if (tacSprintActive) {
			tacSprintElapsedS = Math.min(TAC_SPRINT_MAX_DURATION_S, tacSprintElapsedS + dtS);
			if (tacSprintElapsedS >= TAC_SPRINT_MAX_DURATION_S) {
				tacSprintActive = false;
			}
		} else {
			tacSprintElapsedS = Math.max(0.0f, tacSprintElapsedS - dtS * 1.6f);
		}
		float targetTac = (tacSprintActive && sprintActive && !customizeMode && adsProgress01 < 0.15f
			&& !isReloading() && actionAnim != WeaponActionAnim.BOLT_CYCLE) ? 1.0f : 0.0f;
		float tacRate = dtS / (targetTac > tacSprintBlend01 ? 0.18f : 0.22f);
		tacSprintBlend01 = targetTac > tacSprintBlend01
			? Math.min(targetTac, tacSprintBlend01 + tacRate)
			: Math.max(targetTac, tacSprintBlend01 - tacRate);

		// Exponential decay for melee/shock combat flinch camera impulse
		float flinchDecay = (float) Math.exp(-dtS * 9.5f);
		flinchPitchDeg *= flinchDecay;
		flinchYawDeg *= flinchDecay;
		flinchRollDeg *= flinchDecay;
		if (Math.abs(flinchPitchDeg) < 0.01f) {
			flinchPitchDeg = 0.0f;
		}
		if (Math.abs(flinchYawDeg) < 0.01f) {
			flinchYawDeg = 0.0f;
		}
		if (Math.abs(flinchRollDeg) < 0.01f) {
			flinchRollDeg = 0.0f;
		}

		if (actionAnim != WeaponActionAnim.IDLE) {
			actionAnimTimeS += dtS;
			emitReloadFoleyForCurrentPhase();
			if (actionAnim != WeaponActionAnim.PUT_AWAY && actionAnimDurationS > 0.0f && actionAnimTimeS >= actionAnimDurationS) {
				clearActionAnimInternal();
			} else if (actionAnim == WeaponActionAnim.PUT_AWAY && pendingHotbarSlot < 0
				&& actionAnimDurationS > 0.0f && actionAnimTimeS >= actionAnimDurationS + 0.25f) {
				// Safety fallback if the queued hotbar slot stayed on the same firearm.
				clearActionAnimInternal();
				animGraph.cancelAction(0.08f);
			}
		}

		if (pendingBoltCycleDelayS > 0.0f) {
			pendingBoltCycleDelayS = Math.max(0.0f, pendingBoltCycleDelayS - dtS);
			if (pendingBoltCycleDelayS <= 0.0f
				&& WeaponAssetRegistry.isBoltActionId(heldWeaponId)
				&& !isReloading()
				&& !customizeMode
				&& pendingHotbarSlot < 0
				&& (actionAnim == WeaponActionAnim.IDLE || actionAnim == WeaponActionAnim.FIRE)) {
				startActionAnim(WeaponActionAnim.BOLT_CYCLE, BOLT_CYCLE_DURATION_S);
			}
		}

		boltKickU = Math.max(0.0f, boltKickU - dtS * 36.0f);
		triggerPull01 = Math.max(0.0f, triggerPull01 - dtS * 14.0f);

		physics.step(
			dtS,
			adsProgress01 > 0.5f,
			holdBreathActive && adsProgress01 > 0.5f,
			localStance,
			localMounted,
			horizSpeedMps,
			inRain,
			inWater
		);
		this.heat01 = physics.heat01();
	}

	public synchronized void onLocalShotFired(
		WeaponSpecLoader.WeaponDef weapon,
		float attachVMult,
		float attachHMult,
		float medRecoilMult,
		float rngSigned,
		long nowMs
	) {
		this.lastShotSentMs = nowMs;
		this.ejectPortFlapOpen = true;
		boolean isBoltAction = weapon != null && weapon.boltAction();
		this.boltKickU = isBoltAction ? 0.0f : (WeaponAssetRegistry.isPistolId(heldWeaponId) ? 2.15f : 2.6f);
		this.triggerPull01 = 1.0f;
		// Randomized 4-variant fading pixel-art 1P muzzle flash anchored directly to the live weapon muzzle
		int mix = shotSeq * 0x45D9F3B ^ (int) (nowMs & 0xFFFFL);
		mix ^= (mix >>> 16);
		this.fpMuzzleFlashStartNs = com.sector0.client.render.Sector0WorldRenderer.frameTimeNs();
		this.fpMuzzleFlashVariant = (this.fpMuzzleFlashVariant + 1 + (Math.abs(mix) % 3)) & 3;
		this.fpMuzzleFlashRollRad = ((mix >>> 4) & 0xFF) * (float) (Math.PI * 2.0 / 256.0);
		this.fpMuzzleFlashFlipBits = (mix >>> 12) & 3;
		this.fpMuzzleFlashSuppressed = isCurrentMuzzleSuppressed();
		boolean wasBoltLocked = this.boltLockedOpen;
		// Optimistic local ammo decrement so an empty weapon stops firing on the exact last round
		// without waiting for server round-trip latency (reconciled authoritatively by WeaponStateSync).
		if (chamberAmmoId > 0) {
			if (magCount > 0) {
				magCount--;
			} else {
				chamberAmmoId = 0;
				if (WeaponAssetRegistry.hasBoltHoldOpenId(heldWeaponId)) {
					boltLockedOpen = true;
				}
			}
		} else if (magCount > 0) {
			magCount--;
		}
		if (!wasBoltLocked && this.boltLockedOpen && WeaponAssetRegistry.hasBoltHoldOpenId(heldWeaponId)) {
			enqueueFoleyCue(FOLEY_BOLT_LOCK_M4, isCurrentWeaponM4());
		}
		if (isBoltAction) {
			this.pendingSpentBoltCasing = true;
		}
		if (isBoltAction && (magCount > 0 || chamberAmmoId > 0)) {
			// Manual bolt-action sniper: recoil punch finishes first, then player visibly lifts, pulls & locks bolt!
			this.pendingBoltCycleDelayS = 0.22f;
		} else {
			this.pendingBoltCycleDelayS = 0.0f;
		}
		if (actionAnim == WeaponActionAnim.IDLE || actionAnim == WeaponActionAnim.FIRE
			|| actionAnim == WeaponActionAnim.BOLT_CYCLE
			|| actionAnim == WeaponActionAnim.INSPECT || actionAnim == WeaponActionAnim.INSPECT_EMPTY) {
			startActionAnim(WeaponActionAnim.FIRE, isBoltAction ? 0.22f : 0.09f);
		}
		String fireClip = boltLockedOpen ? "fire_last_round" : (adsProgress01 > 0.5f ? "fire_ads" : "fire");
		animGraph.triggerAdditive(fireClip, 1.0f);
		if (weapon != null) {
			physics.onShot(weapon, attachVMult, attachHMult, localStance, localMounted, medRecoilMult, rngSigned);
		} else {
			physics.addHeat(WeaponProceduralPhysics.SHOT_HEAT_BASE);
		}
		if (isCurrentMuzzleSuppressed()) {
			physics.addHeat(WeaponProceduralPhysics.SHOT_HEAT_SUPPRESSED - WeaponProceduralPhysics.SHOT_HEAT_BASE);
		}
		this.heat01 = physics.heat01();
	}

	public synchronized int nextShotSeq() {
		return ++shotSeq;
	}

	public synchronized long lastShotSentMs() {
		return lastShotSentMs;
	}

	public synchronized boolean isSemiTriggerLatched() {
		return semiTriggerLatched;
	}

	public synchronized void setSemiTriggerLatched(boolean latched) {
		this.semiTriggerLatched = latched;
	}

	public synchronized void startActionAnim(WeaponActionAnim anim, float durationS) {
		this.actionAnim = anim == null ? WeaponActionAnim.IDLE : anim;
		this.actionAnimTimeS = 0.0f;
		this.actionAnimDurationS = Math.max(0.05f, durationS);
		this.foleyMagReleaseFired = false;
		this.foleyMagOutFired = false;
		this.foleyMagInFired = false;
		this.foleyMagSeatFired = false;
		this.foleyBoltBackFired = false;
		this.foleyBoltForwardFired = false;
		this.foleyBoltRackFired = false;
		this.graphEvaluatedThisAction = false;
		this.foleySelectorFired = false;
		this.foleyTacticalFired = false;
		if (this.actionAnim == WeaponActionAnim.FIRE_MODE_SWITCH) {
			this.foleySelectorFired = true;
			enqueueFoleyCue(FOLEY_SELECTOR_CLICK, isCurrentWeaponM4());
		} else if (this.actionAnim == WeaponActionAnim.TACTICAL_TOGGLE) {
			this.foleyTacticalFired = true;
			enqueueFoleyCue(FOLEY_TACTICAL_SWITCH, isCurrentWeaponM4());
		}
		String clipName = mapActionToClipName(this.actionAnim);
		if (clipName != null) {
			if (this.actionAnim == WeaponActionAnim.EQUIP || this.actionAnim == WeaponActionAnim.DRAW_FIRST) {
				// Start draw immediately at stowed frame 0 (fadeInS=0) so rifle never blends from upright idle down then up.
				animGraph.triggerActionWithTargetDuration(clipName, 0.0f, this.actionAnimDurationS);
			} else if (this.actionAnim == WeaponActionAnim.PUT_AWAY) {
				animGraph.triggerActionWithTargetDuration(clipName, 0.04f, this.actionAnimDurationS);
			} else if (isReloadAction(this.actionAnim)) {
				animGraph.triggerActionWithTargetDuration(clipName, WeaponAnimationGraph.DEFAULT_CROSSFADE_S, this.actionAnimDurationS);
			} else {
				float fade = this.actionAnim == WeaponActionAnim.MELEE_BASH
					? 0.06f
					: WeaponAnimationGraph.DEFAULT_CROSSFADE_S;
				animGraph.triggerAction(clipName, fade, 1.0f);
			}
		} else if (this.actionAnim == WeaponActionAnim.IDLE) {
			animGraph.cancelAction(0.08f);
		}
	}

	private static String mapActionToClipName(WeaponActionAnim anim) {
		if (anim == null) {
			return null;
		}
		return switch (anim) {
			case EQUIP -> "draw";
			case DRAW_FIRST -> "draw_first";
			case PUT_AWAY -> "put_away";
			case BOLT_CYCLE -> "bolt_cycle";
			case RELOAD_TACTICAL -> "reload_tactical";
			case RELOAD_DRY -> "reload_empty";
			case RELOAD_START -> "reload_start";
			case RELOAD_EMPTY_START -> "reload_empty_start";
			case RELOAD_LOOP -> "reload_loop";
			case RELOAD_END -> "reload_end";
			case RELOAD_CANCEL -> "reload_cancel";
			case MAG_CHECK -> "mag_check";
			case INSPECT -> "inspect";
			case INSPECT_EMPTY -> "inspect_empty";
			case FIRE_MODE_SWITCH -> "fire_mode_switch";
			case TACTICAL_TOGGLE -> "tactical_toggle";
			case MELEE_BASH -> "melee_bash";
			case ATTACH_SWAP -> "attach_swap";
			case ROLL_TUCK -> "roll_tuck";
			case IDLE, FIRE -> null;
		};
	}

	public synchronized List<WeaponFoleyCue> drainPendingFoleyCues() {
		if (pendingFoleyCues.isEmpty()) {
			return List.of();
		}
		List<WeaponFoleyCue> drained = List.copyOf(pendingFoleyCues);
		pendingFoleyCues.clear();
		return drained;
	}

	public synchronized String consumePendingRejectToast() {
		String msg = this.pendingRejectToast;
		this.pendingRejectToast = null;
		return msg;
	}

	private void clearActionAnimInternal() {
		this.actionAnim = WeaponActionAnim.IDLE;
		this.actionAnimTimeS = 0.0f;
		this.actionAnimDurationS = 0.0f;
		this.foleyMagReleaseFired = false;
		this.foleyMagOutFired = false;
		this.foleyMagInFired = false;
		this.foleyMagSeatFired = false;
		this.foleyBoltBackFired = false;
		this.foleyBoltForwardFired = false;
		this.foleyBoltRackFired = false;
		this.graphEvaluatedThisAction = false;
	}

	private void emitReloadFoleyForCurrentPhase() {
		// Skip procedural fallback once 1P WeaponAnimationGraph is actively stepping keyframed sound_effects beats.
		if (graphEvaluatedThisAction) {
			return;
		}
		if (actionAnim == WeaponActionAnim.BOLT_CYCLE) {
			float dur = Math.max(0.05f, actionAnimDurationS);
			float t = Math.clamp(actionAnimTimeS / dur, 0.0f, 1.0f);
			if (!foleyBoltBackFired && t >= 0.30f) {
				foleyBoltBackFired = true;
				pendingBoltCasingEject = true;
				pendingSpentBoltCasing = false;
				enqueueFoleyCue(FOLEY_BOLT_BACK, false);
			}
			if (!foleyBoltForwardFired && t >= 0.64f) {
				foleyBoltForwardFired = true;
				enqueueFoleyCue(FOLEY_BOLT_CLOSE, false);
			}
			return;
		}
		if (actionAnim != WeaponActionAnim.RELOAD_TACTICAL && actionAnim != WeaponActionAnim.RELOAD_DRY) {
			return;
		}
		boolean dry = actionAnim == WeaponActionAnim.RELOAD_DRY;
		float dur = Math.max(0.05f, actionAnimDurationS);
		float t = Math.clamp(actionAnimTimeS / dur, 0.0f, 1.0f);
		float magEnd = dry ? RELOAD_DRY_MAG_PHASE_END : RELOAD_TAC_MAG_PHASE_END;
		float uMag = Math.clamp(t / magEnd, 0.0f, 1.0f);
		boolean isM4 = isCurrentWeaponM4();
		if (!foleyMagOutFired && uMag >= 0.16f) {
			foleyMagOutFired = true;
			enqueueFoleyCue(FOLEY_MAG_OUT, isM4);
		}
		if (!foleyMagInFired && uMag >= 0.74f) {
			foleyMagInFired = true;
			enqueueFoleyCue(FOLEY_MAG_IN, isM4);
		}
		if (dry && !foleyBoltRackFired && t > magEnd) {
			float uBolt = Math.clamp((t - magEnd) / (1.0f - magEnd), 0.0f, 1.0f);
			if (uBolt >= 0.32f) {
				foleyBoltRackFired = true;
				if (WeaponAssetRegistry.isBoltActionId(heldWeaponId)) {
					if (pendingSpentBoltCasing) {
						pendingBoltCasingEject = true;
						pendingSpentBoltCasing = false;
					}
					enqueueFoleyCue(FOLEY_BOLT_BACK, false);
				} else if (WeaponAssetRegistry.isPistolId(heldWeaponId)) {
					enqueueFoleyCue(FOLEY_PISTOL_SLIDE_RELEASE, false);
				} else {
					enqueueFoleyCue(isM4 ? FOLEY_M4_BOLT_RELEASE : FOLEY_AK_BOLT_RACK, isM4);
				}
			}
		}
	}

	public synchronized boolean consumePendingBoltCasingEject() {
		if (!pendingBoltCasingEject) {
			return false;
		}
		pendingBoltCasingEject = false;
		return true;
	}

	private void enqueueFoleyCue(int kind, boolean isM4) {
		while (pendingFoleyCues.size() >= 16) {
			pendingFoleyCues.pollFirst();
		}
		pendingFoleyCues.addLast(new WeaponFoleyCue(kind, isM4, WeaponAssetRegistry.weaponKindWire(heldWeaponId)));
	}

	private boolean isCurrentWeaponM4() {
		return WeaponAssetRegistry.ID_M4A1_BLOCK2.equals(heldWeaponId);
	}

	private boolean isCurrentMuzzleSuppressed() {
		String muz = activeAttachments[AttachSlotKind.MUZZLE.index()];
		return muz != null && (muz.contains("suppressor") || muz.contains("supp") || muz.contains("rc2"));
	}

	public synchronized boolean triggerMagCheck(long nowMs) {
		if (!isHoldingFirearm() || isReloading() || isCustomizeMode() || pendingHotbarSlot >= 0
			|| physics.isRolling() || drawLockoutS > 0.0f
			|| actionAnim == WeaponActionAnim.MAG_CHECK || actionAnim == WeaponActionAnim.MELEE_BASH) {
			return false;
		}
		startActionAnim(WeaponActionAnim.MAG_CHECK, 1.55f);
		String estimate = WeaponAssetRegistry.magCheckEstimateRu(magCount, magCap);
		String modeLabel = fireMode == FireMode.AUTO ? "АВТО" : "ОДИН.";
		showToast("Магазин: " + estimate + "  •  " + modeLabel, 0xFF6BBF73, nowMs);
		return true;
	}

	/**
	 * Clears transient held inputs (ADS, hold-breath, sprint, cover mount) when a GUI screen opens
	 * while letting active reloads, draws, mag checks, and gear actions continue uninterrupted.
	 */
	public synchronized void releaseTransientInputsForOpenScreen() {
		this.adsActive = false;
		this.holdBreathActive = false;
		this.sprintActive = false;
		this.tacSprintActive = false;
		this.localMounted = false;
	}

	public synchronized void showToast(String text, int accentArgb, long nowMs) {
		if (text == null || text.isBlank()) {
			return;
		}
		this.activeToast = new DiegeticToast(text, accentArgb, nowMs + TOAST_DURATION_MS);
	}

	public synchronized Optional<DiegeticToast> activeToast(long nowMs) {
		if (activeToast == null || nowMs >= activeToast.expiresAtMs()) {
			activeToast = null;
			return Optional.empty();
		}
		return Optional.of(activeToast);
	}

	public synchronized boolean isCustomizeMode() {
		return customizeMode;
	}

	public synchronized void setCustomizeMode(boolean enabled, int weaponSlot) {
		this.customizeMode = enabled;
		this.customizeWeaponSlot = enabled ? weaponSlot : -1;
		this.customizeGazeX = 0.0f;
		this.customizeGazeY = 0.0f;
		this.pendingCustomizeScrollDelta = 0;
		if (enabled) {
			this.adsActive = false;
			this.holdBreathActive = false;
		}
	}

	public synchronized void addCustomizeLookDelta(float dYawDeg, float dPitchDeg) {
		if (!customizeMode) {
			return;
		}
		if (Float.isFinite(dYawDeg)) {
			this.customizeGazeX = Math.clamp(this.customizeGazeX + dYawDeg * 0.022f, -1.0f, 1.0f);
		}
		if (Float.isFinite(dPitchDeg)) {
			this.customizeGazeY = Math.clamp(this.customizeGazeY + dPitchDeg * 0.022f, -1.0f, 1.0f);
		}
	}

	public synchronized float customizeGazeX() {
		return customizeGazeX;
	}

	public synchronized float customizeGazeY() {
		return customizeGazeY;
	}

	public synchronized void queueCustomizeScrollDelta(int delta) {
		if (customizeMode && delta != 0) {
			this.pendingCustomizeScrollDelta += delta > 0 ? 1 : -1;
		}
	}

	public synchronized int consumeCustomizeScrollDelta() {
		int d = this.pendingCustomizeScrollDelta;
		this.pendingCustomizeScrollDelta = 0;
		return d;
	}

	public static float customizeGazeScreenX(int screenW, float gazeX) {
		return screenW * (0.5f + Math.clamp(gazeX, -1.0f, 1.0f) * 0.36f);
	}

	public static float customizeGazeScreenY(int screenH, float gazeY) {
		return screenH * (0.5f + Math.clamp(gazeY, -1.0f, 1.0f) * 0.34f);
	}

	public synchronized int customizeWeaponSlot() {
		return customizeWeaponSlot;
	}

	public synchronized AttachSlotKind selectedSlotKind() {
		return selectedSlotKind;
	}

	public synchronized void setSelectedSlotKind(AttachSlotKind slot) {
		if (slot != null) {
			this.selectedSlotKind = slot;
		}
	}

	public synchronized void cycleSelectedSlot(int delta) {
		int n = AttachSlotKind.ALL.length;
		int idx = Math.floorMod(selectedSlotKind.index() + delta, n);
		selectedSlotKind = AttachSlotKind.ALL[idx];
	}

	public synchronized void updateSlotAnchor(AttachSlotKind slot, float screenX, float screenY, boolean visible) {
		if (slot != null) {
			slotAnchors.put(slot, new ProjectedSlotAnchor(slot, screenX, screenY, visible));
		}
	}

	public synchronized Optional<ProjectedSlotAnchor> slotAnchor(AttachSlotKind slot) {
		return slot == null ? Optional.empty() : Optional.ofNullable(slotAnchors.get(slot));
	}

	public synchronized Map<AttachSlotKind, ProjectedSlotAnchor> slotAnchors() {
		return Collections.unmodifiableMap(new EnumMap<>(slotAnchors));
	}

	public synchronized void updateProjectedOcularLens(
		float screenU,
		float screenV,
		float radiusNormY,
		boolean visible
	) {
		if (!visible
			|| !Float.isFinite(screenU)
			|| !Float.isFinite(screenV)
			|| !Float.isFinite(radiusNormY)
			|| radiusNormY <= 0.01f) {
			clearProjectedOcularLens();
			return;
		}
		this.lensScreenU = Math.clamp(screenU, 0.05f, 0.95f);
		this.lensScreenV = Math.clamp(screenV, 0.05f, 0.95f);
		this.lensScreenRadiusY = Math.clamp(radiusNormY, 0.04f, 0.45f);
		this.lensProjectedVisible = true;
	}

	public synchronized void clearProjectedOcularLens() {
		this.lensScreenU = 0.5f;
		this.lensScreenV = 0.5f;
		this.lensScreenRadiusY = 0.0f;
		this.lensProjectedVisible = false;
	}

	public synchronized float lensScreenU() {
		return lensScreenU;
	}

	public synchronized float lensScreenV() {
		return lensScreenV;
	}

	public synchronized float lensScreenRadiusY() {
		return lensScreenRadiusY;
	}

	public synchronized boolean isLensProjectedVisible() {
		return lensProjectedVisible;
	}

	/**
	 * Picks the nearest visible 3D slot bone within {@code maxRadiusPx} of screen coordinates {@code (x, y)}.
	 */
	public synchronized Optional<AttachSlotKind> pickNearestSlotAtScreen(float x, float y, float maxRadiusPx) {
		float bestSq = maxRadiusPx * maxRadiusPx;
		AttachSlotKind best = null;
		for (ProjectedSlotAnchor a : slotAnchors.values()) {
			if (!a.visible()) {
				continue;
			}
			float dx = a.screenX() - x;
			float dy = a.screenY() - y;
			float d2 = dx * dx + dy * dy;
			if (d2 <= bestSq) {
				bestSq = d2;
				best = a.slot();
			}
		}
		return Optional.ofNullable(best);
	}

	public synchronized float customizeProgress01() {
		return customizeProgress01;
	}

	public synchronized float attachSwapAnimS() {
		return attachSwapAnimS;
	}

	public synchronized AttachSlotKind lastSwappedSlot() {
		return lastSwappedSlot;
	}

	public synchronized boolean isInfantryNvgActive() {
		return infantryNvgActive;
	}

	public synchronized boolean canUseInfantryNvg() {
		// Extension hook for future NVG helmet / goggle equipment milestone.
		return true;
	}

	public synchronized boolean toggleInfantryNvg(long nowMs) {
		if (!canUseInfantryNvg()) {
			return false;
		}
		this.infantryNvgActive = !this.infantryNvgActive;
		showToast(this.infantryNvgActive ? "ПНВ: ВКЛ" : "ПНВ: ВЫКЛ", 0xFF54F278, nowMs);
		return this.infantryNvgActive;
	}

	public synchronized void setInfantryNvgActive(boolean active) {
		this.infantryNvgActive = active;
	}

	public synchronized int buildTacticalFlags() {
		int flags = tacticalMode.wireTag() & 0x07;
		if (infantryNvgActive) {
			flags |= TACTICAL_FLAG_INFANTRY_NVG;
		}
		return flags;
	}

	public synchronized boolean shouldSendObstructionSync(long nowMs) {
		int obsQ = Math.clamp(Math.round(obstruction01 * 255.0f), 0, 255);
		int adsQ = Math.clamp(Math.round(adsProgress01 * 255.0f), 0, 255);
		int tacF = buildTacticalFlags();
		boolean changed = Math.abs(obsQ - lastSyncedObstructionQ) >= 25
			|| Math.abs(adsQ - lastSyncedAdsQ) >= 25
			|| tacF != lastSyncedTacFlags;
		if (changed || (nowMs - lastObstructionSyncMs >= 100L && (obsQ != lastSyncedObstructionQ || adsQ != lastSyncedAdsQ))) {
			lastObstructionSyncMs = nowMs;
			lastSyncedObstructionQ = obsQ;
			lastSyncedAdsQ = adsQ;
			lastSyncedTacFlags = tacF;
			return true;
		}
		return false;
	}

	public synchronized PlayerStance getLocalStance() {
		return localStance;
	}

	public synchronized void setLocalStancePredicted(PlayerStance target, boolean fromSprint) {
		if (target == null || target == this.localStance) {
			return;
		}
		float dur = target == PlayerStance.PRONE
			? WeaponProceduralPhysics.PRONE_DROP_DURATION_S
			: (this.localStance == PlayerStance.PRONE ? WeaponProceduralPhysics.PRONE_RISE_DURATION_S : 0.22f);
		physics.beginStanceTransition(this.localStance, target, dur, fromSprint);
		this.localStance = target;
		if (target != PlayerStance.PRONE) {
			this.localCrawling = false;
		}
	}

	public synchronized boolean isLocalCrawling() {
		return localStance == PlayerStance.PRONE && localCrawling;
	}

	public synchronized void setLocalCrawling(boolean crawling) {
		this.localCrawling = crawling;
	}

	public synchronized boolean isLocalMounted() {
		return localMounted;
	}

	public synchronized void setLocalMounted(boolean mounted) {
		this.localMounted = mounted;
	}

	public synchronized Optional<RemoteStanceState> getRemoteStance(int entityId) {
		return Optional.ofNullable(remoteStances.get(entityId));
	}

	public synchronized PlayerStance getEffectiveStance(int entityId, int localEntityId) {
		if (localEntityId != Integer.MIN_VALUE && entityId == localEntityId) {
			return localStance;
		}
		RemoteStanceState rem = remoteStances.get(entityId);
		return rem != null ? rem.stance() : PlayerStance.STANDING;
	}

	public synchronized boolean isEntityCrawling(int entityId, int localEntityId) {
		if (localEntityId != Integer.MIN_VALUE && entityId == localEntityId) {
			return isLocalCrawling();
		}
		RemoteStanceState rem = remoteStances.get(entityId);
		return rem != null && rem.stance() == PlayerStance.PRONE && rem.crawling();
	}

	public synchronized Optional<PlayerWeaponVisualSync> getRemoteWeaponVisual(int entityId) {
		return Optional.ofNullable(remoteWeaponVisuals.get(entityId));
	}

	public synchronized Map<Integer, PlayerWeaponVisualSync> allRemoteWeaponVisuals() {
		return Collections.unmodifiableMap(new ConcurrentHashMap<>(remoteWeaponVisuals));
	}

	public synchronized Optional<PlayerWeaponVisualSync> getLocalWeaponVisual(int localEntityId) {
		if (heldWeaponId.isEmpty()) {
			return Optional.empty();
		}
		return Optional.of(new PlayerWeaponVisualSync(
			localEntityId,
			heldWeaponId,
			List.of(activeAttachments[0], activeAttachments[1], activeAttachments[2], activeAttachments[3], activeAttachments[4]),
			buildTacticalFlags(),
			Math.clamp(Math.round(obstruction01 * 255.0f), 0, 255),
			Math.clamp(Math.round(adsProgress01 * 255.0f), 0, 255),
			Math.clamp(Math.round(heat01 * 255.0f), 0, 255),
			boltLockedOpen
		));
	}

	public synchronized String heldWeaponId() {
		return heldWeaponId;
	}

	public synchronized boolean isHoldingFirearm() {
		return !heldWeaponId.isEmpty();
	}

	public synchronized List<String> equippedAttachments() {
		return List.of(activeAttachments[0], activeAttachments[1], activeAttachments[2], activeAttachments[3], activeAttachments[4]);
	}

	public synchronized String equippedAttachment(AttachSlotKind slot) {
		return slot == null ? "" : activeAttachments[slot.index()];
	}

	public synchronized int chamberAmmoId() {
		return chamberAmmoId;
	}

	public synchronized int magCountFor3DVisuals() {
		return magCount;
	}

	public synchronized int magCapFor3DVisuals() {
		return magCap;
	}

	public synchronized FireMode fireMode() {
		return fireMode;
	}

	public synchronized TacticalMode tacticalMode() {
		return tacticalMode;
	}

	public synchronized boolean isBoltLockedOpen() {
		return boltLockedOpen;
	}

	public synchronized boolean isEjectPortFlapOpen() {
		return ejectPortFlapOpen;
	}

	public synchronized float heat01() {
		return heat01;
	}

	private static boolean isReloadAction(WeaponActionAnim anim) {
		return anim == WeaponActionAnim.RELOAD_TACTICAL
			|| anim == WeaponActionAnim.RELOAD_DRY
			|| anim == WeaponActionAnim.RELOAD_START
			|| anim == WeaponActionAnim.RELOAD_EMPTY_START
			|| anim == WeaponActionAnim.RELOAD_LOOP
			|| anim == WeaponActionAnim.RELOAD_END
			|| anim == WeaponActionAnim.RELOAD_CANCEL;
	}

	public synchronized boolean isReloading() {
		return Sector0Messages.reloadStatePhase(reloadState) != Sector0Messages.RELOAD_PHASE_IDLE
			|| isReloadAction(actionAnim);
	}

	public synchronized boolean isAdsActive() {
		return adsActive;
	}

	public synchronized void setAdsActive(boolean active) {
		this.adsActive = active;
		if (!active) {
			this.holdBreathActive = false;
		}
	}

	public synchronized float adsProgress01() {
		return adsProgress01;
	}

	public synchronized boolean isBackupIronsActive() {
		return backupIronsActive;
	}

	public synchronized void toggleBackupIrons() {
		this.backupIronsActive = !this.backupIronsActive;
	}

	public synchronized boolean isHoldBreathActive() {
		return holdBreathActive;
	}

	public synchronized void setHoldBreathActive(boolean hold) {
		this.holdBreathActive = hold;
	}

	public synchronized boolean isSprintActive() {
		return sprintActive;
	}

	/**
	 * True only once sprint has fully ended AND both procedural {@code sprintBlend01} and the
	 * {@link WeaponAnimationGraph} have finished raising the barrel forward out of low-ready sprint.
	 */
	public synchronized boolean isSprintToFireReady() {
		return !sprintActive
			&& !tacSprintActive
			&& physics.sprintBlend01() <= 0.04f
			&& !animGraph.isSprintTransitionBlockingFire();
	}

	public synchronized float totalGearKg() {
		return totalGearKg;
	}

	/**
	 * Starts a unified 1P=3P unarmed punch: {@code hitLiving == true} plays the heavy impact-recoil hit strike
	 * with tactile camera jolt; {@code hitLiving == false} alternates crisp left/right air jabs.
	 * Returns {@code true} if a left-hand air jab was selected.
	 */
	public synchronized boolean triggerUnarmedPunch(boolean hitLiving) {
		if (hitLiving) {
			unarmedActionKind = Sector0Messages.BODY_ACTION_PUNCH_HIT;
			unarmedActionElapsedS = 0.0f;
			unarmedActionDurationS = 0.42f;
			flinchPitchDeg = Math.clamp(flinchPitchDeg - 1.1f, -6.0f, 6.0f);
			flinchRollDeg = Math.clamp(flinchRollDeg + 1.5f, -6.0f, 6.0f);
			return false;
		}
		boolean left = unarmedPunchLeftNext;
		unarmedPunchLeftNext = !unarmedPunchLeftNext;
		unarmedActionKind = left ? Sector0Messages.BODY_ACTION_PUNCH_AIR_L : Sector0Messages.BODY_ACTION_PUNCH_AIR_R;
		unarmedActionElapsedS = 0.0f;
		unarmedActionDurationS = 0.34f;
		return left;
	}

	public synchronized void triggerUnarmedMineStrike() {
		unarmedActionKind = Sector0Messages.BODY_ACTION_MINE_BLOCK;
		unarmedActionElapsedS = 0.0f;
		unarmedActionDurationS = 0.36f;
		lastUnarmedMineSyncMs = System.currentTimeMillis();
	}

	/**
	 * Sustains the rhythmic block-breaking loop while holding LMB on a block. Returns {@code true} when
	 * a fresh cycle begins and should be broadcast to remote 3P peers.
	 */
	public synchronized boolean sustainUnarmedBlockMining(long nowMs) {
		if (unarmedActionKind != Sector0Messages.BODY_ACTION_MINE_BLOCK || unarmedActionProgress01() >= 0.90f) {
			unarmedActionKind = Sector0Messages.BODY_ACTION_MINE_BLOCK;
			unarmedActionElapsedS = 0.0f;
			unarmedActionDurationS = 0.36f;
			if (nowMs - lastUnarmedMineSyncMs >= 260L) {
				lastUnarmedMineSyncMs = nowMs;
				return true;
			}
		}
		return false;
	}

	public synchronized int unarmedActionKind() {
		return unarmedActionKind;
	}

	public synchronized float unarmedActionProgress01() {
		if (unarmedActionKind == Sector0Messages.BODY_ACTION_NONE || unarmedActionDurationS <= 1e-4f) {
			return 0.0f;
		}
		return Math.clamp(unarmedActionElapsedS / unarmedActionDurationS, 0.0f, 1.0f);
	}

	public record FirstPersonMuzzleFlashSnapshot(
		float ageS,
		float durationS,
		int variant,
		float rollRad,
		boolean flipU,
		boolean flipV,
		boolean suppressed
	) {
	}

	public synchronized FirstPersonMuzzleFlashSnapshot sampleFirstPersonMuzzleFlash(long nowNs) {
		if (fpMuzzleFlashStartNs == 0L) {
			return null;
		}
		float durS = fpMuzzleFlashSuppressed ? 0.052f : 0.112f;
		float ageS = (nowNs - fpMuzzleFlashStartNs) * 1.0e-9f;
		if (!Float.isFinite(ageS) || ageS < 0.0f || ageS >= durS) {
			return null;
		}
		return new FirstPersonMuzzleFlashSnapshot(
			ageS, durS, fpMuzzleFlashVariant, fpMuzzleFlashRollRad,
			(fpMuzzleFlashFlipBits & 1) != 0, (fpMuzzleFlashFlipBits & 2) != 0,
			fpMuzzleFlashSuppressed
		);
	}

	public synchronized void recordLocalPredictedShotFlash(long nowMs) {
		pendingLocalPredictedFlashes = Math.min(8, pendingLocalPredictedFlashes + 1);
		lastLocalPredictedFlashMs = nowMs;
	}

	public synchronized boolean consumeLocalPredictedShotFlash(long nowMs) {
		if (pendingLocalPredictedFlashes <= 0) {
			return false;
		}
		if (nowMs - lastLocalPredictedFlashMs > 450L) {
			pendingLocalPredictedFlashes = 0;
			return false;
		}
		pendingLocalPredictedFlashes--;
		return true;
	}

	public synchronized void setSprintActive(boolean sprinting) {
		this.sprintActive = sprinting;
	}

	public synchronized float obstruction01() {
		return obstruction01;
	}

	public synchronized ObstructionPose obstructionPose() {
		return obstructionPose;
	}

	/**
	 * Updates wall-obstruction state for smooth straight-back visual retraction (never cancels ADS or blocks fire)
	 * and returns {@code true} on the initial rising edge into close contact ({@code > 0.55f}) for barrel-bump foley.
	 */
	public synchronized boolean updateWallObstruction(float newObstruction01, ObstructionPose newPose) {
		float clamped = Float.isFinite(newObstruction01) ? Math.clamp(newObstruction01, 0.0f, 1.0f) : 0.0f;
		this.obstruction01 = clamped;
		this.obstructionPose = newPose == null ? ObstructionPose.CLEAR : newPose;
		boolean deepContact = clamped > WeaponProceduralPhysics.OBSTRUCTION_FIRE_BLOCK_THRESHOLD;
		boolean bumpEdge = deepContact && !barrelBumpedThisContact;
		if (deepContact) {
			barrelBumpedThisContact = true;
		} else if (clamped < 0.30f) {
			barrelBumpedThisContact = false;
		}
		return bumpEdge;
	}

	public synchronized WeaponActionAnim actionAnim() {
		return actionAnim;
	}

	public synchronized float actionAnimTimeS() {
		return actionAnimTimeS;
	}

	public synchronized float actionAnimDurationS() {
		return actionAnimDurationS;
	}

	public synchronized float boltKickU() {
		return boltKickU;
	}

	public synchronized float triggerPull01() {
		return triggerPull01;
	}

	public synchronized void setLastMuzzleWorldTransform(double mx, double my, double mz, float fx, float fy, float fz) {
		if (Double.isFinite(mx) && Double.isFinite(my) && Double.isFinite(mz)
			&& Float.isFinite(fx) && Float.isFinite(fy) && Float.isFinite(fz)) {
			lastMuzzleWorldPos[0] = mx;
			lastMuzzleWorldPos[1] = my;
			lastMuzzleWorldPos[2] = mz;
			lastMuzzleForwardDir[0] = fx;
			lastMuzzleForwardDir[1] = fy;
			lastMuzzleForwardDir[2] = fz;
			hasLastMuzzleTransform = true;
		}
	}

	public synchronized boolean hasLastMuzzleTransform() {
		return hasLastMuzzleTransform;
	}

	public synchronized double[] lastMuzzleWorldPos() {
		return lastMuzzleWorldPos.clone();
	}

	public synchronized float[] lastMuzzleForwardDir() {
		return lastMuzzleForwardDir.clone();
	}

	public synchronized void setLastEjectPortWorldPos(double ex, double ey, double ez) {
		if (Double.isFinite(ex) && Double.isFinite(ey) && Double.isFinite(ez)) {
			lastEjectPortWorldPos[0] = ex;
			lastEjectPortWorldPos[1] = ey;
			lastEjectPortWorldPos[2] = ez;
			hasLastEjectPortPos = true;
		}
	}

	public synchronized boolean hasLastEjectPortPos() {
		return hasLastEjectPortPos;
	}

	public synchronized double[] lastEjectPortWorldPos() {
		return lastEjectPortWorldPos.clone();
	}

	public synchronized Optional<WeaponStateSync> latestWeaponState() {
		return Optional.ofNullable(latestWeaponState);
	}

	public synchronized Optional<MagPackSessionSync> latestMagPackSync() {
		return Optional.ofNullable(latestMagPackSync);
	}

	public synchronized Optional<WeaponHitFeedback> latestHitFeedback() {
		return Optional.ofNullable(latestHitFeedback);
	}

	/**
	 * Pure inventory-honest attachment slot resolver: returns {@code [∅ Снять]} plus the currently
	 * equipped attachment (if any) and every compatible attachment physically owned in {@code inventory}.
	 * Zero attachments are ever conjured out of thin air.
	 */
	public static List<SlotOption> resolveCompatibleSlotOptions(
		WeaponCatalog catalog,
		String weaponId,
		AttachSlotKind slotKind,
		String currentlyEquippedId,
		List<InventoryItemRef> inventory
	) {
		List<SlotOption> options = new ArrayList<>();
		boolean hasEquipped = currentlyEquippedId != null && !currentlyEquippedId.isEmpty();
		options.add(new SlotOption(-1, null, !hasEquipped, 0));
		if (hasEquipped) {
			options.add(new SlotOption(-2, currentlyEquippedId, true, 0));
		}
		if (catalog != null && weaponId != null && slotKind != null && inventory != null) {
			for (InventoryItemRef ref : inventory) {
				if (ref == null || ref.invSlot() < 0 || ref.itemId() == null) {
					continue;
				}
				if (!catalog.isAttachmentCompatible(weaponId, slotKind, ref.itemId())) {
					continue;
				}
				AttachmentDef def = catalog.attachment(ref.itemId()).orElse(null);
				if (def == null) {
					continue;
				}
				options.add(new SlotOption(ref.invSlot(), ref.itemId(), false, ref.magCount()));
			}
		}
		return Collections.unmodifiableList(options);
	}

	/**
	 * Computes the next {@code targetInvSlot} ({@code -1} for detach, {@code >= 0} for inventory slot)
	 * when cycling {@code stepDir} ({@code +1} for {@code F}, {@code -1} for {@code Shift+F}).
	 * Returns {@link Optional#empty()} if no swap target exists (only current empty slot).
	 */
	public static Optional<SlotOption> resolveNextSwapOption(List<SlotOption> options, int stepDir) {
		if (options == null || options.size() <= 1) {
			return Optional.empty();
		}
		int curIdx = 0;
		for (int i = 0; i < options.size(); i++) {
			if (options.get(i).equipped()) {
				curIdx = i;
				break;
			}
		}
		int step = stepDir >= 0 ? 1 : -1;
		int nextIdx = Math.floorMod(curIdx + step, options.size());
		if (nextIdx == curIdx) {
			return Optional.empty();
		}
		return Optional.of(options.get(nextIdx));
	}

	/**
	 * Determines whether a fire request may be emitted given stance/crawling, dive lockout, reload, and customize state.
	 * Wall proximity retracts the weapon straight back along the bore axis without blocking firing.
	 */
	public static boolean canEmitWeaponFireRequest(
		boolean holdingFirearm,
		boolean customizeMode,
		boolean reloading,
		float obstruction01,
		boolean stanceCanFire
	) {
		return holdingFirearm && !customizeMode && !reloading && stanceCanFire;
	}

	// --- Block 2: Timed put_away/draw/draw_first hotbar queue, inspect, melee bash, tac-sprint, camera bone & flinch ---

	public synchronized boolean requestHotbarSwitch(
		int currentSlot,
		int targetSlot,
		boolean holdingWeapon,
		boolean blockedByScreenOrGrenade
	) {
		if (targetSlot < 0 || targetSlot > 8) {
			return false;
		}
		if (blockedByScreenOrGrenade) {
			cancelPendingHotbarSwitch();
			return false;
		}
		if (targetSlot == currentSlot) {
			if (pendingHotbarSlot >= 0) {
				cancelPendingHotbarSwitch();
				return true;
			}
			return false;
		}
		if (!holdingWeapon) {
			cancelPendingHotbarSwitch();
			return false;
		}
		boolean alreadyHolstering = pendingHotbarSlot >= 0 && actionAnim == WeaponActionAnim.PUT_AWAY;
		pendingHotbarSlot = targetSlot;
		if (!alreadyHolstering) {
			hotbarPutAwayRemainingS = PUT_AWAY_DURATION_S;
			pendingBoltCycleDelayS = 0.0f;
			adsActive = false;
			holdBreathActive = false;
			customizeMode = false;
			startActionAnim(WeaponActionAnim.PUT_AWAY, PUT_AWAY_DURATION_S);
			pendingHolsterPacket = true;
		}
		return true;
	}

	public synchronized boolean requestHotbarSwitch(int targetSlot, boolean holdingWeapon, boolean blockedByScreenOrGrenade) {
		return requestHotbarSwitch(lastHeldSlotIndex, targetSlot, holdingWeapon, blockedByScreenOrGrenade);
	}

	public synchronized void cancelPendingHotbarSwitch() {
		pendingHotbarSlot = -1;
		hotbarPutAwayRemainingS = 0.0f;
		if (actionAnim == WeaponActionAnim.PUT_AWAY) {
			clearActionAnimInternal();
			animGraph.cancelAction(0.08f);
		}
	}

	public synchronized int pendingHotbarSlot() {
		return pendingHotbarSlot;
	}

	public synchronized int tickHotbarQueue(float dtS) {
		if (pendingHotbarSlot < 0) {
			return -1;
		}
		float dt = Float.isFinite(dtS) ? Math.max(0.0f, dtS) : 0.0f;
		hotbarPutAwayRemainingS -= dt;
		if (hotbarPutAwayRemainingS <= 0.0f) {
			int ready = pendingHotbarSlot;
			pendingHotbarSlot = -1;
			hotbarPutAwayRemainingS = 0.0f;
			// Keep PUT_AWAY clamped on its stowed pose until setSelectedSlot -> syncHeldItemFromPlayer swaps directly into DRAW/empty!
			return ready;
		}
		return -1;
	}

	public boolean hasPlayedDrawFirst(long weaponNonce) {
		return weaponNonce != 0L && drawnWeaponNonces.contains(weaponNonce);
	}

	public void markDrawFirstPlayed(long weaponNonce) {
		if (weaponNonce != 0L) {
			drawnWeaponNonces.add(weaponNonce);
		}
	}

	public synchronized boolean consumePendingHolsterPacket() {
		boolean v = pendingHolsterPacket;
		pendingHolsterPacket = false;
		return v;
	}

	public synchronized boolean consumePendingDrawPacket() {
		boolean v = pendingDrawPacket;
		pendingDrawPacket = false;
		return v;
	}

	public synchronized boolean isDrawOrPutAwayLocked() {
		return drawLockoutS > 0.0f || pendingHotbarSlot >= 0 || actionAnim == WeaponActionAnim.PUT_AWAY
			|| actionAnim == WeaponActionAnim.MELEE_BASH || actionAnim == WeaponActionAnim.BOLT_CYCLE;
	}

	public synchronized boolean isTacSprinting() {
		return tacSprintActive && sprintActive;
	}

	public synchronized void setTacSprinting(boolean active) {
		if (active && tacSprintElapsedS < TAC_SPRINT_MAX_DURATION_S - 0.15f) {
			this.tacSprintActive = true;
		} else if (!active) {
			this.tacSprintActive = false;
		}
	}

	public synchronized float tacSprintBlend01() {
		return tacSprintBlend01;
	}

	public synchronized boolean triggerInspect(long nowMs) {
		if (!isHoldingFirearm() || isReloading() || isCustomizeMode() || pendingHotbarSlot >= 0) {
			return false;
		}
		boolean empty = !hasRoundToFire();
		startActionAnim(empty ? WeaponActionAnim.INSPECT_EMPTY : WeaponActionAnim.INSPECT, empty ? 2.20f : 2.40f);
		return true;
	}

	public synchronized void cancelInspectIfActive() {
		if (actionAnim == WeaponActionAnim.INSPECT || actionAnim == WeaponActionAnim.INSPECT_EMPTY) {
			clearActionAnimInternal();
			animGraph.cancelAction(0.08f);
		}
	}

	public synchronized boolean triggerMeleeBash(long nowMs) {
		if (!isHoldingFirearm() || meleeCooldownS > 0.0f || isCustomizeMode() || pendingHotbarSlot >= 0
			|| physics.isRolling() || drawLockoutS > 0.0f) {
			return false;
		}
		meleeCooldownS = MELEE_BASH_DURATION_S;
		pendingBoltCycleDelayS = 0.0f;
		adsActive = false;
		holdBreathActive = false;
		reloadState = 0;
		reloadRemainingMs = 0;
		startActionAnim(WeaponActionAnim.MELEE_BASH, MELEE_BASH_DURATION_S);
		return true;
	}

	public synchronized void triggerRollTuck() {
		triggerRollTuck(false);
	}

	public synchronized void triggerRollTuck(boolean prone) {
		reloadState = 0;
		reloadRemainingMs = 0;
		pendingBoltCycleDelayS = 0.0f;
		if (isHoldingFirearm()) {
			startActionAnim(
				WeaponActionAnim.ROLL_TUCK,
				prone ? WeaponProceduralPhysics.PRONE_ROLL_FIRE_READY_S : WeaponProceduralPhysics.ROLL_DURATION_S
			);
		}
	}

	public synchronized void applyCombatFlinch(PlayerCombatFlinch flinch) {
		applyCombatFlinch(flinch, Float.NaN);
	}

	public synchronized void applyCombatFlinch(PlayerCombatFlinch flinch, float playerYawDeg) {
		if (flinch == null) {
			return;
		}
		float strength = Float.isFinite(flinch.strength01()) ? Math.clamp(flinch.strength01(), 0.0f, 1.5f) : 0.7f;
		float[] dir = flinch.dir();
		float dx = (dir != null && dir.length >= 3 && Float.isFinite(dir[0])) ? dir[0] : 0.0f;
		float dz = (dir != null && dir.length >= 3 && Float.isFinite(dir[2])) ? dir[2] : -1.0f;
		float localRight;
		float localFwd;
		if (Float.isFinite(playerYawDeg)) {
			double yawRad = Math.toRadians(playerYawDeg);
			// Minecraft player forward = (-sin(yaw), cos(yaw)), right = (-cos(yaw), -sin(yaw)).
			float fwdX = (float) -Math.sin(yawRad);
			float fwdZ = (float) Math.cos(yawRad);
			float rightX = (float) -Math.cos(yawRad);
			float rightZ = (float) -Math.sin(yawRad);
			localRight = dx * rightX + dz * rightZ;
			localFwd = dx * fwdX + dz * fwdZ;
		} else {
			localRight = dx;
			localFwd = dz;
		}
		if (flinch.cancelAds()) {
			adsActive = false;
			holdBreathActive = false;
			adsProgress01 = Math.min(adsProgress01, 0.25f);
		}
		float sideSign = Math.abs(localRight) > 0.08f ? Math.signum(localRight) : (localFwd >= 0.0f ? 1.0f : -1.0f);
		flinchPitchDeg = Math.clamp(flinchPitchDeg - 7.5f * strength, -14.0f, 14.0f);
		flinchYawDeg = Math.clamp(flinchYawDeg + sideSign * 5.2f * strength, -12.0f, 12.0f);
		flinchRollDeg = Math.clamp(flinchRollDeg + sideSign * 6.5f * strength, -14.0f, 14.0f);
	}

	private long lastCameraBoneUpdateNs;

	public synchronized void updateCameraBoneFromGraph(WeaponAnimationGraph.EvaluatedPose pose) {
		long nowNs = System.nanoTime();
		float dtS = (lastCameraBoneUpdateNs == 0L || (nowNs - lastCameraBoneUpdateNs) > 150_000_000L)
			? (1.0f / 60.0f)
			: Math.clamp((nowNs - lastCameraBoneUpdateNs) * 1.0e-9f, 0.0005f, 0.05f);
		lastCameraBoneUpdateNs = nowNs;
		if (pose == null) {
			float decay = (float) Math.exp(-dtS * 13.4f);
			cameraBonePitchDeg *= decay;
			cameraBoneYawDeg *= decay;
			cameraBoneRollDeg *= decay;
			cameraBoneOffsetXM *= decay;
			cameraBoneOffsetYM *= decay;
			cameraBoneOffsetZM *= decay;
			return;
		}
		// Suppress abrupt camera-bone jolts during EQUIP / DRAW_FIRST / PUT_AWAY so drawing & holstering never jerks the view;
		// dt-independent low-pass filter remaining actions smoothly so camera motion behaves identically at 60/144/240 Hz.
		boolean suppressCamBone = actionAnim == WeaponActionAnim.PUT_AWAY
			|| actionAnim == WeaponActionAnim.EQUIP
			|| actionAnim == WeaponActionAnim.DRAW_FIRST;
		float camScale = suppressCamBone
			? 0.0f
			: (animGraph.isActionActive() ? 0.65f : (physics.timeSinceLastShotS() < 0.16f ? 0.30f : 0.16f));
		float alpha = 1.0f - (float) Math.exp(-dtS * 16.0f);
		cameraBonePitchDeg += (pose.cameraPitchDeg() * camScale - cameraBonePitchDeg) * alpha;
		cameraBoneYawDeg += (pose.cameraYawDeg() * camScale - cameraBoneYawDeg) * alpha;
		cameraBoneRollDeg += (pose.cameraRollDeg() * camScale - cameraBoneRollDeg) * alpha;
		cameraBoneOffsetXM += (pose.cameraOffsetXM() * camScale - cameraBoneOffsetXM) * alpha;
		cameraBoneOffsetYM += (pose.cameraOffsetYM() * camScale - cameraBoneOffsetYM) * alpha;
		cameraBoneOffsetZM += (pose.cameraOffsetZM() * camScale - cameraBoneOffsetZM) * alpha;
		if (animGraph.isActionActive()) {
			graphEvaluatedThisAction = true;
		}
		boolean isM4 = isCurrentWeaponM4();
		for (String eff : pose.triggeredSoundEffects()) {
			enqueueGraphSoundCue(eff, isM4);
		}
	}

	private void enqueueGraphSoundCue(String effectId, boolean isM4) {
		if (effectId == null || effectId.isEmpty()) {
			return;
		}
		// Route profile-configured Tarkov foley variants first (covers all 4 legacy rifles + 9 s0_* models,
		// including shell_in and s0_rift pump cues rift_a / rift_b on fire clips) without duplicating fallback cues.
		Optional<WeaponFoleyBank.SelectedTake> profileTake =
			WeaponFoleyBank.shared().selectNext(0, heldWeaponId, effectId);
		if (profileTake.isPresent()) {
			if ("bolt_back".equals(effectId)
				&& WeaponAssetRegistry.isBoltActionId(heldWeaponId)
				&& (actionAnim == WeaponActionAnim.BOLT_CYCLE
					|| (actionAnim == WeaponActionAnim.RELOAD_DRY && pendingSpentBoltCasing))) {
				pendingBoltCasingEject = true;
				pendingSpentBoltCasing = false;
			}
			int wk = WeaponAssetRegistry.weaponKindWire(heldWeaponId);
			pendingFoleyCues.addLast(new WeaponFoleyCue(FOLEY_CUSTOM_PROFILE, isM4, wk, profileTake.get().soundEvent()));
			return;
		}
		switch (effectId) {
			case "mag_release" -> {
				if (!foleyMagReleaseFired) {
					foleyMagReleaseFired = true;
					enqueueFoleyCue(FOLEY_SELECTOR_CLICK, isM4);
				}
			}
			case "mag_out" -> {
				if (!foleyMagOutFired) {
					foleyMagOutFired = true;
					enqueueFoleyCue(FOLEY_MAG_OUT, isM4);
				}
			}
			case "mag_in" -> {
				if (!foleyMagInFired) {
					foleyMagInFired = true;
					enqueueFoleyCue(FOLEY_MAG_IN, isM4);
				}
			}
			case "mag_seat", "mag_slap" -> {
				if (!foleyMagSeatFired) {
					foleyMagSeatFired = true;
					enqueueFoleyCue(FOLEY_MAG_SEAT, isM4);
				}
			}
			case "bolt_back", "draw_rack" -> {
				if (!foleyBoltBackFired) {
					foleyBoltBackFired = true;
					if (WeaponAssetRegistry.isBoltActionId(heldWeaponId)
						&& (actionAnim == WeaponActionAnim.BOLT_CYCLE
							|| (actionAnim == WeaponActionAnim.RELOAD_DRY && pendingSpentBoltCasing))) {
						pendingBoltCasingEject = true;
						pendingSpentBoltCasing = false;
					}
					if (WeaponAssetRegistry.isBoltActionId(heldWeaponId)) {
						enqueueFoleyCue(FOLEY_BOLT_BACK, false);
					} else {
						enqueueFoleyCue(isM4 ? FOLEY_M4_BOLT_RELEASE : FOLEY_AK_BOLT_RACK, isM4);
					}
				}
			}
			case "bolt_forward", "bolt_close" -> {
				if (!foleyBoltForwardFired) {
					foleyBoltForwardFired = true;
					enqueueFoleyCue(FOLEY_BOLT_CLOSE, isM4);
				}
			}
			case "bolt_release" -> {
				if (!foleyBoltRackFired) {
					foleyBoltRackFired = true;
					enqueueFoleyCue(FOLEY_M4_BOLT_RELEASE, isM4);
				}
			}
			case "pistol_slide_pull" -> {
				if (!foleyBoltBackFired) {
					foleyBoltBackFired = true;
					enqueueFoleyCue(FOLEY_PISTOL_SLIDE_PULL, false);
				}
			}
			case "pistol_slide_release" -> {
				if (!foleyBoltRackFired) {
					foleyBoltRackFired = true;
					enqueueFoleyCue(FOLEY_PISTOL_SLIDE_RELEASE, false);
				}
			}
			case "selector_click" -> {
				if (!foleySelectorFired) {
					foleySelectorFired = true;
					enqueueFoleyCue(FOLEY_SELECTOR_CLICK, isM4);
				}
			}
			case "tactical_click" -> {
				if (!foleyTacticalFired) {
					foleyTacticalFired = true;
					enqueueFoleyCue(FOLEY_TACTICAL_SWITCH, isM4);
				}
			}
			case "draw", "draw_rustle" ->
				enqueueFoleyCue(FOLEY_DRAW, isM4);
			case "put_away" ->
				enqueueFoleyCue(FOLEY_PUT_AWAY, isM4);
			case "inspect_tap" ->
				enqueueFoleyCue(FOLEY_TACTICAL_SWITCH, isM4);
			// bash_whoosh is handled directly by SFX_BARREL_BUMP on melee trigger (avoid duplicate switch click).
			default -> {}
		}
	}

	public synchronized float cameraBonePitchDeg() {
		return cameraBonePitchDeg;
	}

	public synchronized float cameraBoneYawDeg() {
		return cameraBoneYawDeg;
	}

	public synchronized float cameraBoneRollDeg() {
		return cameraBoneRollDeg;
	}

	public synchronized float cameraBoneOffsetXM() {
		return cameraBoneOffsetXM;
	}

	public synchronized float cameraBoneOffsetYM() {
		return cameraBoneOffsetYM;
	}

	public synchronized float cameraBoneOffsetZM() {
		return cameraBoneOffsetZM;
	}

	public synchronized float flinchPitchDeg() {
		return flinchPitchDeg;
	}

	public synchronized float flinchYawDeg() {
		return flinchYawDeg;
	}

	public synchronized float flinchRollDeg() {
		return flinchRollDeg;
	}

	public synchronized boolean shouldSendMovementSync(int movementFlags, long nowMs) {
		if (movementFlags != lastSentMovementFlags) {
			lastSentMovementFlags = movementFlags;
			lastMovementSyncMs = nowMs;
			return true;
		}
		if (movementFlags != 0 && (nowMs - lastMovementSyncMs) >= 200L) {
			lastMovementSyncMs = nowMs;
			return true;
		}
		return false;
	}

	public synchronized boolean pollLandingTransition(boolean onGround, float velYMps) {
		this.cachedOnGround = onGround;
		float safeVy = Float.isFinite(velYMps) ? velYMps : 0.0f;
		boolean landed = onGround && !wasGroundedForAnim;
		if (!onGround) {
			if (wasGroundedForAnim && safeVy > 0.15f) {
				animGraph.triggerAdditive("jump_start", 1.0f);
			}
			prevAirVelYMps = Math.min(prevAirVelYMps, safeVy);
		} else if (landed) {
			float impactVy = Math.min(safeVy, prevAirVelYMps);
			animGraph.triggerAdditive(impactVy < -6.5f ? "land_heavy" : "land_soft", 1.0f);
			prevAirVelYMps = 0.0f;
		} else {
			prevAirVelYMps = 0.0f;
		}
		wasGroundedForAnim = onGround;
		return landed;
	}

	/**
	 * Reconciles client diegetic dual stamina against authoritative {@code 0x38 PlayerStaminaSync}.
	 */
	public synchronized void onPlayerStaminaSync(PlayerStaminaSync sync) {
		if (sync == null) {
			return;
		}
		this.staminaCreativeExempt = (sync.flags() & Sector0Messages.STAMINA_FLAG_CREATIVE_EXEMPT) != 0;
		this.legExhausted = (sync.flags() & Sector0Messages.STAMINA_FLAG_LEG_EXHAUSTED) != 0;
		this.armExhausted = (sync.flags() & Sector0Messages.STAMINA_FLAG_ARM_EXHAUSTED) != 0;
		this.legStamina = (sync.legStaminaQ() / 255.0f) * 100.0f;
		this.armStamina = (sync.armStaminaQ() / 255.0f) * 100.0f;
		this.jumpFatigueStack = (sync.jumpFatigueQ() / 255.0f) * 3.0f;
		float serverJumpCd = sync.jumpCooldownMs() / 1000.0f;
		if (this.jumpCooldownS <= 0.01f || serverJumpCd > this.jumpCooldownS + 0.15f) {
			this.jumpCooldownS = serverJumpCd;
		}
		float serverRollCd = sync.rollCooldownMs() / 1000.0f;
		if (this.staminaRollCooldownS <= 0.01f || serverRollCd > this.staminaRollCooldownS + 0.15f) {
			this.staminaRollCooldownS = serverRollCd;
		}
		this.landingSlowRemainingS = sync.landingSlowMs() / 1000.0f;
		this.landingSlowMult = sync.landingSlowMultQ() / 255.0f;
		this.totalGearKg = sync.totalWeightKgQ() / 100.0f;
		if (this.staminaCreativeExempt) {
			this.legStamina = 100.0f;
			this.armStamina = 100.0f;
			this.jumpFatigueStack = 0.0f;
			this.jumpCooldownS = 0.0f;
			this.staminaRollCooldownS = 0.0f;
			this.landingSlowRemainingS = 0.0f;
			this.landingSlowMult = 1.0f;
			this.legExhausted = false;
			this.armExhausted = false;
		}
	}

	public synchronized void updatePhysioAndStaminaContext(
		boolean creativeOrSpectator,
		float weaponErgo,
		float effectivePain01,
		float leftArmHpRatio,
		float rightArmHpRatio,
		boolean leftArmFractured,
		boolean rightArmFractured,
		float hydration01,
		float energy01,
		boolean bleeding,
		float concussion01,
		float adrenaline01,
		float morphine01,
		boolean onGround
	) {
		this.staminaCreativeExempt = creativeOrSpectator;
		this.cachedWeaponErgo = Float.isFinite(weaponErgo) ? Math.clamp(weaponErgo, 0.0f, 100.0f) : 60.0f;
		this.cachedEffectivePain01 = Float.isFinite(effectivePain01) ? Math.clamp(effectivePain01, 0.0f, 1.0f) : 0.0f;
		this.cachedLeftArmHpRatio = Float.isFinite(leftArmHpRatio) ? Math.clamp(leftArmHpRatio, 0.0f, 1.0f) : 1.0f;
		this.cachedRightArmHpRatio = Float.isFinite(rightArmHpRatio) ? Math.clamp(rightArmHpRatio, 0.0f, 1.0f) : 1.0f;
		this.cachedLeftArmFractured = leftArmFractured;
		this.cachedRightArmFractured = rightArmFractured;
		boolean leftImp = leftArmFractured || this.cachedLeftArmHpRatio < 0.50f;
		boolean rightImp = rightArmFractured || this.cachedRightArmHpRatio < 0.50f;
		this.cachedArmInjuryDrainMult = (leftImp && rightImp) ? 2.2f : ((leftImp || rightImp) ? 1.6f : 1.0f);
		this.cachedHydration01 = Float.isFinite(hydration01) ? Math.clamp(hydration01, 0.0f, 1.0f) : 1.0f;
		this.cachedEnergy01 = Float.isFinite(energy01) ? Math.clamp(energy01, 0.0f, 1.0f) : 1.0f;
		this.cachedBleeding = bleeding;
		this.cachedConcussion01 = Float.isFinite(concussion01) ? Math.clamp(concussion01, 0.0f, 1.0f) : 0.0f;
		this.cachedAdrenaline01 = Float.isFinite(adrenaline01) ? Math.clamp(adrenaline01, 0.0f, 1.0f) : 0.0f;
		this.cachedMorphine01 = Float.isFinite(morphine01) ? Math.clamp(morphine01, 0.0f, 1.0f) : 0.0f;
		this.cachedOnGround = onGround;
		if (creativeOrSpectator) {
			this.legStamina = 100.0f;
			this.armStamina = 100.0f;
			this.jumpFatigueStack = 0.0f;
			this.jumpCooldownS = 0.0f;
			this.staminaRollCooldownS = 0.0f;
			this.landingSlowRemainingS = 0.0f;
			this.landingSlowMult = 1.0f;
			this.legExhausted = false;
			this.armExhausted = false;
		}
	}

	private void stepLocalStaminaPrediction(float dtS, float horizSpeedMps) {
		if (staminaCreativeExempt) {
			legStamina = 100.0f;
			armStamina = 100.0f;
			jumpFatigueStack = 0.0f;
			jumpCooldownS = 0.0f;
			staminaRollCooldownS = 0.0f;
			landingSlowRemainingS = 0.0f;
			landingSlowMult = 1.0f;
			legExhausted = false;
			armExhausted = false;
			return;
		}
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		jumpCooldownS = Math.max(0.0f, jumpCooldownS - dtS);
		staminaRollCooldownS = Math.max(0.0f, staminaRollCooldownS - dtS);
		if (cachedOnGround) {
			jumpFatigueStack = Math.max(0.0f, jumpFatigueStack - 0.42f * dtS);
			if (landingSlowRemainingS > 0.0f) {
				landingSlowRemainingS = Math.max(0.0f, landingSlowRemainingS - dtS);
				if (landingSlowRemainingS <= 0.0f) {
					landingSlowMult = 1.0f;
				}
			}
		}
		float encDrain = computeEncumbranceDrainMult(totalGearKg);
		float metabMin = Math.min(cachedEnergy01, cachedHydration01);
		float metabRegen = metabMin < 0.35f ? (0.55f + 0.45f * (metabMin / 0.35f)) : 1.0f;
		float regenMult = metabRegen * (cachedBleeding ? 0.72f : 1.0f) * (cachedAdrenaline01 > 0.01f ? 1.55f : 1.0f);

		boolean effTac = isTacSprinting() && canLocalTacSprint();
		boolean effSprint = (sprintActive || effTac) && !legExhausted;
		if (effTac) {
			legStamina = Math.clamp(legStamina - 8.0f * encDrain * dtS, 0.0f, 100.0f);
		} else if (effSprint) {
			legStamina = Math.clamp(legStamina - 3.75f * encDrain * dtS, 0.0f, 100.0f);
		} else if (cachedOnGround) {
			float baseRegen = horizSpeedMps > 0.35f
				? 8.0f
				: (localStance == PlayerStance.STANDING ? 16.0f : 21.0f);
			legStamina = Math.clamp(legStamina + baseRegen * regenMult * dtS, 0.0f, 100.0f);
		}

		boolean holdingAds = isHoldingFirearm() && adsActive && !armExhausted;
		if (holdingAds && !localMounted) {
			float postureMult = switch (localStance) {
				case STANDING -> 1.0f;
				case CROUCHING -> 0.65f;
				case PRONE -> 0.20f;
			};
			float ergo01 = cachedWeaponErgo / 100.0f;
			float adsDrain = (4.75f - 2.0f * ergo01) * postureMult * cachedArmInjuryDrainMult;
			if (holdBreathActive && canLocalHoldBreath()) {
				adsDrain += 8.0f;
			}
			armStamina = Math.clamp(armStamina - adsDrain * dtS, 0.0f, 100.0f);
		} else if (holdingAds && localMounted && holdBreathActive && canLocalHoldBreath()) {
			armStamina = Math.clamp(armStamina - (8.0f * 0.65f) * dtS, 0.0f, 100.0f);
		} else {
			armStamina = Math.clamp(armStamina + 22.0f * regenMult * dtS, 0.0f, 100.0f);
		}

		if (legStamina < 12.0f) {
			legExhausted = true;
		} else if (legStamina >= 28.0f) {
			legExhausted = false;
		}
		if (armStamina < 10.0f) {
			armExhausted = true;
		} else if (armStamina >= 26.0f) {
			armExhausted = false;
		}
	}

	public synchronized boolean canLocalPlayerJump() {
		return staminaCreativeExempt || (!legExhausted && legStamina >= 12.0f && jumpCooldownS <= 0.0f);
	}

	/**
	 * Mirrors server {@code PlayerStaminaState::try_consume_parkour} (ignoring {@code jumpCooldownS}
	 * so airborne double-Space 2-block wall climbs work cleanly right after a jump in Survival).
	 */
	public synchronized boolean canLocalParkour(float legCost, float armCost) {
		if (staminaCreativeExempt) {
			return true;
		}
		float enc = computeEncumbranceDrainMult(totalGearKg);
		float needLeg = Math.min(100.0f, Math.max(0.0f, legCost) * 0.5f * enc);
		float needArm = Math.min(100.0f, Math.max(0.0f, armCost) * 0.5f * enc);
		return !legExhausted && !armExhausted && legStamina >= needLeg * 0.5f && armStamina >= needArm * 0.5f;
	}

	public synchronized void consumeLocalParkour(boolean creativeOrSpectator, float legCost, float armCost) {
		if (creativeOrSpectator || staminaCreativeExempt) {
			return;
		}
		float enc = computeEncumbranceDrainMult(totalGearKg);
		float needLeg = Math.min(100.0f, Math.max(0.0f, legCost) * 0.5f * enc);
		float needArm = Math.min(100.0f, Math.max(0.0f, armCost) * 0.5f * enc);
		legStamina = Math.clamp(legStamina - needLeg, 0.0f, 100.0f);
		armStamina = Math.clamp(armStamina - needArm, 0.0f, 100.0f);
		if (legStamina < 12.0f) {
			legExhausted = true;
		}
		if (armStamina < 10.0f) {
			armExhausted = true;
		}
	}

	/** Smoothly raises the held rifle back up into view after parkour finishes (zero 1-frame teleport!). */
	public synchronized void triggerParkourFinishRaise() {
		if (!heldWeaponId.isEmpty() && pendingHotbarSlot < 0 && actionAnim != WeaponActionAnim.PUT_AWAY) {
			startActionAnim(WeaponActionAnim.EQUIP, 0.32f);
		}
	}

	/** Immediately cancels local reload/ADS/inspect/mag-check on parkour grab in lockstep with server cancel. */
	public synchronized void cancelForParkour() {
		adsActive = false;
		holdBreathActive = false;
		reloadState = 0;
		reloadRemainingMs = 0;
		if (isReloadAction(actionAnim)
			|| actionAnim == WeaponActionAnim.MAG_CHECK
			|| actionAnim == WeaponActionAnim.INSPECT
			|| actionAnim == WeaponActionAnim.INSPECT_EMPTY) {
			clearActionAnimInternal();
			animGraph.cancelAction(0.08f);
		}
	}

	public synchronized JumpFeedback consumeLocalJump(boolean creativeOrSpectator) {
		if (creativeOrSpectator || staminaCreativeExempt) {
			return new JumpFeedback(true, 1.0f, 1.0f, 0);
		}
		if (!canLocalPlayerJump()) {
			return JumpFeedback.BLOCKED;
		}
		float encJump = computeEncumbranceJumpMult(totalGearKg);
		float encDrain = computeEncumbranceDrainMult(totalGearKg);
		float heightMult;
		float horizMult;
		float slowS;
		float slowMult;
		float cdS;
		int tier;
		if (jumpFatigueStack < 0.6f && legStamina >= 45.0f) {
			heightMult = 1.00f * encJump;
			horizMult = 1.00f;
			slowS = 0.12f;
			slowMult = 0.88f;
			cdS = 0.20f;
			tier = 0;
		} else if (jumpFatigueStack < 1.5f && legStamina >= 35.0f) {
			heightMult = 0.86f * encJump;
			horizMult = 0.82f;
			slowS = 0.24f;
			slowMult = 0.72f;
			cdS = 0.38f;
			tier = 1;
		} else {
			heightMult = 0.72f * encJump;
			horizMult = 0.65f;
			slowS = 0.42f;
			slowMult = 0.55f;
			cdS = 0.65f;
			tier = 2;
		}
		float cost = 12.0f * (1.0f + 0.25f * jumpFatigueStack) * encDrain;
		legStamina = Math.clamp(legStamina - cost, 0.0f, 100.0f);
		jumpFatigueStack = Math.min(3.0f, jumpFatigueStack + 1.0f);
		jumpCooldownS = cdS;
		landingSlowRemainingS = slowS;
		landingSlowMult = slowMult;
		if (legStamina < 12.0f) {
			legExhausted = true;
		}
		if (tier >= 1) {
			pendingJumpEffortTier = Math.max(pendingJumpEffortTier, tier);
		}
		return new JumpFeedback(true, heightMult, horizMult, tier);
	}

	public synchronized int consumePendingJumpEffortTier() {
		int t = pendingJumpEffortTier;
		pendingJumpEffortTier = 0;
		return t;
	}

	public synchronized boolean canLocalRoll() {
		return staminaCreativeExempt || (!legExhausted && staminaRollCooldownS <= 0.0f && legStamina >= 13.0f);
	}

	public synchronized void onLocalRollConsumed() {
		if (staminaCreativeExempt) {
			return;
		}
		legStamina = Math.clamp(legStamina - 13.0f * computeEncumbranceDrainMult(totalGearKg), 0.0f, 100.0f);
		staminaRollCooldownS = 1.15f;
		if (legStamina < 12.0f) {
			legExhausted = true;
		}
	}

	public synchronized boolean canLocalMeleeBash() {
		if (localStance == PlayerStance.PRONE || isReloading()) {
			return false;
		}
		return staminaCreativeExempt || (!armExhausted && armStamina >= 8.0f);
	}

	public synchronized void onLocalMeleeBashConsumed() {
		if (staminaCreativeExempt) {
			return;
		}
		armStamina = Math.clamp(armStamina - 8.0f, 0.0f, 100.0f);
		if (armStamina < 10.0f) {
			armExhausted = true;
		}
	}

	public synchronized boolean canLocalTacSprint() {
		if (staminaCreativeExempt) {
			return true;
		}
		if (legExhausted || totalGearKg > 42.0f) {
			return false;
		}
		return legStamina >= (tacSprintActive ? 30.0f : 55.0f);
	}

	public synchronized boolean canLocalAds() {
		return staminaCreativeExempt || !armExhausted;
	}

	public synchronized boolean canLocalHoldBreath() {
		return staminaCreativeExempt || (!armExhausted && armStamina >= 12.0f);
	}

	public synchronized boolean isLegExhausted() {
		return !staminaCreativeExempt && legExhausted;
	}

	public synchronized boolean isArmExhausted() {
		return !staminaCreativeExempt && armExhausted;
	}

	public synchronized boolean isStaminaCreativeExempt() {
		return staminaCreativeExempt;
	}

	public synchronized float legStamina01() {
		return staminaCreativeExempt ? 1.0f : Math.clamp(legStamina / 100.0f, 0.0f, 1.0f);
	}

	public synchronized float armStamina01() {
		return staminaCreativeExempt ? 1.0f : Math.clamp(armStamina / 100.0f, 0.0f, 1.0f);
	}

	public synchronized float effectiveStaminaMoveSpeedMult() {
		return effectiveStaminaMoveSpeedMult(cachedOnGround);
	}

	public synchronized float effectiveStaminaMoveSpeedMult(boolean onGround) {
		if (staminaCreativeExempt) {
			return 1.0f;
		}
		float encSpeed = computeEncumbranceSpeedMult(totalGearKg);
		float land = (onGround && landingSlowRemainingS > 0.0f) ? Math.clamp(landingSlowMult, 0.45f, 1.0f) : 1.0f;
		return Math.clamp(encSpeed * land, 0.42f, 1.0f);
	}

	private static float computeEncumbranceDrainMult(float kg) {
		if (kg <= 12.0f) {
			return 1.0f;
		}
		if (kg <= 26.0f) {
			return 1.0f + 0.24f * ((kg - 12.0f) / 14.0f);
		}
		if (kg <= 42.0f) {
			return 1.24f + 0.34f * ((kg - 26.0f) / 16.0f);
		}
		return 1.85f;
	}

	private static float computeEncumbranceJumpMult(float kg) {
		if (kg <= 12.0f) {
			return 1.0f;
		}
		if (kg <= 26.0f) {
			return 1.0f - 0.08f * ((kg - 12.0f) / 14.0f);
		}
		if (kg <= 42.0f) {
			return 0.92f - 0.12f * ((kg - 26.0f) / 16.0f);
		}
		return 0.70f;
	}

	private static float computeEncumbranceSpeedMult(float kg) {
		if (kg <= 12.0f) {
			return 1.0f;
		}
		if (kg <= 26.0f) {
			return 1.0f - 0.06f * ((kg - 12.0f) / 14.0f);
		}
		if (kg <= 42.0f) {
			return 0.94f - 0.10f * ((kg - 26.0f) / 16.0f);
		}
		return 0.76f;
	}
}
