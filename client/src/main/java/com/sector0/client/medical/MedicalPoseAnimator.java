package com.sector0.client.medical;

import com.sector0.client.audio.MedicalAudioController;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.ProvisionConsumeAction;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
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

		private static final float OPEN_DURATION_S = 0.45f;
		private static final float PORTION_DURATION_S = 1.15f;
		private static final float CLOSE_DURATION_S = 0.35f;

		private final Consumer<ClientMessage> sender;
		private Phase phase = Phase.IDLE;
		private int itemSlot = -1;
		private String itemId = "";
		private float phaseTimeS;
		private int portionsCommitted;

		public ProvisionLoopController(Consumer<ClientMessage> sender) {
			this.sender = Objects.requireNonNull(sender, "sender");
		}

		public boolean beginOrContinue(
			int slot,
			String itemId,
			boolean rmbJustPressed,
			boolean rmbHeld,
			boolean alreadyFull
		) {
			if (itemId == null || !MedicalAssetRegistry.isProvisionItem(itemId)) {
				return false;
			}
			if (phase == Phase.IDLE) {
				if (!rmbJustPressed || alreadyFull) {
					return false;
				}
				this.itemSlot = slot;
				this.itemId = itemId;
				this.phase = Phase.OPENING;
				this.phaseTimeS = 0.0f;
				this.portionsCommitted = 0;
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
			if (lmbPressed || sprintDown) {
				cancel();
				return;
			}
			phaseTimeS += dtSec;
			switch (phase) {
				case OPENING -> {
					if (phaseTimeS >= OPEN_DURATION_S) {
						phase = Phase.CONSUMING;
						phaseTimeS = 0.0f;
					}
				}
				case CONSUMING -> {
					if (phaseTimeS >= PORTION_DURATION_S) {
						phaseTimeS = 0.0f;
						portionsCommitted++;
						playConsumeSound(itemId);
						sender.accept(new ProvisionConsumeAction(
							MedicalClientState.PROV_COMMIT_PORTION, itemSlot, itemId
						));
						if (!rmbHeld || statFullOrEmptyItem) {
							phase = Phase.CLOSING;
						}
					}
				}
				case CLOSING -> {
					if (phaseTimeS >= CLOSE_DURATION_S) {
						resetSilent();
					}
				}
				default -> {
				}
			}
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
			portionsCommitted = 0;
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

		public int portionsCommitted() {
			return portionsCommitted;
		}

		public String activeClipName() {
			if (phase == Phase.IDLE) {
				return "idle";
			}
			boolean drink = MedicalAssetRegistry.ID_WATER_BOTTLE.equals(itemId)
				|| MedicalAssetRegistry.ID_CANTEEN_WATER.equals(itemId)
				|| MedicalAssetRegistry.ID_ENERGY_DRINK.equals(itemId);
			return switch (phase) {
				case OPENING -> "open";
				case CONSUMING -> drink ? "drink" : "eat";
				case CLOSING -> "close";
				default -> "idle";
			};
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
			boolean drink = MedicalAssetRegistry.ID_WATER_BOTTLE.equals(id)
				|| MedicalAssetRegistry.ID_CANTEEN_WATER.equals(id)
				|| MedicalAssetRegistry.ID_ENERGY_DRINK.equals(id);
			MedicalAudioController.playTactileFx(
				drink ? MedicalAudioController.FX_DRINK_SIP : MedicalAudioController.FX_EAT_BITE,
				0.74f, 1.0f
			);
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
		public static final float INJECT_CONTACT_PROGRESS = 0.34f;
		private static final float PILLS_DURATION_S = 0.95f;
		private static final float BANDAGE_DURATION_S = 0.85f;

		private Kind kind = Kind.NONE;
		private String itemId = "";
		private float elapsedS;
		private float durationS;
		private float startDoseFrac01 = 1.0f;
		private boolean jabSoundPlayed;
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
			this.jabSoundPlayed = false;
			this.lastFrameNs = System.nanoTime();
		}

		public void triggerPills(String blisterItemId) {
			if (blisterItemId == null || blisterItemId.isBlank()) {
				return;
			}
			this.kind = Kind.PILL_SWALLOW;
			this.itemId = blisterItemId;
			this.elapsedS = 0.0f;
			this.durationS = PILLS_DURATION_S;
			this.startDoseFrac01 = 1.0f;
			this.jabSoundPlayed = false;
			this.lastFrameNs = System.nanoTime();
		}

		public void triggerBandage(String traumaItemId) {
			if (traumaItemId == null || traumaItemId.isBlank()) {
				return;
			}
			this.kind = Kind.BANDAGE_FINISH;
			this.itemId = traumaItemId;
			this.elapsedS = 0.0f;
			this.durationS = BANDAGE_DURATION_S;
			this.startDoseFrac01 = 1.0f;
			this.jabSoundPlayed = false;
			this.lastFrameNs = System.nanoTime();
		}

		public void clear() {
			this.kind = Kind.NONE;
			this.itemId = "";
			this.elapsedS = 0.0f;
			this.durationS = 0.0f;
			this.startDoseFrac01 = 1.0f;
			this.jabSoundPlayed = false;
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

		public String activeClipName() {
			return switch (kind) {
				case SYRINGE_INJECT -> "uncap_inject";
				case PILL_SWALLOW -> "pop_cells";
				case BANDAGE_FINISH -> "use";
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
		if (p < 0.06f) {
			capMotion = BoneMotion.ZERO;
		} else if (p < 0.18f) {
			float c = (p - 0.06f) / 0.12f;
			float ce = c * c * (3.0f - 2.0f * c);
			capMotion = new BoneMotion(
				0.45f * ce,
				-0.85f * ce * ce,
				-2.40f * ce,
				(float) Math.toRadians(36.0f * ce),
				(float) Math.toRadians(18.0f * ce),
				(float) Math.toRadians(22.0f * ce)
			);
		} else {
			capMotion = BoneMotion.ofTranslateScale(0.0f, 0.0f, -2.60f, 0.0f, 0.0f, 0.0f);
		}

		float startPlungerDz = -(1.0f - dose) * 2.24f;
		float endPlungerDz = -2.18f;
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

	public static FirstPersonHandOffset computeFirstPersonProvisionOffset(
		ProvisionLoopController.Phase phase,
		float phaseTimeS,
		boolean isDrink
	) {
		float t = Float.isFinite(phaseTimeS) ? Math.max(0.0f, phaseTimeS) : 0.0f;
		return switch (phase) {
			case OPENING -> {
				float u = Math.min(1.0f, t / 0.45f);
				yield new FirstPersonHandOffset(-0.08f * u, 0.06f * u, 0.04f * u, -10.0f * u, 12.0f * u, -8.0f * u);
			}
			case CONSUMING -> {
				float wave = (float) Math.sin(t * (isDrink ? 4.8 : 7.5));
				if (isDrink) {
					yield new FirstPersonHandOffset(-0.18f, 0.16f + wave * 0.02f, 0.12f, -42.0f + wave * 6.0f, 18.0f, -12.0f);
				}
				yield new FirstPersonHandOffset(-0.15f, 0.12f + wave * 0.03f, 0.10f, -24.0f + wave * 8.0f, 16.0f, -6.0f);
			}
			case CLOSING -> {
				float u = 1.0f - Math.min(1.0f, t / 0.35f);
				yield new FirstPersonHandOffset(-0.08f * u, 0.06f * u, 0.04f * u, -10.0f * u, 12.0f * u, -8.0f * u);
			}
			default -> FirstPersonHandOffset.ZERO;
		};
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
