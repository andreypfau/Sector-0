package com.sector0.client.weapon;

import com.sector0.client.protocol.Sector0Messages.MagPackSessionSync;
import com.sector0.client.protocol.Sector0Messages.PlayerStanceSync;
import com.sector0.client.protocol.Sector0Messages.PlayerWeaponVisualSync;
import com.sector0.client.protocol.Sector0Messages.WeaponHitFeedback;
import com.sector0.client.protocol.Sector0Messages.WeaponStateSync;
import com.sector0.client.weapon.WeaponProceduralPhysics.ObstructionPose;
import com.sector0.client.weapon.WeaponSpecLoader.AttachSlotKind;
import com.sector0.client.weapon.WeaponSpecLoader.AttachmentDef;
import com.sector0.client.weapon.WeaponSpecLoader.FireMode;
import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
import com.sector0.client.weapon.WeaponSpecLoader.TacticalMode;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.EnumMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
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

	public enum WeaponActionAnim {
		IDLE,
		EQUIP,
		FIRE,
		RELOAD_TACTICAL,
		RELOAD_DRY,
		MAG_CHECK,
		FIRE_MODE_SWITCH,
		TACTICAL_TOGGLE,
		ATTACH_SWAP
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

	private final WeaponProceduralPhysics physics = new WeaponProceduralPhysics();
	private final Map<Integer, RemoteStanceState> remoteStances = new ConcurrentHashMap<>();
	private final Map<Integer, PlayerWeaponVisualSync> remoteWeaponVisuals = new ConcurrentHashMap<>();
	private final EnumMap<AttachSlotKind, ProjectedSlotAnchor> slotAnchors = new EnumMap<>(AttachSlotKind.class);

	private WeaponStateSync latestWeaponState;
	private MagPackSessionSync latestMagPackSync;
	private WeaponHitFeedback latestHitFeedback;

	private String heldWeaponId = "";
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

	private boolean customizeMode;
	private int customizeWeaponSlot = -1;
	private AttachSlotKind selectedSlotKind = AttachSlotKind.OPTIC;
	private float customizeProgress01;
	private float attachSwapAnimS;
	private AttachSlotKind lastSwappedSlot;

	private WeaponActionAnim actionAnim = WeaponActionAnim.IDLE;
	private float actionAnimTimeS;
	private float actionAnimDurationS;
	private float boltKickU;
	private float triggerPull01;

	private int shotSeq;
	private long lastShotSentMs;
	private boolean semiTriggerLatched;
	private long lastObstructionSyncMs;
	private int lastSyncedObstructionQ = -1;
	private int lastSyncedAdsQ = -1;
	private int lastSyncedTacFlags = -1;

	private final double[] lastMuzzleWorldPos = new double[3];
	private final float[] lastMuzzleForwardDir = new float[] {0.0f, 0.0f, -1.0f};
	private boolean hasLastMuzzleTransform;
	private final double[] lastEjectPortWorldPos = new double[3];
	private boolean hasLastEjectPortPos;

	private DiegeticToast activeToast;

	public WeaponProceduralPhysics physics() {
		return physics;
	}

	public synchronized void clear() {
		physics.reset();
		remoteStances.clear();
		remoteWeaponVisuals.clear();
		slotAnchors.clear();
		latestWeaponState = null;
		latestMagPackSync = null;
		latestHitFeedback = null;
		heldWeaponId = "";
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
		customizeMode = false;
		customizeWeaponSlot = -1;
		selectedSlotKind = AttachSlotKind.OPTIC;
		customizeProgress01 = 0.0f;
		attachSwapAnimS = 0.0f;
		lastSwappedSlot = null;
		actionAnim = WeaponActionAnim.IDLE;
		actionAnimTimeS = 0.0f;
		actionAnimDurationS = 0.0f;
		boltKickU = 0.0f;
		triggerPull01 = 0.0f;
		shotSeq = 0;
		lastShotSentMs = 0L;
		semiTriggerLatched = false;
		lastObstructionSyncMs = 0L;
		lastSyncedObstructionQ = -1;
		lastSyncedAdsQ = -1;
		lastSyncedTacFlags = -1;
		hasLastMuzzleTransform = false;
		hasLastEjectPortPos = false;
		activeToast = null;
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
		this.boltLockedOpen = sync.boltLockedOpen();
		this.heat01 = Math.clamp(sync.heatQ() / 255.0f, 0.0f, 1.0f);
		this.reloadState = sync.reloadState();
		this.reloadRemainingMs = sync.reloadRemainingMs();

		List<String> incoming = sync.equippedAttachments();
		for (int i = 0; i < 5; i++) {
			String nextAtt = i < incoming.size() ? incoming.get(i) : "";
			if (prev != null && !Objects.equals(activeAttachments[i], nextAtt)) {
				lastSwappedSlot = AttachSlotKind.fromWireTag(i);
				attachSwapAnimS = 0.42f;
			}
			activeAttachments[i] = nextAtt == null ? "" : nextAtt;
		}
		if (activeAttachments[AttachSlotKind.MAG.index()].isEmpty() && !sync.magId().isEmpty()) {
			activeAttachments[AttachSlotKind.MAG.index()] = sync.magId();
		}

		if (prev != null && prev.fireMode() != sync.fireMode()) {
			startActionAnim(WeaponActionAnim.FIRE_MODE_SWITCH, 0.32f);
			showToast(nextMode == FireMode.AUTO ? "Режим: АВТО" : "Режим: ОДИН.", 0xFFE5B44B, nowMs);
		}
		if (prev != null && prev.tacticalMode() != sync.tacticalMode()) {
			startActionAnim(WeaponActionAnim.TACTICAL_TOGGLE, 0.20f);
		}
		if (sync.reloadState() > 0 && (prev == null || prev.reloadState() == 0)) {
			float dur = sync.reloadRemainingMs() > 0 ? sync.reloadRemainingMs() / 1000.0f : 2.15f;
			startActionAnim(
				sync.reloadState() == 2 ? WeaponActionAnim.RELOAD_DRY : WeaponActionAnim.RELOAD_TACTICAL,
				dur
			);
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
		String norm = weaponId == null ? "" : weaponId;
		if (!norm.equals(this.heldWeaponId)) {
			this.heldWeaponId = norm;
			this.ejectPortFlapOpen = false;
			this.backupIronsActive = false;
			this.customizeMode = false;
			this.customizeWeaponSlot = -1;
			this.semiTriggerLatched = false;
			if (!norm.isEmpty()) {
				startActionAnim(WeaponActionAnim.EQUIP, 0.45f);
				if (fallbackAttachments != null && fallbackAttachments.length == 5) {
					System.arraycopy(fallbackAttachments, 0, this.activeAttachments, 0, 5);
				}
			} else {
				Arrays.fill(this.activeAttachments, "");
				this.adsActive = false;
				this.adsProgress01 = 0.0f;
			}
		} else if (!norm.isEmpty() && latestWeaponState == null && fallbackAttachments != null && fallbackAttachments.length == 5) {
			System.arraycopy(fallbackAttachments, 0, this.activeAttachments, 0, 5);
		}
	}

	public synchronized void stepVisualTimers(
		float dtS,
		float adsTimeMult,
		float medAdsSpeedMult,
		float horizSpeedMps,
		boolean inRain,
		boolean inWater
	) {
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		float targetAds = (adsActive && !customizeMode && !sprintActive
			&& !WeaponProceduralPhysics.isObstructionFireBlocked(obstruction01)
			&& !(localStance == PlayerStance.PRONE && localCrawling)) ? 1.0f : 0.0f;
		float safeAdsDur = Math.max(0.10f, 0.24f * adsTimeMult / Math.max(0.35f, medAdsSpeedMult));
		float adsStep = dtS / safeAdsDur;
		if (adsProgress01 < targetAds) {
			adsProgress01 = Math.min(targetAds, adsProgress01 + adsStep);
		} else if (adsProgress01 > targetAds) {
			adsProgress01 = Math.max(targetAds, adsProgress01 - adsStep * 1.25f);
		}

		float targetCust = customizeMode ? 1.0f : 0.0f;
		float custRate = dtS / (customizeMode ? 0.32f : 0.22f);
		if (customizeProgress01 < targetCust) {
			customizeProgress01 = Math.min(targetCust, customizeProgress01 + custRate);
		} else if (customizeProgress01 > targetCust) {
			customizeProgress01 = Math.max(targetCust, customizeProgress01 - custRate);
		}

		if (attachSwapAnimS > 0.0f) {
			attachSwapAnimS = Math.max(0.0f, attachSwapAnimS - dtS);
		}

		if (actionAnim != WeaponActionAnim.IDLE) {
			actionAnimTimeS += dtS;
			if (actionAnimDurationS > 0.0f && actionAnimTimeS >= actionAnimDurationS) {
				actionAnim = WeaponActionAnim.IDLE;
				actionAnimTimeS = 0.0f;
				actionAnimDurationS = 0.0f;
			}
		}

		boltKickU = Math.max(0.0f, boltKickU - dtS * 34.0f);
		triggerPull01 = Math.max(0.0f, triggerPull01 - dtS * 12.0f);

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
		this.boltKickU = 2.6f;
		this.triggerPull01 = 1.0f;
		if (actionAnim == WeaponActionAnim.IDLE || actionAnim == WeaponActionAnim.FIRE) {
			startActionAnim(WeaponActionAnim.FIRE, 0.09f);
		}
		if (weapon != null) {
			physics.onShot(weapon, attachVMult, attachHMult, localStance, localMounted, medRecoilMult, rngSigned);
		}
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
	}

	public synchronized void triggerMagCheck(long nowMs) {
		startActionAnim(WeaponActionAnim.MAG_CHECK, 1.35f);
		String estimate = WeaponAssetRegistry.magCheckEstimateRu(magCount, magCap);
		String modeLabel = fireMode == FireMode.AUTO ? "АВТО" : "ОДИН.";
		showToast("Магазин: " + estimate + "  •  " + modeLabel, 0xFF6BBF73, nowMs);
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
		if (enabled) {
			this.adsActive = false;
			this.holdBreathActive = false;
		}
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

	public synchronized boolean isReloading() {
		return reloadState > 0 || actionAnim == WeaponActionAnim.RELOAD_TACTICAL || actionAnim == WeaponActionAnim.RELOAD_DRY;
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
	 * Updates wall-obstruction state and returns {@code true} on the initial rising edge into hard contact
	 * ({@code obstruction01 > 0.55f}) so caller can play {@code weapon.barrel_bump}.
	 */
	public synchronized boolean updateWallObstruction(float newObstruction01, ObstructionPose newPose) {
		float clamped = Float.isFinite(newObstruction01) ? Math.clamp(newObstruction01, 0.0f, 1.0f) : 0.0f;
		this.obstruction01 = clamped;
		this.obstructionPose = newPose == null ? ObstructionPose.CLEAR : newPose;
		boolean blocked = WeaponProceduralPhysics.isObstructionFireBlocked(clamped);
		if (blocked) {
			this.adsActive = false;
			this.holdBreathActive = false;
		}
		boolean bumpEdge = blocked && !barrelBumpedThisContact;
		if (blocked) {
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
	 * Determines whether a fire request may be emitted given live obstruction, stance/crawling,
	 * dive lockout, and customize state. Obstruction {@code > 0.55} strictly blocks firing and cancels ADS.
	 */
	public static boolean canEmitWeaponFireRequest(
		boolean holdingFirearm,
		boolean customizeMode,
		boolean reloading,
		float obstruction01,
		boolean stanceCanFire
	) {
		if (!holdingFirearm || customizeMode || reloading || !stanceCanFire) {
			return false;
		}
		return !WeaponProceduralPhysics.isObstructionFireBlocked(obstruction01);
	}
}
