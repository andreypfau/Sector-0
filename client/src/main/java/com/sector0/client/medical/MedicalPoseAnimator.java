package com.sector0.client.medical;

import com.sector0.client.audio.MedicalAudioController;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.ProvisionConsumeAction;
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
