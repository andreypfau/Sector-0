package com.sector0.client.medical;

import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.DetailedZoneEntry;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.MedicalInspectSnapshot;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionAck;
import com.sector0.client.protocol.Sector0Messages.PeerMedicalVisualSync;
import com.sector0.client.protocol.Sector0Messages.WoundWireEntry;
import com.sector0.client.state.ClientWorldState;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import net.minecraft.world.item.ItemStack;

/**
 * Client-side mirror of authoritative medical state, wire tags, localized Russian diagnosis labels,
 * and active treatment session acknowledgements.
 */
public final class MedicalClientState {
	// WoundKind wire tags matching sector0_medical::WoundKind
	public static final int WOUND_LIGHT_BLEED = 0;
	public static final int WOUND_HEAVY_BLEED = 1;
	public static final int WOUND_FRACTURE = 2;
	public static final int WOUND_LODGED_SHRAPNEL = 3;
	public static final int WOUND_BURN = 4;

	// Dressing bitmask matching sector0_medical::DRESS_*
	public static final int DRESS_PLASTER = 1 << 0;
	public static final int DRESS_BANDAGE = 1 << 1;
	public static final int DRESS_TOURNIQUET = 1 << 2;
	public static final int DRESS_SPLINT = 1 << 3;
	public static final int DRESS_STAPLES = 1 << 4;
	public static final int DRESS_TAMPONADE = 1 << 5;

	// TargetKind wire tags
	public static final int TARGET_SELF = 0;
	public static final int TARGET_ALLY_PLAYER = 1;
	public static final int TARGET_RAGDOLL_NPC = 2;

	// MedicalSessionRequest action tags
	public static final int REQ_OPEN_INSPECT = 0;
	public static final int REQ_CLOSE_INSPECT = 1;
	public static final int REQ_START_PROCEDURE = 2;
	public static final int REQ_CANCEL_PROCEDURE = 3;

	// StepCommitKind wire tags matching sector0_medical::StepCommitKind
	public static final int STEP_PLASTER = 0;
	public static final int STEP_BANDAGE_WRAP = 1;
	public static final int STEP_TOURNIQUET_TURN = 2;
	public static final int STEP_TOURNIQUET_LOCK = 3;
	public static final int STEP_SPLINT_STRAP = 4;
	public static final int STEP_IFAK_TICK = 5;
	public static final int STEP_CMS_EXTRACT = 6;
	public static final int STEP_CMS_STAPLE = 7;
	public static final int STEP_BLISTER_TAKE = 8;
	public static final int STEP_SYRINGE_INJECT = 9;
	public static final int STEP_IFAK_REVIVE_TICK = 10;
	public static final int STEP_TAMPONADE_STEP = 11;

	// ProvisionConsumeAction tags
	public static final int PROV_START = 0;
	public static final int PROV_COMMIT_PORTION = 1;
	public static final int PROV_CANCEL = 2;

	// MedicalSessionAck status tags matching medical_plugin.rs
	public static final int ACK_ACCEPTED = 0;
	public static final int ACK_STEP_OK = 1;
	public static final int ACK_COMPLETED = 2;
	public static final int ACK_CANCELLED = 3;
	public static final int ACK_REJECTED_CAB_CRAMPED = 4;
	public static final int ACK_REJECTED_BUSY = 5;
	public static final int ACK_REJECTED_OUT_OF_RANGE = 6;
	public static final int ACK_REJECTED_INVALID_ITEM = 7;

	// PeerMedicalVisualSync anim tags
	public static final int ANIM_NONE = 0;
	public static final int ANIM_SELF_BANDAGE = 1;
	public static final int ANIM_SELF_INJECT = 2;
	public static final int ANIM_SELF_PILLS = 3;
	public static final int ANIM_SELF_SURGERY = 4;
	public static final int ANIM_SELF_EAT_DRINK = 5;
	public static final int ANIM_TREAT_ALLY_KNEEL = 6;
	public static final int ANIM_VOMIT_BEND = 7;

	private MedicalSessionAck activeSessionAck;
	private int lastCompletedSessionId;
	private boolean sessionRejected;
	private String statusBanner;
	private boolean statusBannerIsError;
	private long statusBannerExpiresMs;
	private int pendingInspectTargetKind = TARGET_SELF;
	private int pendingInspectTargetId;
	private int optBlisterSlot = -1;
	private String optBlisterItemId;
	private int optBlisterMask = -1;
	private int optBlisterStackCount;
	private long optBlisterExpiresMs;

	public void syncFromWorld(ClientWorldState worldState, long nowMs) {
		if (worldState == null) {
			return;
		}
		for (MedicalSessionAck ack : worldState.drainPendingSessionAcks()) {
			onSessionAck(ack, nowMs);
		}
		if (statusBanner != null && nowMs >= statusBannerExpiresMs) {
			statusBanner = null;
			statusBannerIsError = false;
		}
	}

	public void onSessionAck(MedicalSessionAck ack, long nowMs) {
		if (ack == null) {
			return;
		}
		switch (ack.status()) {
			case ACK_ACCEPTED, ACK_STEP_OK -> {
				activeSessionAck = ack;
				sessionRejected = false;
			}
			case ACK_COMPLETED -> {
				activeSessionAck = null;
				sessionRejected = false;
				lastCompletedSessionId = ack.sessionId();
				showBanner("Процедура завершена", nowMs, 1800L, false);
			}
			case ACK_CANCELLED -> {
				activeSessionAck = null;
				sessionRejected = true;
			}
			case ACK_REJECTED_CAB_CRAMPED -> {
				activeSessionAck = null;
				sessionRejected = true;
				showBanner("Тесно в кабине — выйдите из техники", nowMs, 2600L, true);
			}
			case ACK_REJECTED_BUSY -> {
				activeSessionAck = null;
				sessionRejected = true;
				showBanner("Боец уже получает помощь", nowMs, 2200L, true);
			}
			case ACK_REJECTED_OUT_OF_RANGE -> {
				activeSessionAck = null;
				sessionRejected = true;
				showBanner("Цель слишком далеко (> 2.5 м)", nowMs, 2200L, true);
			}
			case ACK_REJECTED_INVALID_ITEM -> {
				activeSessionAck = null;
				sessionRejected = true;
				showBanner("Неподходящее средство для этой травмы", nowMs, 2200L, true);
			}
			default -> {
			}
		}
	}

	public void showBanner(String text, long nowMs, long durationMs) {
		showBanner(text, nowMs, durationMs, false);
	}

	public void showBanner(String text, long nowMs, long durationMs, boolean error) {
		this.statusBanner = text;
		this.statusBannerIsError = error;
		this.statusBannerExpiresMs = nowMs + Math.max(500L, durationMs);
	}

	public Optional<MedicalSessionAck> activeSessionAck() {
		return Optional.ofNullable(activeSessionAck);
	}

	/** Returns and clears the session ID of the most recent server {@code ACK_COMPLETED}, or {@code 0}. */
	public int consumeCompletedSessionId() {
		int id = lastCompletedSessionId;
		lastCompletedSessionId = 0;
		return id;
	}

	/** Returns and clears whether the server rejected or cancelled the last session request. */
	public boolean consumeSessionRejected() {
		boolean rejected = sessionRejected;
		sessionRejected = false;
		return rejected;
	}

	public void clearActiveSession() {
		this.activeSessionAck = null;
		this.sessionRejected = false;
	}

	public Optional<String> activeBanner() {
		return Optional.ofNullable(statusBanner);
	}

	public boolean isBannerError() {
		return statusBanner != null && statusBannerIsError;
	}

	public void setPendingInspectTarget(int targetKind, int targetId) {
		this.pendingInspectTargetKind = targetKind;
		this.pendingInspectTargetId = targetId;
	}

	public int pendingInspectTargetKind() {
		return pendingInspectTargetKind;
	}

	public int pendingInspectTargetId() {
		return pendingInspectTargetId;
	}

	/** Caches predicted remaining blister mask for up to 2 s while awaiting server slot sync. */
	public void recordOptimisticBlisterMask(
		int slot,
		String itemId,
		int remainingMask,
		int stackCount,
		long nowMs
	) {
		this.optBlisterSlot = slot;
		this.optBlisterItemId = itemId;
		this.optBlisterMask = remainingMask & 0x3F;
		this.optBlisterStackCount = Math.max(1, stackCount);
		this.optBlisterExpiresMs = nowMs + 2000L;
	}

	/** Resolves authoritative blister mask, using the short-lived optimistic mask during server RTT. */
	public int resolveBlisterMask(int slot, ItemStack stack, long nowMs) {
		int liveMask = MedicalAssetRegistry.readBlisterMask(stack);
		String liveId = com.sector0.client.radio.EquipmentAssetRegistry.resolveHeldItemId(stack).orElse(null);
		int count = stack != null ? stack.getCount() : 0;
		return resolveBlisterMaskRaw(slot, liveId, liveMask, count, nowMs);
	}

	/** Pure testable helper for optimistic blister mask resolution without requiring Minecraft ItemStack bootstrap. */
	public int resolveBlisterMaskRaw(int slot, String liveItemId, int liveMask, int stackCount, long nowMs) {
		if (optBlisterSlot < 0 || optBlisterItemId == null || nowMs >= optBlisterExpiresMs) {
			clearOptimisticBlisterMask();
			return liveMask;
		}
		if (slot != optBlisterSlot || !optBlisterItemId.equals(liveItemId)) {
			return liveMask;
		}
		if (liveMask == optBlisterMask || stackCount != optBlisterStackCount) {
			clearOptimisticBlisterMask();
			return liveMask;
		}
		return liveMask & optBlisterMask;
	}

	private void clearOptimisticBlisterMask() {
		optBlisterSlot = -1;
		optBlisterItemId = null;
		optBlisterMask = -1;
		optBlisterStackCount = 0;
		optBlisterExpiresMs = 0L;
	}

	public void clear() {
		activeSessionAck = null;
		lastCompletedSessionId = 0;
		sessionRejected = false;
		statusBanner = null;
		statusBannerIsError = false;
		statusBannerExpiresMs = 0L;
		pendingInspectTargetKind = TARGET_SELF;
		pendingInspectTargetId = 0;
		clearOptimisticBlisterMask();
	}

	public static Optional<MedicalDetailedState> localDetailed(ClientWorldState worldState) {
		return worldState == null ? Optional.empty() : worldState.localDetailedMedical();
	}

	public static Optional<MedicalInspectSnapshot> inspectSnapshot(ClientWorldState worldState) {
		return worldState == null ? Optional.empty() : worldState.latestInspectSnapshot();
	}

	public static Map<Integer, PeerMedicalVisualSync> peerVisuals(ClientWorldState worldState) {
		return worldState == null ? Map.of() : worldState.peerMedicalVisuals();
	}

	public static float totalHp(List<DetailedZoneEntry> zones) {
		if (zones == null) {
			return 440.0f;
		}
		float sum = 0.0f;
		for (DetailedZoneEntry z : zones) {
			sum += Math.max(0.0f, z.hp());
		}
		return sum;
	}

	public static float totalMaxHp(List<DetailedZoneEntry> zones) {
		if (zones == null) {
			return 440.0f;
		}
		float sum = 0.0f;
		for (DetailedZoneEntry z : zones) {
			sum += Math.max(0.0f, z.baseMaxHp());
		}
		return Math.max(1.0f, sum);
	}

	public static float totalMaxHpCap(List<DetailedZoneEntry> zones) {
		if (zones == null) {
			return 440.0f;
		}
		float sum = 0.0f;
		for (DetailedZoneEntry z : zones) {
			sum += Math.max(0.0f, z.maxHpCap());
		}
		return Math.max(1.0f, sum);
	}

	public static DetailedZoneEntry findZone(List<DetailedZoneEntry> zones, BodyZone zone) {
		if (zones == null || zone == null) {
			return null;
		}
		for (DetailedZoneEntry entry : zones) {
			if (entry.zone() == zone) {
				return entry;
			}
		}
		return null;
	}

	public static boolean isLimb(BodyZone zone) {
		return zone == BodyZone.LEFT_ARM
			|| zone == BodyZone.RIGHT_ARM
			|| zone == BodyZone.LEFT_LEG
			|| zone == BodyZone.RIGHT_LEG;
	}

	public static boolean isLeg(BodyZone zone) {
		return zone == BodyZone.LEFT_LEG || zone == BodyZone.RIGHT_LEG;
	}

	public static boolean isVital(BodyZone zone) {
		return zone == BodyZone.HEAD || zone == BodyZone.THORAX;
	}

	public static boolean anyBleeding(List<DetailedZoneEntry> zones) {
		if (zones == null) {
			return false;
		}
		for (DetailedZoneEntry z : zones) {
			for (WoundWireEntry w : z.wounds()) {
				if (w.kind() == WOUND_LIGHT_BLEED || w.kind() == WOUND_HEAVY_BLEED) {
					return true;
				}
			}
		}
		return false;
	}

	public static String zoneNameRu(BodyZone zone) {
		if (zone == null) {
			return "";
		}
		return switch (zone) {
			case HEAD -> "Голова";
			case THORAX -> "Грудная клетка";
			case STOMACH -> "Живот";
			case LEFT_ARM -> "Левая рука";
			case RIGHT_ARM -> "Правая рука";
			case LEFT_LEG -> "Левая нога";
			case RIGHT_LEG -> "Правая нога";
		};
	}

	public static String woundNameRu(int woundKind) {
		return switch (woundKind) {
			case WOUND_LIGHT_BLEED -> "Лёгкое кровотечение";
			case WOUND_HEAVY_BLEED -> "Тяжёлое кровотечение";
			case WOUND_FRACTURE -> "Перелом";
			case WOUND_LODGED_SHRAPNEL -> "Застрявший осколок";
			case WOUND_BURN -> "Ожог";
			default -> "Травма";
		};
	}

	public static String woundTreatmentHintRu(BodyZone zone, int woundKind) {
		return switch (woundKind) {
			case WOUND_LIGHT_BLEED -> "Остановить: пластырь, бинт или IFAK";
			case WOUND_HEAVY_BLEED -> isLimb(zone)
				? "Остановить: жгут CAT (турникет)"
				: "Тампонада: стерильный бинт или IFAK";
			case WOUND_FRACTURE -> "Зафиксировать: шина ALU";
			case WOUND_LODGED_SHRAPNEL -> "Извлечь: полевой набор CMS";
			case WOUND_BURN -> "Обработать: IFAK или обезболивающее";
			default -> "Осмотрите конечность";
		};
	}

	public static String lifeStateRu(LifeStateKind state) {
		if (state == null) {
			return "Жив";
		}
		return switch (state) {
			case ALIVE -> "Боеспособен";
			case DOWNED -> "Нокаут (критическое состояние)";
			case DEAD -> "Погиб";
		};
	}

	public static int woundColorArgb(int woundKind) {
		return switch (woundKind) {
			case WOUND_LIGHT_BLEED -> 0xFFE65A4F;
			case WOUND_HEAVY_BLEED -> 0xFFD91E2A;
			case WOUND_FRACTURE -> 0xFFF2C94C;
			case WOUND_LODGED_SHRAPNEL -> 0xFFB8C4D0;
			case WOUND_BURN -> 0xFFFF8833;
			default -> 0xFFE65A4F;
		};
	}

	public static List<WoundWireEntry> woundsOfZone(List<DetailedZoneEntry> zones, BodyZone zone) {
		DetailedZoneEntry entry = findZone(zones, zone);
		return entry == null ? List.of() : entry.wounds();
	}
}
