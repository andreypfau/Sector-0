package com.sector0.client.medical;

import com.sector0.client.audio.MedicalAudioController;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.ProvisionConsumeAction;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Objects;
import java.util.function.Consumer;

/**
 * Evaluates 1st-person hand/item transforms, 3rd-person humanoid body/arm poses for all
 * medical &amp; provision actions ({@code SelfBandage}, {@code SelfInject}, {@code SelfPills},
 * {@code SelfSurgery}, {@code SelfEatDrink}, {@code TreatAllyKneel}, {@code VomitBend}),
 * and drives the on-foot Tarkov-style single/hold RMB provision consumption loop.
 */
public final class MedicalPoseAnimator {
	public record FirstPersonHandOffset(
		float dx,
		float dy,
		float dz,
		float pitchDeg,
		float yawDeg,
		float rollDeg
	) {
		public static final FirstPersonHandOffset ZERO = new FirstPersonHandOffset(0, 0, 0, 0, 0, 0);
	}

	public record ThirdPersonPose(
		boolean crouching,
		float torsoPitchRad,
		float headPitchRad,
		float leftArmPitchRad,
		float leftArmYawRad,
		float rightArmPitchRad,
		float rightArmYawRad
	) {
		public static final ThirdPersonPose NEUTRAL = new ThirdPersonPose(false, 0, 0, 0, 0, 0, 0);
	}

	/**
	 * Tarkov-style on-foot provision consumption loop:
	 * single RMB click runs {@code open -> 1 portion -> close}; holding RMB loops portions
	 * continuously until released or full ({@code 100%}); LMB or sprint cancels immediately.
	 */
	public static final class ProvisionLoopController {
		public enum Phase {
			IDLE,
			OPENING,
			CONSUMING,
			CLOSING
		}

		private static final float CONSUME_AUDIO_FRAC = 0.42f;

		private final Consumer<ClientMessage> sender;
		private Phase phase = Phase.IDLE;
		private int itemSlot = -1;
		private String itemId = "";
		private float phaseTimeS;
		private float renderPhaseTimeS;
		private long lastRenderNs;
		private Phase lastRenderPhase = Phase.IDLE;
		private int lastRenderPortions;
		private int portionsCommitted;
		private int localRemainingCharges = -1;
		private boolean consumeSoundPlayed;

		public ProvisionLoopController(Consumer<ClientMessage> sender) {
			this.sender = Objects.requireNonNull(sender, "sender");
		}

		public static float phaseDurationS(String itemId, Phase phase) {
			if (phase == null || phase == Phase.IDLE) {
				return 0.0f;
			}
			String id = itemId == null ? "" : itemId;
			return switch (phase) {
				case OPENING -> switch (id) {
					case MedicalAssetRegistry.ID_CANTEEN_WATER -> 0.68f;
					case MedicalAssetRegistry.ID_WATER_BOTTLE -> 0.78f;
					case MedicalAssetRegistry.ID_ENERGY_DRINK -> 0.50f;
					case MedicalAssetRegistry.ID_MRE_RATION -> 0.85f;
					case MedicalAssetRegistry.ID_TUSHONKA_CAN -> 0.88f;
					case MedicalAssetRegistry.ID_RATION_BAR -> 0.48f;
					default -> 0.50f;
				};
				case CONSUMING -> switch (id) {
					case MedicalAssetRegistry.ID_CANTEEN_WATER -> 1.35f;
					case MedicalAssetRegistry.ID_WATER_BOTTLE -> 1.85f;
					case MedicalAssetRegistry.ID_ENERGY_DRINK -> 1.00f;
					case MedicalAssetRegistry.ID_MRE_RATION -> 1.40f;
					case MedicalAssetRegistry.ID_TUSHONKA_CAN -> 1.45f;
					case MedicalAssetRegistry.ID_RATION_BAR -> 0.95f;
					default -> 1.10f;
				};
				case CLOSING -> switch (id) {
					case MedicalAssetRegistry.ID_CANTEEN_WATER -> 0.55f;
					case MedicalAssetRegistry.ID_WATER_BOTTLE -> 0.68f;
					case MedicalAssetRegistry.ID_ENERGY_DRINK -> 0.38f;
					case MedicalAssetRegistry.ID_MRE_RATION -> 0.50f;
					case MedicalAssetRegistry.ID_TUSHONKA_CAN -> 0.40f;
					case MedicalAssetRegistry.ID_RATION_BAR -> 0.35f;
					default -> 0.40f;
				};
				default -> 0.0f;
			};
		}

		public static String clipNameFor(String itemId, Phase phase) {
			if (phase == null || phase == Phase.IDLE || itemId == null) {
				return "idle";
			}
			return switch (phase) {
				case OPENING -> switch (itemId) {
					case MedicalAssetRegistry.ID_CANTEEN_WATER, MedicalAssetRegistry.ID_WATER_BOTTLE -> "open_cap";
					case MedicalAssetRegistry.ID_ENERGY_DRINK -> "crack_tab";
					case MedicalAssetRegistry.ID_MRE_RATION -> "tear_open";
					case MedicalAssetRegistry.ID_TUSHONKA_CAN -> "pop_can";
					case MedicalAssetRegistry.ID_RATION_BAR -> "unwrap_quick";
					default -> "idle";
				};
				case CONSUMING -> switch (itemId) {
					case MedicalAssetRegistry.ID_CANTEEN_WATER, MedicalAssetRegistry.ID_WATER_BOTTLE,
						MedicalAssetRegistry.ID_ENERGY_DRINK -> "drink_sip_loop";
					case MedicalAssetRegistry.ID_MRE_RATION, MedicalAssetRegistry.ID_TUSHONKA_CAN -> "eat_spoon_loop";
					case MedicalAssetRegistry.ID_RATION_BAR -> "bite_loop";
					default -> "idle";
				};
				case CLOSING -> switch (itemId) {
					case MedicalAssetRegistry.ID_CANTEEN_WATER, MedicalAssetRegistry.ID_WATER_BOTTLE -> "close_cap";
					case MedicalAssetRegistry.ID_MRE_RATION -> "fold_close";
					default -> "idle";
				};
				default -> "idle";
			};
		}

		public boolean beginOrContinue(
			int slot,
			String itemId,
			boolean rmbJustPressed,
			boolean rmbHeld,
			boolean alreadyFull
		) {
			return beginOrContinue(slot, itemId, rmbJustPressed, rmbHeld, alreadyFull, -1);
		}

		public boolean beginOrContinue(
			int slot,
			String itemId,
			boolean rmbJustPressed,
			boolean rmbHeld,
			boolean alreadyFull,
			int initialCharges
		) {
			if (itemId == null || !MedicalAssetRegistry.isProvisionItem(itemId)) {
				return false;
			}
			if (phase == Phase.IDLE) {
				if (!rmbJustPressed || alreadyFull || initialCharges == 0) {
					return false;
				}
				this.itemSlot = slot;
				this.itemId = itemId;
				this.phase = Phase.OPENING;
				this.phaseTimeS = 0.0f;
				this.renderPhaseTimeS = 0.0f;
				this.lastRenderNs = 0L;
				this.lastRenderPhase = Phase.OPENING;
				this.lastRenderPortions = 0;
				this.portionsCommitted = 0;
				this.localRemainingCharges = initialCharges > 0 ? initialCharges : -1;
				this.consumeSoundPlayed = false;
				playOpenSound(itemId);
				sender.accept(new ProvisionConsumeAction(MedicalClientState.PROV_START, slot, itemId));
				return true;
			}
			return rmbHeld || phase != Phase.IDLE;
		}

		public void tick(
			float dtSec,
			boolean rmbHeld,
			boolean lmbPressed,
			boolean sprintDown,
			boolean statFullOrEmptyItem
		) {
			if (phase == Phase.IDLE || !Float.isFinite(dtSec) || dtSec <= 0.0f) {
				return;
			}
			// Running/sprinting is allowed while eating & drinking; only explicit LMB interrupts.
			if (lmbPressed) {
				cancel();
				return;
			}
			phaseTimeS += dtSec;
			switch (phase) {
				case OPENING -> {
					if (phaseTimeS >= phaseDurationS(itemId, Phase.OPENING)) {
						phase = Phase.CONSUMING;
						phaseTimeS = 0.0f;
						renderPhaseTimeS = 0.0f;
						lastRenderNs = 0L;
						consumeSoundPlayed = false;
					}
				}
				case CONSUMING -> {
					float portionDur = phaseDurationS(itemId, Phase.CONSUMING);
					if (!consumeSoundPlayed && phaseTimeS >= portionDur * CONSUME_AUDIO_FRAC) {
						consumeSoundPlayed = true;
						playConsumeSound(itemId);
					}
					if (phaseTimeS >= portionDur) {
						if (!consumeSoundPlayed) {
							playConsumeSound(itemId);
						}
						phaseTimeS = 0.0f;
						renderPhaseTimeS = 0.0f;
						lastRenderNs = 0L;
						consumeSoundPlayed = false;
						portionsCommitted++;
						if (localRemainingCharges > 0) {
							localRemainingCharges--;
						}
						sender.accept(new ProvisionConsumeAction(
							MedicalClientState.PROV_COMMIT_PORTION, itemSlot, itemId
						));
						if (!rmbHeld || statFullOrEmptyItem || localRemainingCharges == 0) {
							enterClosing();
						}
					}
				}
				case CLOSING -> {
					if (phaseTimeS >= phaseDurationS(itemId, Phase.CLOSING)) {
						resetSilent();
					}
				}
				default -> {
				}
			}
		}

		/**
		 * Advances smooth display-rate phase timing monotonically from the 20 Hz tick state without
		 * ever stepping backward or overshooting the active phase duration.
		 */
		public float stepRenderFrame(long nowNs) {
			if (phase == Phase.IDLE) {
				renderPhaseTimeS = 0.0f;
				lastRenderNs = 0L;
				lastRenderPhase = Phase.IDLE;
				return 0.0f;
			}
			float dur = Math.max(0.05f, currentPhaseDurationS());
			if (lastRenderNs == 0L || phase != lastRenderPhase || portionsCommitted != lastRenderPortions) {
				lastRenderPhase = phase;
				lastRenderPortions = portionsCommitted;
				lastRenderNs = nowNs;
				renderPhaseTimeS = Math.clamp(phaseTimeS, 0.0f, dur);
				return renderPhaseTimeS;
			}
			float dt = nowNs > lastRenderNs
				? Math.clamp((nowNs - lastRenderNs) * 1e-9f, 0.0f, 0.05f)
				: 0.0f;
			lastRenderNs = Math.max(lastRenderNs, nowNs);
			float hi = Math.min(dur, Math.max(renderPhaseTimeS, phaseTimeS + 0.06f));
			float candidate = Math.max(renderPhaseTimeS + dt, phaseTimeS);
			renderPhaseTimeS = Math.clamp(Math.min(candidate, hi), renderPhaseTimeS, dur);
			return renderPhaseTimeS;
		}

		private void enterClosing() {
			phase = Phase.CLOSING;
			phaseTimeS = 0.0f;
			renderPhaseTimeS = 0.0f;
			lastRenderNs = 0L;
			playCloseSound(itemId);
		}

		public void cancel() {
			if (phase == Phase.IDLE) {
				return;
			}
			int s = itemSlot;
			String id = itemId;
			resetSilent();
			sender.accept(new ProvisionConsumeAction(MedicalClientState.PROV_CANCEL, s, id));
		}

		public void resetSilent() {
			phase = Phase.IDLE;
			itemSlot = -1;
			itemId = "";
			phaseTimeS = 0.0f;
			renderPhaseTimeS = 0.0f;
			lastRenderNs = 0L;
			lastRenderPhase = Phase.IDLE;
			lastRenderPortions = 0;
			portionsCommitted = 0;
			localRemainingCharges = -1;
			consumeSoundPlayed = false;
		}

		public boolean isActive() {
			return phase != Phase.IDLE;
		}

		public Phase phase() {
			return phase;
		}

		public int itemSlot() {
			return itemSlot;
		}

		public String itemId() {
			return itemId;
		}

		public float phaseTimeS() {
			return phaseTimeS;
		}

		public float renderPhaseTimeS() {
			return lastRenderNs == 0L ? phaseTimeS : renderPhaseTimeS;
		}

		public float currentPhaseDurationS() {
			return phaseDurationS(itemId, phase);
		}

		public int portionsCommitted() {
			return portionsCommitted;
		}

		public int localRemainingCharges() {
			return localRemainingCharges;
		}

		public String activeClipName() {
			return clipNameFor(itemId, phase);
		}

		private static void playOpenSound(String id) {
			var ev = switch (id) {
				case MedicalAssetRegistry.ID_CANTEEN_WATER, MedicalAssetRegistry.ID_WATER_BOTTLE -> MedicalAudioController.FX_CANTEEN_OPEN;
				case MedicalAssetRegistry.ID_TUSHONKA_CAN, MedicalAssetRegistry.ID_ENERGY_DRINK -> MedicalAudioController.FX_CAN_POP;
				default -> MedicalAudioController.FX_MRE_TEAR;
			};
			MedicalAudioController.playTactileFx(ev, 0.72f, 1.0f);
		}

		private static void playConsumeSound(String id) {
			float pitch = 0.95f + ((System.nanoTime() >>> 8) & 0xF) * (0.10f / 15.0f);
			MedicalAudioController.playTactileFx(
				MedicalAssetRegistry.isDrinkProvision(id)
					? MedicalAudioController.FX_DRINK_SIP
					: MedicalAudioController.FX_EAT_BITE,
				0.78f, pitch
			);
		}

		private static void playCloseSound(String id) {
			if (MedicalAssetRegistry.ID_CANTEEN_WATER.equals(id)
				|| MedicalAssetRegistry.ID_WATER_BOTTLE.equals(id)) {
				MedicalAudioController.playTactileFx(MedicalAudioController.FX_CANTEEN_OPEN, 0.56f, 0.88f);
			} else if (MedicalAssetRegistry.ID_MRE_RATION.equals(id)) {
				MedicalAudioController.playTactileFx(MedicalAudioController.FX_MRE_TEAR, 0.52f, 0.82f);
			}
		}
	}

	private MedicalPoseAnimator() {
	}

	/**
	 * Lightweight client-side 1st-person active medical usage animation controller
	 * (syringe injection into left forearm, blister pill swallow, quick bandage wrap finish).
	 */
	public static final class FirstPersonUseAnimController {
		public enum Kind {
			NONE,
			SYRINGE_INJECT,
			PILL_SWALLOW,
			BANDAGE_FINISH
		}

		public static final float INJECT_DURATION_S = 1.65f;
		public static final float INJECT_CAP_POP_PROGRESS = 0.08f;
		public static final float INJECT_CONTACT_PROGRESS = 0.34f;
		private static final float PILLS_DURATION_S = 1.25f;
		private static final float BANDAGE_DURATION_S = 1.45f;
		private static final float HEAVY_TRAUMA_DURATION_S = 1.65f;

		private Kind kind = Kind.NONE;
		private String itemId = "";
		private float elapsedS;
		private float durationS;
		private float startDoseFrac01 = 1.0f;
		private boolean capPopSoundPlayed;
		private boolean jabSoundPlayed;
		private boolean midCuePlayed;
		private int poppedBlisterMask;
		private int remainingBlisterMask = -1;
		private long lastFrameNs;

		public void triggerInject(String syringeItemId) {
			triggerInject(syringeItemId, 1.0f);
		}

		public void triggerInject(String syringeItemId, float doseFrac01) {
			if (syringeItemId == null || syringeItemId.isBlank()) {
				return;
			}
			this.kind = Kind.SYRINGE_INJECT;
			this.itemId = syringeItemId;
			this.elapsedS = 0.0f;
			this.durationS = INJECT_DURATION_S;
			this.startDoseFrac01 = Math.clamp(Float.isFinite(doseFrac01) ? doseFrac01 : 1.0f, 0.25f, 1.0f);
			this.capPopSoundPlayed = false;
			this.jabSoundPlayed = false;
			this.poppedBlisterMask = 0;
			this.remainingBlisterMask = -1;
			this.lastFrameNs = System.nanoTime();
		}

		public void triggerPills(String blisterItemId) {
			triggerPills(blisterItemId, 0, -1);
		}

		public void triggerPills(String blisterItemId, int poppedMask, int remainingMask) {
			if (blisterItemId == null || blisterItemId.isBlank()) {
				return;
			}
			this.kind = Kind.PILL_SWALLOW;
			this.itemId = blisterItemId;
			this.elapsedS = 0.0f;
			this.durationS = PILLS_DURATION_S;
			this.startDoseFrac01 = 1.0f;
			this.jabSoundPlayed = false;
			this.midCuePlayed = false;
			this.poppedBlisterMask = poppedMask & 0x3F;
			this.remainingBlisterMask = remainingMask;
			this.lastFrameNs = System.nanoTime();
		}

		public void triggerBandage(String traumaItemId) {
			if (traumaItemId == null || traumaItemId.isBlank()) {
				return;
			}
			this.kind = Kind.BANDAGE_FINISH;
			this.itemId = traumaItemId;
			this.elapsedS = 0.0f;
			boolean heavy = MedicalAssetRegistry.ID_TOURNIQUET_CAT.equals(traumaItemId)
				|| MedicalAssetRegistry.ID_ALU_SPLINT.equals(traumaItemId)
				|| MedicalAssetRegistry.ID_CMS_KIT.equals(traumaItemId);
			this.durationS = heavy ? HEAVY_TRAUMA_DURATION_S : BANDAGE_DURATION_S;
			this.startDoseFrac01 = 1.0f;
			this.jabSoundPlayed = false;
			this.midCuePlayed = false;
			this.poppedBlisterMask = 0;
			this.remainingBlisterMask = -1;
			this.lastFrameNs = System.nanoTime();
		}

		public void clear() {
			this.kind = Kind.NONE;
			this.itemId = "";
			this.elapsedS = 0.0f;
			this.durationS = 0.0f;
			this.startDoseFrac01 = 1.0f;
			this.capPopSoundPlayed = false;
			this.jabSoundPlayed = false;
			this.midCuePlayed = false;
			this.poppedBlisterMask = 0;
			this.remainingBlisterMask = -1;
			this.lastFrameNs = 0L;
		}

		public void stepFrame() {
			if (kind == Kind.NONE) {
				return;
			}
			long now = System.nanoTime();
			float dt = lastFrameNs == 0L ? 0.016f : Math.clamp((now - lastFrameNs) * 1e-9f, 0.0f, 0.05f);
			lastFrameNs = now;
			step(dt);
		}

		public void step(float dtSec) {
			if (kind == Kind.NONE || !Float.isFinite(dtSec) || dtSec <= 0.0f) {
				return;
			}
			elapsedS += dtSec;
			if (elapsedS >= durationS) {
				clear();
			}
		}

		public boolean isActive() {
			return kind != Kind.NONE && durationS > 0.0f;
		}

		public Kind kind() {
			return kind;
		}

		public String itemId() {
			return itemId;
		}

		public float elapsedS() {
			return elapsedS;
		}

		public float progress01() {
			if (!isActive()) {
				return 0.0f;
			}
			return Math.clamp(elapsedS / durationS, 0.0f, 1.0f);
		}

		public float startDoseFrac01() {
			return startDoseFrac01;
		}

		public boolean jabSoundPlayed() {
			return jabSoundPlayed;
		}

		public int poppedBlisterMask() {
			return poppedBlisterMask;
		}

		public int remainingBlisterMask() {
			return remainingBlisterMask;
		}

		/**
		 * Returns {@code true} exactly once when the off-hand pops the syringe safety cap
		 * ({@code progress01 >= 0.08}) so {@code FX_SYRINGE_CAP_POP} plays cleanly.
		 */
		public boolean consumeCapPopIfReached() {
			if (kind != Kind.SYRINGE_INJECT || capPopSoundPlayed || progress01() < INJECT_CAP_POP_PROGRESS) {
				return false;
			}
			capPopSoundPlayed = true;
			return true;
		}

		/**
		 * Returns {@code true} exactly once when the syringe needle reaches forearm contact
		 * ({@code progress01 >= 0.34}) so audio + camera kick fire at physical impact.
		 */
		public boolean consumeJabImpactIfReached() {
			if (kind != Kind.SYRINGE_INJECT || jabSoundPlayed || progress01() < INJECT_CONTACT_PROGRESS) {
				return false;
			}
			jabSoundPlayed = true;
			return true;
		}

		/**
		 * Returns {@code true} once at the mid-action tactile contact cue (pill swallow or trauma lock/wrap).
		 */
		public boolean consumeMidCueIfReached(float threshold01) {
			if (!isActive() || midCuePlayed || progress01() < threshold01) {
				return false;
			}
			midCuePlayed = true;
			return true;
		}

		/**
		 * Maps each trauma item's active {@code BANDAGE_FINISH} progress {@code [0..1]} onto its real
		 * multi-phase Bedrock {@code .animation.json} clip name and normalized clip progress.
		 */
		public static String resolveTraumaPhaseClip(String itemId, float progress01) {
			float p = Math.clamp(Float.isFinite(progress01) ? progress01 : 0.0f, 0.0f, 1.0f);
			if (itemId == null) {
				return "idle_hand";
			}
			return switch (itemId) {
				case MedicalAssetRegistry.ID_FIELD_PLASTER -> p < 0.42f ? "peel_open" : "press_apply";
				case MedicalAssetRegistry.ID_ASEPTIC_BANDAGE -> p < 0.30f ? "tear_pouch" : "unwrap_step";
				case MedicalAssetRegistry.ID_TOURNIQUET_CAT -> p < 0.30f ? "deploy_loop" : (p < 0.76f ? "twist_turn" : "lock_clip");
				case MedicalAssetRegistry.ID_ALU_SPLINT -> p < 0.36f ? "unfold" : (p < 0.58f ? "fasten_strap_1" : (p < 0.80f ? "fasten_strap_2" : "fasten_strap_3"));
				case MedicalAssetRegistry.ID_IFAK_MEDKIT -> p < 0.34f ? "open_pouch" : "dab_loop";
				case MedicalAssetRegistry.ID_CMS_KIT -> p < 0.28f ? "open_case" : (p < 0.62f ? "forceps_grip" : "staple_click");
				default -> "idle_hand";
			};
		}

		public static float resolveTraumaPhaseLocalU(String itemId, float progress01) {
			float p = Math.clamp(Float.isFinite(progress01) ? progress01 : 0.0f, 0.0f, 1.0f);
			if (itemId == null) {
				return p;
			}
			return switch (itemId) {
				case MedicalAssetRegistry.ID_FIELD_PLASTER -> p < 0.42f ? (p / 0.42f) : ((p - 0.42f) / 0.58f);
				case MedicalAssetRegistry.ID_ASEPTIC_BANDAGE -> p < 0.30f ? (p / 0.30f) : ((p - 0.30f) / 0.70f);
				case MedicalAssetRegistry.ID_TOURNIQUET_CAT -> p < 0.30f ? (p / 0.30f) : (p < 0.76f ? ((p - 0.30f) / 0.46f) : ((p - 0.76f) / 0.24f));
				case MedicalAssetRegistry.ID_ALU_SPLINT -> p < 0.36f ? (p / 0.36f) : (p < 0.58f ? ((p - 0.36f) / 0.22f) : (p < 0.80f ? ((p - 0.58f) / 0.22f) : ((p - 0.80f) / 0.20f)));
				case MedicalAssetRegistry.ID_IFAK_MEDKIT -> p < 0.34f ? (p / 0.34f) : ((p - 0.34f) / 0.66f);
				case MedicalAssetRegistry.ID_CMS_KIT -> p < 0.28f ? (p / 0.28f) : (p < 0.62f ? ((p - 0.28f) / 0.34f) : ((p - 0.62f) / 0.38f));
				default -> p;
			};
		}

		public String activeClipName() {
			return switch (kind) {
				case SYRINGE_INJECT -> "uncap_inject";
				case PILL_SWALLOW -> "pop_cells";
				case BANDAGE_FINISH -> resolveTraumaPhaseClip(itemId, progress01());
				default -> "idle";
			};
		}
	}

	/**
	 * Procedural 4-phase syringe bone choreography driven directly from {@code progress01}:
	 * <ul>
	 *   <li>{@code 0.00..0.22}: slide {@code cap} off {@code -Z} and hide ({@code scale = 0}).</li>
	 *   <li>{@code 0.22..0.36}: cap hidden, plunger &amp; liquid held at {@code startDoseFrac01} during plunge.</li>
	 *   <li>{@code 0.36..0.78}: {@code plunger} depresses smoothly to {@code -2.18} while {@code liquid_col} drains to {@code 0.04}.</li>
	 *   <li>{@code 0.78..1.00}: empty syringe extracts cleanly.</li>
	 * </ul>
	 */
	public static Map<String, BoneMotion> computeSyringeInjectBoneMotions(float progress01, float startDoseFrac01) {
		float p = Math.clamp(Float.isFinite(progress01) ? progress01 : 0.0f, 0.0f, 1.0f);
		float dose = Math.clamp(Float.isFinite(startDoseFrac01) ? startDoseFrac01 : 1.0f, 0.25f, 1.0f);

		BoneMotion capMotion;
		if (p < 0.05f) {
			capMotion = BoneMotion.ZERO;
		} else if (p < 0.24f) {
			// Match HeldItemPoseLibrary [0..0.24] left-hand cap pop so cap slides cleanly off needle & arcs away
			float c = (p - 0.05f) / 0.19f;
			float ce = c * c * (3.0f - 2.0f * c);
			capMotion = new BoneMotion(
				0.55f * ce,
				-0.95f * ce * ce,
				-3.10f * ce,
				(float) Math.toRadians(34.0f * ce),
				(float) Math.toRadians(20.0f * ce),
				(float) Math.toRadians(24.0f * ce)
			);
		} else {
			capMotion = BoneMotion.ofTranslateScale(0.0f, 0.0f, -3.20f, 0.0f, 0.0f, 0.0f);
		}

		float startPlungerDz = -(1.0f - dose) * 2.24f;
		float endPlungerDz = -2.18f;
		// Match plunger push [0.36..0.78] with a brief 0.78..0.82 settle hold before needle extraction
		float drainU = Math.clamp((p - 0.36f) / 0.42f, 0.0f, 1.0f);
		float drainEase = drainU * drainU * (3.0f - 2.0f * drainU);
		float plungerDz = startPlungerDz + (endPlungerDz - startPlungerDz) * drainEase;
		float liquidScaleZ = Math.max(0.04f, dose + (0.04f - dose) * drainEase);

		return Map.of(
			"cap", capMotion,
			"plunger", new BoneMotion(0.0f, 0.0f, plungerDz, 0.0f, 0.0f, 0.0f),
			"liquid_col", BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 1.0f, 1.0f, liquidScaleZ)
		);
	}

	public static FirstPersonHandOffset computeFirstPersonUseOffset(
		FirstPersonUseAnimController.Kind kind,
		float progress01
	) {
		float p = Math.clamp(Float.isFinite(progress01) ? progress01 : 0.0f, 0.0f, 1.0f);
		return switch (kind) {
			case SYRINGE_INJECT -> {
				// 0.00..0.32 bring syringe across toward left forearm; 0.32..0.78 plunge & hold; 0.78..1.00 retract cleanly.
				float approach = p < 0.32f ? (p / 0.32f) : (p > 0.78f ? (1.0f - (p - 0.78f) / 0.22f) : 1.0f);
				float smooth = approach * approach * (3.0f - 2.0f * approach);
				float plunge = (p >= 0.32f && p <= 0.78f)
					? (float) Math.sin(((p - 0.32f) / 0.46f) * Math.PI)
					: 0.0f;
				yield new FirstPersonHandOffset(
					-0.24f * smooth - 0.05f * plunge,
					0.10f * smooth - 0.06f * plunge,
					0.08f * smooth - 0.05f * plunge,
					-28.0f * smooth - 14.0f * plunge,
					32.0f * smooth,
					-38.0f * smooth - 10.0f * plunge
				);
			}
			case PILL_SWALLOW -> {
				float arc = (float) Math.sin(p * Math.PI);
				yield new FirstPersonHandOffset(
					-0.22f * arc,
					0.24f * arc,
					0.14f * arc,
					-46.0f * arc,
					22.0f * arc,
					-18.0f * arc
				);
			}
			case BANDAGE_FINISH -> {
				float wave = (float) Math.sin(p * Math.PI * 3.0);
				float env = (float) Math.sin(p * Math.PI);
				yield new FirstPersonHandOffset(
					-0.14f * env + 0.05f * wave * env,
					0.08f * env,
					0.05f * env,
					-14.0f * env,
					18.0f * env,
					-12.0f * wave * env
				);
			}
			default -> FirstPersonHandOffset.ZERO;
		};
	}

	/**
	 * Animates ONLY the exact popped cells of a blister pack while keeping all previously consumed cells
	 * hidden ({@code scale = 0}) and matching {@link MedicalAssetRegistry#buildBlisterStateBoneMotions}
	 * seamlessly at completion so consumed pills never pop back on returning to idle.
	 */
	public static Map<String, BoneMotion> computeBlisterPopBoneMotions(
		String itemId,
		int poppedMask,
		int remainingMask,
		float progress01
	) {
		int totalCells = MedicalAssetRegistry.ID_ANALGIN_BLISTER.equals(itemId)
			? 6
			: (MedicalAssetRegistry.ID_CHARCOAL_BLISTER.equals(itemId) ? 4 : 0);
		if (totalCells == 0) {
			return Map.of();
		}
		float p = Math.clamp(Float.isFinite(progress01) ? progress01 : 0.0f, 0.0f, 1.0f);
		int fullMask = (1 << totalCells) - 1;
		int cleanRem = (remainingMask >= 0 ? remainingMask : fullMask) & fullMask;
		int cleanPop = poppedMask & fullMask;
		// Hide every cell that was already empty before this pop (neither remaining nor actively popping).
		Map<String, BoneMotion> out = new LinkedHashMap<>(
			MedicalAssetRegistry.buildBlisterStateBoneMotions(itemId, cleanRem | cleanPop)
		);
		float popPhase = smoothstep01(p / 0.55f);
		for (int i = 0; i < totalCells; i++) {
			if ((cleanPop & (1 << i)) == 0) {
				continue;
			}
			int k = i + 1;
			if (p >= 0.55f) {
				out.put("pill_" + k, BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));
				out.put("dome_" + k, BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 1.0f, 0.42f, 1.0f));
				out.put("foil_tear_" + k, new BoneMotion(0.0f, 0.0f, 0.0f, (float) Math.toRadians(120.0f), 0.0f, 0.0f));
			} else {
				float sideDir = (i % 2 == 0) ? -1.0f : 1.0f;
				out.put("dome_" + k, BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 1.0f, 1.0f - 0.58f * popPhase, 1.0f));
				out.put("foil_tear_" + k, new BoneMotion(0.0f, 0.0f, 0.0f, (float) Math.toRadians(120.0f * popPhase), 0.0f, 0.0f));
				out.put("pill_" + k, new BoneMotion(
					sideDir * 0.15f * popPhase,
					-2.40f * popPhase * popPhase,
					0.18f * popPhase,
					(float) Math.toRadians(-85.0f * popPhase),
					(float) Math.toRadians(-40.0f * popPhase),
					(float) Math.toRadians(sideDir * 35.0f * popPhase)
				));
			}
		}
		return out;
	}

	public static FirstPersonHandOffset computeFirstPersonProvisionOffset(
		ProvisionLoopController.Phase phase,
		float phaseTimeS,
		boolean isDrink
	) {
		return computeFirstPersonProvisionOffset(
			isDrink ? MedicalAssetRegistry.ID_WATER_BOTTLE : MedicalAssetRegistry.ID_MRE_RATION,
			phase,
			phaseTimeS
		);
	}

	public static FirstPersonHandOffset computeFirstPersonProvisionOffset(
		String itemId,
		ProvisionLoopController.Phase phase,
		float phaseTimeS
	) {
		if (phase == null || phase == ProvisionLoopController.Phase.IDLE) {
			return FirstPersonHandOffset.ZERO;
		}
		String id = itemId == null ? "" : itemId;
		float t = Float.isFinite(phaseTimeS) ? Math.max(0.0f, phaseTimeS) : 0.0f;
		float dur = Math.max(0.05f, ProvisionLoopController.phaseDurationS(id, phase));
		float u = Math.clamp(t / dur, 0.0f, 1.0f);

		boolean isDrink = MedicalAssetRegistry.isDrinkProvision(id);
		boolean isBar = MedicalAssetRegistry.ID_RATION_BAR.equals(id);
		boolean isTushonka = MedicalAssetRegistry.ID_TUSHONKA_CAN.equals(id);

		// Continuous shared ready pose at OPENING end == CONSUMING start/end == CLOSING start.
		float rDx;
		float rDy;
		float rDz;
		float rPitch;
		float rYaw;
		float rRoll;
		if (isDrink) {
			rDx = -0.17f; rDy = 0.04f; rDz = 0.02f; rPitch = -6.0f; rYaw = 18.0f; rRoll = -6.0f;
		} else if (isBar) {
			rDx = -0.18f; rDy = 0.08f; rDz = 0.03f; rPitch = -10.0f; rYaw = 22.0f; rRoll = -8.0f;
		} else if (isTushonka) {
			rDx = -0.22f; rDy = 0.06f; rDz = 0.02f; rPitch = -18.0f; rYaw = 16.0f; rRoll = -4.0f;
		} else {
			rDx = -0.22f; rDy = 0.01f; rDz = 0.01f; rPitch = -12.0f; rYaw = 16.0f; rRoll = -4.0f;
		}

		return switch (phase) {
			case OPENING -> {
				float raise = smoothstep01(u / 0.35f);
				float w = (float) Math.sin(u * Math.PI);
				float exDx = 0.0f;
				float exDy = 0.0f;
				float exDz = 0.0f;
				float exPitch = 0.0f;
				float exRoll = 0.0f;
				if (MedicalAssetRegistry.ID_ENERGY_DRINK.equals(id)) {
					float snap = bump01(u, 0.25f, 0.65f);
					exDy = -0.014f * snap;
					exPitch = 6.0f * snap;
				} else if (isDrink) {
					exDy = 0.008f * w;
					exRoll = 3.0f * (float) Math.sin(u * Math.PI * 3.0) * w;
				} else if (isBar) {
					exDz = -0.012f * w;
					exRoll = 3.5f * w;
				} else if (isTushonka) {
					exDy = -0.014f * w;
					exPitch = -3.0f * w;
				} else {
					exDx = 0.012f * w;
					exRoll = 5.5f * w;
				}
				yield new FirstPersonHandOffset(
					rDx * raise + exDx,
					rDy * raise + exDy,
					rDz * raise + exDz,
					rPitch * raise + exPitch,
					rYaw * raise,
					rRoll * raise + exRoll
				);
			}
			case CONSUMING -> {
				if (isDrink) {
					boolean isWaterBottle = MedicalAssetRegistry.ID_WATER_BOTTLE.equals(id);
					float lift = smoothEnvelope(u, 0.0f, 0.26f, 0.74f, 1.0f);
					float gulpU = Math.clamp((u - 0.22f) / 0.56f, 0.0f, 1.0f);
					float gulpFreq = isWaterBottle ? 2.0f : 3.0f;
					float gulp = (float) Math.sin(gulpU * Math.PI * gulpFreq) * (float) Math.sin(gulpU * Math.PI);
					float gulpAmpY = isWaterBottle ? 0.008f : 0.012f;
					float gulpAmpPitch = isWaterBottle ? 4.2f : 6.0f;
					float gulpAmpRoll = isWaterBottle ? 1.8f : 2.5f;
					yield new FirstPersonHandOffset(
						rDx - 0.09f * lift,
						rDy + 0.13f * lift + gulpAmpY * gulp,
						rDz + 0.05f * lift,
						rPitch - 44.0f * lift - gulpAmpPitch * gulp,
						rYaw + 6.0f * lift,
						rRoll - 10.0f * lift - gulpAmpRoll * gulp
					);
				}
				if (isBar) {
					float lift = smoothEnvelope(u, 0.0f, 0.26f, 0.68f, 1.0f);
					float chomp = bump01(u, 0.42f, 0.64f);
					yield new FirstPersonHandOffset(
						rDx - 0.08f * lift,
						rDy + 0.13f * lift - 0.012f * chomp,
						rDz + 0.05f * lift + 0.012f * chomp,
						rPitch - 16.0f * lift + 10.0f * chomp,
						rYaw + 4.0f * lift,
						rRoll - 8.0f * lift
					);
				}
				// Spoon-eaten rations stay steady in foreground while left hand scoops food to mouth.
				float dip = bump01(u, 0.08f, 0.42f);
				float chew = bump01(u, 0.52f, 0.88f);
				yield new FirstPersonHandOffset(
					rDx + 0.008f * dip,
					rDy - 0.016f * dip + 0.010f * chew,
					rDz,
					rPitch - 4.5f * dip + 2.5f * chew,
					rYaw,
					rRoll - 2.0f * dip
				);
			}
			case CLOSING -> {
				boolean hasCloseClip = MedicalAssetRegistry.ID_CANTEEN_WATER.equals(id)
					|| MedicalAssetRegistry.ID_WATER_BOTTLE.equals(id)
					|| MedicalAssetRegistry.ID_MRE_RATION.equals(id);
				float k = hasCloseClip ? (1.0f - smoothstep01((u - 0.52f) / 0.48f)) : (1.0f - smoothstep01(u));
				float settle = hasCloseClip ? bump01(u, 0.08f, 0.52f) : 0.0f;
				float exPitch = MedicalAssetRegistry.ID_MRE_RATION.equals(id) ? -4.0f * settle : 0.0f;
				float exRoll = (isDrink && hasCloseClip)
					? 2.5f * settle * (float) Math.sin(u * Math.PI * 4.0)
					: 0.0f;
				yield new FirstPersonHandOffset(
					rDx * k,
					rDy * k,
					rDz * k,
					rPitch * k + exPitch,
					rYaw * k,
					rRoll * k + exRoll
				);
			}
			default -> FirstPersonHandOffset.ZERO;
		};
	}

	private static float smoothstep01(float x) {
		float c = Math.clamp(Float.isFinite(x) ? x : 0.0f, 0.0f, 1.0f);
		return c * c * (3.0f - 2.0f * c);
	}

	private static float bump01(float u, float start, float end) {
		if (u <= start || u >= end || end <= start) {
			return 0.0f;
		}
		float s = (u - start) / (end - start);
		return (float) Math.sin(s * Math.PI);
	}

	private static float smoothEnvelope(float u, float riseStart, float riseEnd, float fallStart, float fallEnd) {
		if (u <= riseStart || u >= fallEnd) {
			return 0.0f;
		}
		if (u < riseEnd) {
			return smoothstep01((u - riseStart) / Math.max(1e-4f, riseEnd - riseStart));
		}
		if (u > fallStart) {
			return 1.0f - smoothstep01((u - fallStart) / Math.max(1e-4f, fallEnd - fallStart));
		}
		return 1.0f;
	}

	public static ThirdPersonPose computeThirdPersonPose(
		int animKind,
		float animTimeS,
		float targetYawOffsetRad
	) {
		float t = Float.isFinite(animTimeS) ? Math.max(0.0f, animTimeS) : 0.0f;
		float yawOff = Float.isFinite(targetYawOffsetRad) ? Math.clamp(targetYawOffsetRad, -1.2f, 1.2f) : 0.0f;
		float wave = (float) Math.sin(t * 5.2f);
		return switch (animKind) {
			case MedicalClientState.ANIM_SELF_BANDAGE -> new ThirdPersonPose(
				false, 0.10f, 0.32f,
				-0.95f + wave * 0.12f, 0.45f,
				-1.05f - wave * 0.14f, -0.48f
			);
			case MedicalClientState.ANIM_SELF_INJECT -> new ThirdPersonPose(
				false, 0.06f, 0.28f,
				-0.85f, 0.35f,
				-1.15f + wave * 0.08f, -0.55f
			);
			case MedicalClientState.ANIM_SELF_PILLS -> new ThirdPersonPose(
				false, -0.08f, -0.22f,
				-0.45f, 0.15f,
				-1.55f + wave * 0.06f, -0.35f
			);
			case MedicalClientState.ANIM_SELF_SURGERY -> new ThirdPersonPose(
				true, 0.24f, 0.48f,
				-1.10f + wave * 0.05f, 0.40f,
				-1.15f - wave * 0.06f, -0.42f
			);
			case MedicalClientState.ANIM_SELF_EAT_DRINK -> new ThirdPersonPose(
				false, -0.04f, -0.15f + wave * 0.05f,
				-0.30f, 0.10f,
				-1.45f + wave * 0.10f, -0.32f
			);
			case MedicalClientState.ANIM_TREAT_ALLY_KNEEL -> new ThirdPersonPose(
				true, 0.28f, 0.36f,
				-1.08f + wave * 0.10f, 0.22f + yawOff * 0.5f,
				-1.14f - wave * 0.10f, -0.22f + yawOff * 0.5f
			);
			case MedicalClientState.ANIM_VOMIT_BEND -> {
				float env = (float) Math.sin(Math.min(1.0f, t / 1.8f) * Math.PI);
				float pitchRad = (float) Math.toRadians(38.0f * Math.max(0.25f, env));
				yield new ThirdPersonPose(
					true, pitchRad, pitchRad * 0.75f,
					-0.65f, 0.15f,
					-0.65f, -0.15f
				);
			}
			default -> ThirdPersonPose.NEUTRAL;
		};
	}
}
