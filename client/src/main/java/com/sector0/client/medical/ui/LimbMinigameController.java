package com.sector0.client.medical.ui;

import com.sector0.client.audio.MedicalAudioController;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.MedicalActionCommit;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionRequest;
import java.util.Objects;
import java.util.function.Consumer;

/**
 * Pure stateful tactile gesture &amp; progress solver for all limb and torso medical minigames
 * (plaster peel/stick, wound-anchored circular/cross-limb bandage wrapping, torso tamponade,
 * CAT tourniquet windlass + lock, splint straps, IFAK heal/revive, and CMS extraction + stapler).
 */
public final class LimbMinigameController {
	public enum MinigameMode {
		PLASTER("plaster", false),
		BANDAGE_WRAP("bandage_wrap", true),
		TORSO_TAMPONADE("tamponade", true),
		TOURNIQUET("tourniquet", true),
		SPLINT_STRAPS("splint", true),
		IFAK_HEAL("ifak", true),
		IFAK_REVIVE("ifak", true),
		CMS_EXTRACT_ONLY("cms_extract", true),
		CMS_EXTRACT_AND_STAPLE("cms_extract", true),
		CMS_STAPLE_ONLY("cms_staple", true);

		private final String hintKey;
		private final boolean complex;

		MinigameMode(String hintKey, boolean complex) {
			this.hintKey = hintKey;
			this.complex = complex;
		}

		public String hintKey() {
			return hintKey;
		}

		public boolean isComplex() {
			return complex;
		}
	}

	private static final float MIN_DWELL_WRAP_S = 0.36f;
	static final float MIN_DWELL_IFAK_S = 0.42f;
	private static final float MIN_DWELL_PLASTER_S = 1.06f;
	private static final float MAX_HOLD_REMAINDER_S = 0.05f;
	private static final float CMS_JERK_SPEED_PX_S = 850.0f;

	private final Consumer<ClientMessage> sender;

	private boolean active;
	private int sessionId;
	private MinigameMode mode;
	private int targetKind;
	private int targetId;
	private BodyZone zone = BodyZone.THORAX;
	private int woundId;
	private int itemSlot;
	private String itemId = "";
	private int requiredSteps;
	private int completedSteps;

	private float stepDwellS;
	private float holdStepTimerS;
	private float stepProgress01;
	private int lastSweepSign;
	private double sweepAccumPx;
	private double angleAccumRad;
	private float visualWrapAngleRad;
	private boolean hasWoundAnchor;
	private double anchorX;
	private double anchorY;
	private double anchorRadiusPx = 42.0;
	private boolean hadJerkSlip;
	private String slipWarningText;
	private float slipWarningTimerS;
	private boolean holdingPointer;
	private boolean plasterPeelSoundPlayed;

	public LimbMinigameController(Consumer<ClientMessage> sender) {
		this.sender = Objects.requireNonNull(sender, "sender");
	}

	public static MinigameMode inferMode(
		String itemId,
		BodyZone zone,
		boolean hasLight,
		boolean hasHeavy,
		boolean hasShrapnel,
		boolean zoneBlackedOut,
		boolean targetDowned
	) {
		if (itemId == null) {
			return MinigameMode.PLASTER;
		}
		boolean isLimb = MedicalClientState.isLimb(zone);
		return switch (itemId) {
			case MedicalAssetRegistry.ID_FIELD_PLASTER -> MinigameMode.PLASTER;
			case MedicalAssetRegistry.ID_ASEPTIC_BANDAGE ->
				(!isLimb && hasHeavy) ? MinigameMode.TORSO_TAMPONADE : MinigameMode.BANDAGE_WRAP;
			case MedicalAssetRegistry.ID_TOURNIQUET_CAT -> MinigameMode.TOURNIQUET;
			case MedicalAssetRegistry.ID_ALU_SPLINT -> MinigameMode.SPLINT_STRAPS;
			case MedicalAssetRegistry.ID_IFAK_MEDKIT -> {
				if (!isLimb && hasHeavy) {
					yield MinigameMode.TORSO_TAMPONADE;
				}
				if (targetDowned) {
					yield MinigameMode.IFAK_REVIVE;
				}
				yield MinigameMode.IFAK_HEAL;
			}
			case MedicalAssetRegistry.ID_CMS_KIT -> {
				if (hasShrapnel && zoneBlackedOut) {
					yield MinigameMode.CMS_EXTRACT_AND_STAPLE;
				}
				if (hasShrapnel) {
					yield MinigameMode.CMS_EXTRACT_ONLY;
				}
				yield MinigameMode.CMS_STAPLE_ONLY;
			}
			default -> MinigameMode.PLASTER;
		};
	}

	public void startSession(
		int sessionId,
		MinigameMode mode,
		int targetKind,
		int targetId,
		BodyZone zone,
		int woundId,
		int itemSlot,
		String itemId,
		int requiredSteps
	) {
		this.active = true;
		this.sessionId = sessionId;
		this.mode = Objects.requireNonNull(mode, "mode");
		this.targetKind = targetKind;
		this.targetId = targetId;
		this.zone = Objects.requireNonNull(zone, "zone");
		this.woundId = woundId;
		this.itemSlot = itemSlot;
		this.itemId = Objects.requireNonNull(itemId, "itemId");
		this.requiredSteps = Math.max(1, requiredSteps);
		this.completedSteps = 0;
		this.stepDwellS = 0.0f;
		this.holdStepTimerS = 0.0f;
		this.stepProgress01 = 0.0f;
		this.lastSweepSign = 0;
		this.sweepAccumPx = 0.0;
		this.angleAccumRad = 0.0;
		this.visualWrapAngleRad = 0.0f;
		this.hadJerkSlip = false;
		this.slipWarningText = null;
		this.slipWarningTimerS = 0.0f;
		this.holdingPointer = false;
		this.plasterPeelSoundPlayed = false;
	}

	/**
	 * Anchors wrapping gestures to the live projected screen position of the wound on the isolated limb
	 * so players physically wrap around the wound instead of waving randomly anywhere on screen.
	 */
	public void setWoundAnchor(double x, double y, double limbRadiusPx) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(limbRadiusPx)) {
			return;
		}
		this.hasWoundAnchor = true;
		this.anchorX = x;
		this.anchorY = y;
		this.anchorRadiusPx = Math.clamp(limbRadiusPx, 24.0, 140.0);
	}

	public void clearWoundAnchor() {
		this.hasWoundAnchor = false;
	}

	public void syncServerProgress(int completedSteps, int requiredSteps) {
		if (!active) {
			return;
		}
		this.requiredSteps = Math.max(1, requiredSteps);
		int clamped = Math.clamp(completedSteps, 0, this.requiredSteps);
		// Monotonic during an active session so stale in-flight ACKs never roll progress backward.
		this.completedSteps = Math.max(this.completedSteps, clamped);
		if (this.completedSteps >= this.requiredSteps) {
			this.stepProgress01 = 0.0f;
			this.holdStepTimerS = 0.0f;
			this.active = false;
		}
	}

	public void abortFromServer() {
		this.active = false;
		this.holdingPointer = false;
		this.holdStepTimerS = 0.0f;
		this.stepProgress01 = 0.0f;
	}

	public void tick(float dtSec) {
		if (!active || !Float.isFinite(dtSec) || dtSec <= 0.0f) {
			return;
		}
		stepDwellS += dtSec;
		if (slipWarningTimerS > 0.0f) {
			slipWarningTimerS = Math.max(0.0f, slipWarningTimerS - dtSec);
			if (slipWarningTimerS <= 0.0f) {
				slipWarningText = null;
			}
		}
		if (mode == MinigameMode.PLASTER && holdingPointer) {
			if (!plasterPeelSoundPlayed) {
				plasterPeelSoundPlayed = true;
				MedicalAudioController.playTactileFx(MedicalAudioController.FX_PLASTER_PEEL, 0.78f, 1.0f);
			}
			holdStepTimerS += dtSec;
			stepProgress01 = Math.clamp(holdStepTimerS / MIN_DWELL_PLASTER_S, 0.0f, 1.0f);
			if (holdStepTimerS >= MIN_DWELL_PLASTER_S && stepDwellS >= MIN_DWELL_PLASTER_S) {
				holdStepTimerS = 0.0f;
				emitNextStep(MedicalClientState.STEP_PLASTER, 0);
			}
		} else if ((mode == MinigameMode.IFAK_HEAL || mode == MinigameMode.IFAK_REVIVE) && holdingPointer) {
			holdStepTimerS += dtSec;
			if (holdStepTimerS >= MIN_DWELL_IFAK_S && stepDwellS >= MIN_DWELL_IFAK_S) {
				float remainderS = Math.clamp(holdStepTimerS - MIN_DWELL_IFAK_S, 0.0f, MAX_HOLD_REMAINDER_S);
				int kind = mode == MinigameMode.IFAK_REVIVE
					? MedicalClientState.STEP_IFAK_REVIVE_TICK
					: MedicalClientState.STEP_IFAK_TICK;
				emitNextStep(kind, 0);
				if (active) {
					holdStepTimerS = remainderS;
					stepDwellS = remainderS;
					stepProgress01 = Math.clamp(holdStepTimerS / MIN_DWELL_IFAK_S, 0.0f, 1.0f);
				} else {
					holdStepTimerS = 0.0f;
				}
			} else {
				stepProgress01 = Math.clamp(holdStepTimerS / MIN_DWELL_IFAK_S, 0.0f, 1.0f);
			}
		}
	}

	public void setPointerHeld(boolean held) {
		this.holdingPointer = held;
	}

	public void onPointerClick(double x, double y) {
		if (!active) {
			return;
		}
		if (mode == MinigameMode.PLASTER) {
			holdingPointer = true;
			if (!plasterPeelSoundPlayed) {
				plasterPeelSoundPlayed = true;
				MedicalAudioController.playTactileFx(MedicalAudioController.FX_PLASTER_PEEL, 0.78f, 1.0f);
			}
			if (stepDwellS >= MIN_DWELL_PLASTER_S) {
				emitNextStep(MedicalClientState.STEP_PLASTER, 0);
			}
		} else if (isInStaplePhase()) {
			if (stepDwellS >= MIN_DWELL_WRAP_S) {
				emitNextStep(MedicalClientState.STEP_CMS_STAPLE, 0);
			}
		} else if (mode == MinigameMode.TOURNIQUET && completedSteps == requiredSteps - 1) {
			if (stepDwellS >= MIN_DWELL_WRAP_S) {
				emitNextStep(MedicalClientState.STEP_TOURNIQUET_LOCK, 0);
			}
		}
	}

	public void onPointerDrag(double prevX, double prevY, double currX, double currY, float dtSec) {
		if (!active || !Float.isFinite(dtSec) || dtSec <= 1e-4f) {
			return;
		}
		double dx = currX - prevX;
		double dy = currY - prevY;
		double dist = Math.hypot(dx, dy);
		if (dist < 1.5) {
			return;
		}
		switch (mode) {
			case BANDAGE_WRAP, SPLINT_STRAPS -> {
				int stepKind = mode == MinigameMode.BANDAGE_WRAP
					? MedicalClientState.STEP_BANDAGE_WRAP
					: MedicalClientState.STEP_SPLINT_STRAP;
				if (hasWoundAnchor) {
					double dToWound = Math.hypot(currX - anchorX, currY - anchorY);
					double maxWrapR = Math.max(92.0, anchorRadiusPx * 2.5);
					if (dToWound > maxWrapR) {
						return;
					}
					// Support both circular orbiting around the wound AND tight wrap strokes across the wound band!
					double prevA = Math.atan2(prevY - anchorY, prevX - anchorX);
					double currA = Math.atan2(currY - anchorY, currX - anchorX);
					double dA = currA - prevA;
					while (dA > Math.PI) dA -= Math.PI * 2.0;
					while (dA < -Math.PI) dA += Math.PI * 2.0;

					double angularContrib = Math.abs(dA) * Math.max(36.0, anchorRadiusPx * 0.85);
					double crossContrib = Math.abs(currY - anchorY) <= Math.max(54.0, anchorRadiusPx * 1.45)
						? Math.abs(dx) * 0.85
						: 0.0;
					double effectiveWrap = Math.max(angularContrib, crossContrib);
					sweepAccumPx += effectiveWrap;
					visualWrapAngleRad += (float) (Math.abs(dA) > 0.02 ? dA : (dx / Math.max(24.0, anchorRadiusPx)));
					stepProgress01 = Math.min(1.0f, (float) (sweepAccumPx / 108.0));
					if (stepProgress01 >= 0.90f && stepDwellS >= MIN_DWELL_WRAP_S) {
						sweepAccumPx = 0.0;
						emitNextStep(stepKind, 0);
					}
					return;
				}
				// Anchorless fallback (unit tests without screen projection)
				int sign = dx >= 0.0 ? 1 : -1;
				if (Math.abs(dx) >= 1.0) {
					if (lastSweepSign != 0 && sign == lastSweepSign && sweepAccumPx < 18.0) {
						sweepAccumPx += Math.abs(dx) * 0.45;
					} else {
						sweepAccumPx += Math.abs(dx);
					}
					visualWrapAngleRad += (float) (dx * 0.045);
					stepProgress01 = Math.min(1.0f, (float) (sweepAccumPx / 95.0));
					if (stepProgress01 >= 0.85f && stepDwellS >= MIN_DWELL_WRAP_S) {
						lastSweepSign = sign;
						sweepAccumPx = 0.0;
						emitNextStep(stepKind, 0);
					}
				}
			}
			case TORSO_TAMPONADE -> {
				if (hasWoundAnchor && Math.hypot(currX - anchorX, currY - anchorY) > Math.max(96.0, anchorRadiusPx * 2.5)) {
					return;
				}
				stepProgress01 = Math.min(1.0f, stepProgress01 + (float) (dist / 130.0));
				if (stepProgress01 >= 1.0f && stepDwellS >= MIN_DWELL_WRAP_S) {
					emitNextStep(MedicalClientState.STEP_TAMPONADE_STEP, 0);
				}
			}
			case TOURNIQUET -> {
				if (completedSteps < requiredSteps - 1) {
					angleAccumRad += dist / 75.0;
					visualWrapAngleRad += (float) (dist / 45.0);
					stepProgress01 = Math.min(1.0f, (float) (angleAccumRad / Math.PI));
					if (angleAccumRad >= Math.PI && stepDwellS >= MIN_DWELL_WRAP_S) {
						angleAccumRad = 0.0;
						emitNextStep(MedicalClientState.STEP_TOURNIQUET_TURN, 0);
					}
				}
			}
			case CMS_EXTRACT_ONLY, CMS_EXTRACT_AND_STAPLE -> {
				if (!isInStaplePhase()) {
					double speedPxS = dist / dtSec;
					if (speedPxS > CMS_JERK_SPEED_PX_S) {
						hadJerkSlip = true;
						stepProgress01 = Math.max(0.0f, stepProgress01 - 0.28f);
						slipWarningText = "Слишком резко! Пинцет соскользнул — тяните плавнее";
						slipWarningTimerS = 1.6f;
						return;
					}
					double outward = Math.max(0.0, -dy) + Math.abs(dx) * 0.45;
					stepProgress01 = Math.min(1.0f, stepProgress01 + (float) (outward / 140.0));
					if (stepProgress01 >= 1.0f && stepDwellS >= MIN_DWELL_WRAP_S) {
						emitNextStep(MedicalClientState.STEP_CMS_EXTRACT, 0);
					}
				}
			}
			default -> {
			}
		}
	}

	public boolean cancelIfMovementInterrupt(boolean sprintDown, boolean jumpDown) {
		if (!active || mode == null || !mode.isComplex()) {
			return false;
		}
		if (!sprintDown && !jumpDown) {
			return false;
		}
		cancelSession();
		return true;
	}

	public void cancelSession() {
		if (!active) {
			return;
		}
		active = false;
		holdingPointer = false;
		holdStepTimerS = 0.0f;
		stepProgress01 = 0.0f;
		sender.accept(new MedicalSessionRequest(
			MedicalClientState.REQ_CANCEL_PROCEDURE, targetKind, targetId, zone, woundId, itemSlot, itemId
		));
	}

	private void emitNextStep(int stepKind, int paramU8) {
		completedSteps++;
		stepDwellS = 0.0f;
		stepProgress01 = 0.0f;
		playStepSound(stepKind);
		sender.accept(new MedicalActionCommit(sessionId, stepKind, completedSteps, paramU8, zone, woundId));
		if (completedSteps >= requiredSteps) {
			active = false;
		}
	}

	private static void playStepSound(int stepKind) {
		var ev = switch (stepKind) {
			case MedicalClientState.STEP_PLASTER -> MedicalAudioController.FX_PLASTER_STICK;
			case MedicalClientState.STEP_BANDAGE_WRAP, MedicalClientState.STEP_TAMPONADE_STEP -> MedicalAudioController.FX_BANDAGE_WRAP;
			case MedicalClientState.STEP_TOURNIQUET_TURN -> MedicalAudioController.FX_TOURNIQUET_RATCHET;
			case MedicalClientState.STEP_TOURNIQUET_LOCK -> MedicalAudioController.FX_TOURNIQUET_LOCK;
			case MedicalClientState.STEP_SPLINT_STRAP -> MedicalAudioController.FX_SPLINT_VELCRO;
			case MedicalClientState.STEP_IFAK_TICK, MedicalClientState.STEP_IFAK_REVIVE_TICK -> MedicalAudioController.FX_IFAK_ZIP;
			case MedicalClientState.STEP_CMS_EXTRACT -> MedicalAudioController.FX_CMS_FORCEPS;
			case MedicalClientState.STEP_CMS_STAPLE -> MedicalAudioController.FX_CMS_STAPLE;
			default -> null;
		};
		if (ev != null) {
			MedicalAudioController.playTactileFx(ev, 0.72f, 1.0f);
		}
	}

	public boolean isActive() {
		return active;
	}

	public boolean isComplete() {
		return !active && requiredSteps > 0 && completedSteps >= requiredSteps;
	}

	public boolean isComplexActive() {
		return active && mode != null && mode.isComplex();
	}

	public boolean isInStaplePhase() {
		if (mode == MinigameMode.CMS_STAPLE_ONLY) {
			return true;
		}
		return mode == MinigameMode.CMS_EXTRACT_AND_STAPLE && completedSteps >= 1;
	}

	public MinigameMode mode() {
		return mode;
	}

	public String currentHintKey() {
		if (mode == null) {
			return "";
		}
		if (isInStaplePhase()) {
			return "cms_staple";
		}
		return mode.hintKey();
	}

	public int sessionId() {
		return sessionId;
	}

	public BodyZone zone() {
		return zone;
	}

	public int woundId() {
		return woundId;
	}

	public String itemId() {
		return itemId;
	}

	public int completedSteps() {
		return completedSteps;
	}

	public int requiredSteps() {
		return requiredSteps;
	}

	public float stepProgress01() {
		return stepProgress01;
	}

	public float visualWrapAngleRad() {
		return visualWrapAngleRad;
	}

	public float totalProgress01() {
		if (requiredSteps <= 0) {
			return 0.0f;
		}
		return Math.clamp((completedSteps + stepProgress01) / requiredSteps, 0.0f, 1.0f);
	}

	public boolean hadJerkSlip() {
		return hadJerkSlip;
	}

	public String slipWarningText() {
		return slipWarningText;
	}

	public String instructionRu() {
		if (!active || mode == null) {
			return "";
		}
		if (slipWarningText != null) {
			return slipWarningText;
		}
		if (isInStaplePhase()) {
			return "Нажимайте ЛКМ по ране — наложите скобы (" + completedSteps + "/" + requiredSteps + ")";
		}
		return switch (mode) {
			case PLASTER -> "Удерживайте ЛКМ по ране — наклейте пластырь";
			case BANDAGE_WRAP -> "Обматывайте бинт вокруг раны (" + completedSteps + "/" + requiredSteps + ")";
			case TORSO_TAMPONADE -> "Прижимайте и тампонируйте рану (" + completedSteps + "/" + requiredSteps + ")";
			case TOURNIQUET -> completedSteps == requiredSteps - 1
				? "Нажмите ЛКМ — зафиксируйте вороток жгута"
				: "Закручивайте вороток жгута (" + completedSteps + "/" + (requiredSteps - 1) + ")";
			case SPLINT_STRAPS -> "Затяните ремни шины вокруг перелома (" + completedSteps + "/" + requiredSteps + ")";
			case IFAK_HEAL -> "Удерживайте ЛКМ — перевязка и обработка (" + completedSteps + "/" + requiredSteps + ")";
			case IFAK_REVIVE -> "Удерживайте ЛКМ — стабилизация бойца (" + completedSteps + "/" + requiredSteps + ")";
			case CMS_EXTRACT_ONLY, CMS_EXTRACT_AND_STAPLE -> "Плавно тяните осколок пинцетом вверх/в сторону";
			case CMS_STAPLE_ONLY -> "Нажимайте ЛКМ по ране — наложите скобы (" + completedSteps + "/" + requiredSteps + ")";
		};
	}
}
