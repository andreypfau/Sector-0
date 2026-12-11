package com.sector0.client.render;

import com.sector0.client.gear.GearAssetRegistry;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.render.ArticulatedPlayerPose.BonePose;
import com.sector0.client.render.ArticulatedPlayerPose.Pose11;
import com.sector0.client.weapon.WeaponAssetRegistry;

/**
 * Explicit 11-bone 3rd-person arm, torso, and head pose library for ALL 68 Sector-0 held items
 * and active item-use states (medical trauma/inject/pills/surgery, provisions eating/drinking,
 * tactical radio idle &amp; PTT, grenades idle/pin-pull/cook/throw, UAVs/controllers/launchers/EW jammer,
 * held Block 5 gear, magazines, ammo boxes, and weapon attachments).
 *
 * <p>Uses the exact sign convention of {@link ArticulatedPlayerRenderer#computeSkeletonMatrices}:
 * <ul>
 *   <li>Upper arm {@code rotXDeg < 0} reaches FORWARD/UP ({@code -Z}); {@code rotXDeg > 0} swings BACK ({@code +Z}).</li>
 *   <li>Right arm {@code rotYDeg < 0} rotates INWARD across chest; left arm {@code rotYDeg > 0} rotates INWARD.</li>
 *   <li>Right arm {@code rotZDeg > 0} splays elbow OUTWARD; left arm {@code rotZDeg < 0} splays elbow OUTWARD.</li>
 *   <li>Elbow {@link BonePose#flex(float)} bends forearm FORWARD in {@code [0°, 135°]}.</li>
 * </ul>
 */
public final class HeldItemPoseLibrary {
	public enum HoldStyle {
		NONE,
		ONE_HAND_COMPACT,
		TWO_HAND_CRADLE_MEDIUM,
		TWO_HAND_CRADLE_HEAVY,
		TWO_HAND_CONTROLLER
	}

	public static final int MED_PHASE_NONE = 0;
	public static final int MED_PHASE_OPENING = 1;
	public static final int MED_PHASE_CONSUMING = 2;
	public static final int MED_PHASE_CLOSING = 3;

	public record Context(
		String rightItemId,
		String leftItemId,
		boolean rightMainArm,
		int bodyActionKind,
		float bodyActionProgress01,
		int medicalAnimKind,
		String medicalAnimItemId,
		boolean radioTxActive,
		boolean grenadePinPulled,
		boolean grenadeSpoonPopped,
		boolean gogglesLowered,
		float stickLeftX,
		float stickRightX,
		float walkPos,
		float walkSpeed01,
		float timeSec,
		boolean prone,
		boolean rolling,
		boolean downed,
		float headPitchDeg,
		int medicalPhaseTag,
		float medicalPhaseProgress01,
		float grenadePinProgress01,
		boolean grenadeUnderhand
	) {
		public Context(
			String rightItemId,
			String leftItemId,
			boolean rightMainArm,
			int bodyActionKind,
			float bodyActionProgress01,
			int medicalAnimKind,
			String medicalAnimItemId,
			boolean radioTxActive,
			boolean grenadePinPulled,
			boolean grenadeSpoonPopped,
			boolean gogglesLowered,
			float stickLeftX,
			float stickRightX,
			float walkPos,
			float walkSpeed01,
			float timeSec,
			boolean prone,
			boolean rolling,
			boolean downed
		) {
			this(
				rightItemId, leftItemId, rightMainArm, bodyActionKind, bodyActionProgress01,
				medicalAnimKind, medicalAnimItemId, radioTxActive, grenadePinPulled, grenadeSpoonPopped,
				gogglesLowered, stickLeftX, stickRightX, walkPos, walkSpeed01, timeSec,
				prone, rolling, downed, 0.0f,
				MED_PHASE_NONE, 0.0f, grenadePinPulled ? 1.0f : 0.0f, false
			);
		}

		public static Context withPitch(
			String rightItemId,
			String leftItemId,
			boolean rightMainArm,
			int bodyActionKind,
			float bodyActionProgress01,
			int medicalAnimKind,
			String medicalAnimItemId,
			boolean radioTxActive,
			boolean grenadePinPulled,
			boolean grenadeSpoonPopped,
			boolean gogglesLowered,
			float stickLeftX,
			float stickRightX,
			float walkPos,
			float walkSpeed01,
			float timeSec,
			boolean prone,
			boolean rolling,
			boolean downed,
			float headPitchDeg
		) {
			return new Context(
				rightItemId, leftItemId, rightMainArm, bodyActionKind, bodyActionProgress01,
				medicalAnimKind, medicalAnimItemId, radioTxActive, grenadePinPulled, grenadeSpoonPopped,
				gogglesLowered, stickLeftX, stickRightX, walkPos, walkSpeed01, timeSec,
				prone, rolling, downed, headPitchDeg,
				MED_PHASE_NONE, 0.0f, grenadePinPulled ? 1.0f : 0.0f, false
			);
		}

		public static Context full(
			String rightItemId,
			String leftItemId,
			boolean rightMainArm,
			int bodyActionKind,
			float bodyActionProgress01,
			int medicalAnimKind,
			String medicalAnimItemId,
			int medicalPhaseTag,
			float medicalPhaseProgress01,
			boolean radioTxActive,
			boolean grenadePinPulled,
			float grenadePinProgress01,
			boolean grenadeSpoonPopped,
			boolean grenadeUnderhand,
			boolean gogglesLowered,
			float stickLeftX,
			float stickRightX,
			float walkPos,
			float walkSpeed01,
			float timeSec,
			boolean prone,
			boolean rolling,
			boolean downed,
			float headPitchDeg
		) {
			return new Context(
				rightItemId, leftItemId, rightMainArm, bodyActionKind, bodyActionProgress01,
				medicalAnimKind, medicalAnimItemId, radioTxActive, grenadePinPulled, grenadeSpoonPopped,
				gogglesLowered, stickLeftX, stickRightX, walkPos, walkSpeed01, timeSec,
				prone, rolling, downed, headPitchDeg,
				medicalPhaseTag, medicalPhaseProgress01, grenadePinProgress01, grenadeUnderhand
			);
		}
	}

	/**
	 * Explicit 3P upper-body override produced by {@link #solve(Context)}.
	 * Null arm slots preserve the base locomotion swing from {@link ArticulatedPlayerPose}.
	 */
	public record ThirdPersonHeldOverlay(
		boolean crouchOverride,
		float torsoPitchBiasDeg,
		float torsoYawBiasDeg,
		float torsoRollBiasDeg,
		float headPitchBiasDeg,
		float headYawBiasDeg,
		float headRollBiasDeg,
		BonePose rightArmUpper,
		BonePose rightArmLower,
		BonePose leftArmUpper,
		BonePose leftArmLower,
		boolean twoHandedCarry
	) {
	}

	private HeldItemPoseLibrary() {
	}

	/**
	 * Classifies any Sector-0 held item into its canonical 3rd-person carry style.
	 * Every non-firearm Sector-0 item gets an explicit bent-elbow hold — never a stiff forward stick.
	 */
	public static HoldStyle classifyHoldStyle(String itemId) {
		if (itemId == null || itemId.isEmpty() || WeaponAssetRegistry.isWeaponId(itemId)) {
			return HoldStyle.NONE;
		}
		if (EquipmentAssetRegistry.ID_FPV_CONTROLLER.equals(itemId)
			|| EquipmentAssetRegistry.ID_MAVIC_RC.equals(itemId)
			|| EquipmentAssetRegistry.ID_UAV_TABLET.equals(itemId)) {
			return HoldStyle.TWO_HAND_CONTROLLER;
		}
		if (EquipmentAssetRegistry.isTwoHandedItemId(itemId)
			|| GearAssetRegistry.isVest(itemId)
			|| GearAssetRegistry.isBackpack(itemId)) {
			return HoldStyle.TWO_HAND_CRADLE_HEAVY;
		}
		if (GearAssetRegistry.isHelmet(itemId)
			|| GearAssetRegistry.isPlate(itemId)
			|| MedicalAssetRegistry.ID_IFAK_MEDKIT.equals(itemId)
			|| MedicalAssetRegistry.ID_CMS_KIT.equals(itemId)
			|| MedicalAssetRegistry.ID_ALU_SPLINT.equals(itemId)
			|| MedicalAssetRegistry.ID_MRE_RATION.equals(itemId)
			|| EquipmentAssetRegistry.ID_PG7VL_WARHEAD.equals(itemId)
			|| EquipmentAssetRegistry.ID_OG7V_WARHEAD.equals(itemId)) {
			return HoldStyle.TWO_HAND_CRADLE_MEDIUM;
		}
		if (EquipmentAssetRegistry.isSector0ItemId(itemId)
			|| MedicalAssetRegistry.isMedicalOrProvision(itemId)
			|| WeaponAssetRegistry.isFirearmRelatedItem(itemId)) {
			return HoldStyle.ONE_HAND_COMPACT;
		}
		return HoldStyle.NONE;
	}

	public static boolean isTwoHandedHeldItem(String itemId) {
		HoldStyle s = classifyHoldStyle(itemId);
		return s == HoldStyle.TWO_HAND_CONTROLLER
			|| s == HoldStyle.TWO_HAND_CRADLE_MEDIUM
			|| s == HoldStyle.TWO_HAND_CRADLE_HEAVY;
	}

	/**
	 * Solves explicit 3rd-person arm/torso/head overrides for active medical/equipment/body actions
	 * and natural bent-elbow idle carries. Returns {@code null} when base pose should remain untouched.
	 */
	public static ThirdPersonHeldOverlay solve(Context ctx) {
		if (ctx == null || ctx.downed() || ctx.rolling()) {
			return null;
		}
		if (ctx.bodyActionKind() >= Sector0Messages.BODY_ACTION_MANTLE_1B
			&& ctx.bodyActionKind() <= Sector0Messages.BODY_ACTION_MINE_BLOCK) {
			return null;
		}
		float t = safe(ctx.timeSec());
		float speed = Math.clamp(safe(ctx.walkSpeed01()), 0.0f, 1.5f);
		float sinW = (float) Math.sin(safe(ctx.walkPos()) * 0.6662f) * Math.min(1.0f, speed);
		float breath = (float) Math.sin(t * 2.2f);
		boolean prone = ctx.prone();

		// 1) Active synced Medical & Provision animations (PeerMedicalVisualSync 1..7)
		if (ctx.medicalAnimKind() != MedicalClientState.ANIM_NONE) {
			return solveMedicalOverlay(ctx, t, prone);
		}

		// Never hijack rifle arm poses (ArticulatedPlayerPose + WeaponWorldRenderer own firearms!)
		if (WeaponAssetRegistry.isWeaponId(ctx.rightItemId()) || WeaponAssetRegistry.isWeaponId(ctx.leftItemId())) {
			return null;
		}

		// 2) Active synced non-firearm body actions (PlayerBodyAnimSync 12..16)
		int act = ctx.bodyActionKind();
		float ap = Math.clamp(safe(ctx.bodyActionProgress01()), 0.0f, 1.0f);
		if (act == Sector0Messages.BODY_ACTION_MAG_PACK) {
			float w = (float) Math.sin(t * 7.4f);
			float rUX = prone ? -112.0f : (-36.0f + w * 6.0f);
			float lUX = prone ? -116.0f : -34.0f;
			return new ThirdPersonHeldOverlay(
				false, prone ? 0.0f : 6.0f, 0.0f, 0.0f,
				prone ? 10.0f : 24.0f, 0.0f, 0.0f,
				BonePose.rot(rUX, -30.0f, -4.0f), BonePose.flex(98.0f + w * 10.0f),
				BonePose.rot(lUX, 30.0f, 4.0f), BonePose.flex(94.0f),
				true
			);
		}
		if (act == Sector0Messages.BODY_ACTION_ITEM_THROW) {
			// Continuous 3-stage throw arc: ap in [0..0.34] windup apex -> [0.34..0.68] forward whip -> [0.68..1.0] settle
			// (mirrors local THROW_WINDUP [0..0.34] + THROW_FOLLOW_THROUGH [0.34..1.0] AND remote 0x39 throw with ZERO seam!)
			boolean onRight = !EquipmentAssetRegistry.isGrenadeItemId(ctx.leftItemId())
				|| EquipmentAssetRegistry.isGrenadeItemId(ctx.rightItemId());
			float sign = onRight ? 1.0f : -1.0f;
			float wind = ap < 0.34f ? smoothstep01(ap / 0.34f) : (1.0f - smoothstep01((ap - 0.34f) / 0.14f));
			float whip = smoothstep01((ap - 0.32f) / 0.36f);
			float settle = smoothstep01((ap - 0.68f) / 0.32f);
			if (ctx.grenadeUnderhand()) {
				// Underhand bowling scoop throw from behind hip forward-up!
				float tUX = lerp(lerp(32.0f + 8.0f * wind, -68.0f, whip), -20.0f, settle);
				float tElb = lerp(lerp(34.0f, 42.0f, whip), 52.0f, settle);
				float torY = sign * lerp(16.0f, -14.0f, whip) * (1.0f - settle);
				BonePose throwU = BonePose.rot(prone ? -108.0f : tUX, sign * lerp(12.0f, -16.0f, whip), sign * lerp(16.0f, 2.0f, whip));
				BonePose throwL = BonePose.flex(tElb);
				BonePose offU = BonePose.rot(prone ? -114.0f : lerp(-52.0f, -20.0f, whip), sign * 14.0f, -sign * 8.0f);
				BonePose offL = BonePose.flex(lerp(32.0f, 52.0f, whip));
				return new ThirdPersonHeldOverlay(
					false, prone ? 0.0f : (8.0f * (1.0f - whip) * (1.0f - settle)), torY, 0.0f,
					0.0f, -torY * 0.55f, 0.0f,
					onRight ? throwU : offU, onRight ? throwL : offL,
					onRight ? offU : throwU, onRight ? offL : throwL,
					false
				);
			}
			// Overhand throw: starts cleanly at PIN_HELD/COOK (-108 deg), cocks back to -122 deg at release apex,
			// then whips crisply forward (-26 deg) and settles (-18 deg) so both 1P and 3P read every stage!
			float tUX = lerp(lerp(-108.0f - 14.0f * wind, -26.0f, whip), -18.0f, settle);
			float tElb = lerp(lerp(64.0f + 8.0f * wind, 18.0f, whip), 46.0f, settle);
			float oUX = lerp(-72.0f, -22.0f, whip);
			float oElb = lerp(22.0f, 48.0f, whip);
			float torY = sign * lerp(20.0f + 4.0f * wind, -18.0f, whip) * (1.0f - settle);
			if (prone) {
				tUX = Math.min(tUX, -104.0f);
				oUX = -114.0f;
			}
			BonePose throwU = BonePose.rot(tUX, sign * lerp(18.0f, -18.0f, whip), sign * lerp(24.0f, -4.0f, whip));
			BonePose throwL = BonePose.flex(tElb);
			BonePose offU = BonePose.rot(oUX, sign * 12.0f, -sign * 6.0f);
			BonePose offL = BonePose.flex(oElb);
			return new ThirdPersonHeldOverlay(
				false, prone ? 0.0f : (10.0f * whip * (1.0f - settle)), torY, 0.0f,
				0.0f, -torY * 0.6f, 0.0f,
				onRight ? throwU : offU, onRight ? throwL : offL,
				onRight ? offU : throwU, onRight ? offL : throwL,
				false
			);
		}
		if (act == Sector0Messages.BODY_ACTION_ITEM_PLACE) {
			float arch = (float) Math.sin(ap * Math.PI);
			float shX = prone ? -114.0f : (-22.0f - 42.0f * arch);
			float elb = prone ? 74.0f : (80.0f - 26.0f * arch);
			return new ThirdPersonHeldOverlay(
				false, prone ? 0.0f : (16.0f * arch), 0.0f, 0.0f,
				prone ? 8.0f : (20.0f * arch), 0.0f, 0.0f,
				BonePose.rot(shX, -18.0f, 6.0f), BonePose.flex(elb),
				BonePose.rot(shX, 18.0f, -6.0f), BonePose.flex(elb),
				true
			);
		}
		if (act == Sector0Messages.BODY_ACTION_ITEM_RECOVER) {
			float lift = smoothstep01(ap);
			float arch = (float) Math.sin(ap * Math.PI);
			float shX = prone ? -114.0f : lerp(-58.0f, -26.0f, lift);
			float elb = prone ? 78.0f : lerp(42.0f, 84.0f, lift);
			return new ThirdPersonHeldOverlay(
				false, prone ? 0.0f : (14.0f * (1.0f - lift) * arch), 0.0f, 0.0f,
				prone ? 6.0f : (16.0f * (1.0f - lift)), 0.0f, 0.0f,
				BonePose.rot(shX, -20.0f, 6.0f), BonePose.flex(elb),
				BonePose.rot(shX, 20.0f, -6.0f), BonePose.flex(elb),
				true
			);
		}
		if (act == Sector0Messages.BODY_ACTION_GOGGLES_TOGGLE) {
			float arch = (float) Math.sin(ap * Math.PI);
			return new ThirdPersonHeldOverlay(
				false, 0.0f, 0.0f, 0.0f,
				-4.0f * arch, 0.0f, 0.0f,
				null, null,
				BonePose.rot(prone ? -128.0f : (-14.0f - 104.0f * arch), 26.0f * arch, -14.0f * arch),
				BonePose.flex(24.0f + 92.0f * arch),
				false
			);
		}

		// 3) Live grenade pin-pull, overhand cook/windup, and underhand scoop windup (unified 1P = 3P!)
		boolean hasRightGren = EquipmentAssetRegistry.isGrenadeItemId(ctx.rightItemId());
		boolean hasLeftGren = EquipmentAssetRegistry.isGrenadeItemId(ctx.leftItemId());
		boolean actGrenPin = act == Sector0Messages.BODY_ACTION_GRENADE_PIN;
		boolean actGrenCook = act == Sector0Messages.BODY_ACTION_GRENADE_COOK;
		boolean actGrenUnderhand = act == Sector0Messages.BODY_ACTION_GRENADE_WINDUP_UNDERHAND;
		if (actGrenPin || actGrenCook || actGrenUnderhand
			|| ((hasRightGren || hasLeftGren) && (ctx.grenadeSpoonPopped() || ctx.grenadePinPulled()))) {
			boolean onRight = hasRightGren || !hasLeftGren;
			float sign = onRight ? 1.0f : -1.0f;
			float pinPull01 = Math.clamp(safe(ctx.grenadePinProgress01()), 0.0f, 1.0f);
			if (actGrenPin && pinPull01 <= 0.001f) {
				pinPull01 = ap;
			}
			boolean underhandWindup = actGrenUnderhand
				|| (ctx.grenadeUnderhand() && !actGrenPin && (ctx.grenadeSpoonPopped() || (ctx.grenadePinPulled() && pinPull01 >= 0.96f)));
			boolean overhandWindup = actGrenCook || ctx.grenadeSpoonPopped()
				|| (ctx.grenadePinPulled() && pinPull01 >= 0.96f && !actGrenPin);
			if (underhandWindup) {
				// Low bowling/scoop windup behind hip (live Shift preview & underhand cook)!
				float cookSway = (float) Math.sin(t * 4.4f) * (ctx.grenadeSpoonPopped() ? 2.4f : 1.2f);
				BonePose throwUpper = BonePose.rot(prone ? -108.0f : (32.0f + cookSway), sign * 12.0f, sign * 16.0f);
				BonePose throwLower = BonePose.flex(34.0f);
				BonePose aimUpper = BonePose.rot(prone ? -114.0f : -52.0f, sign * 14.0f, -sign * 8.0f);
				BonePose aimLower = BonePose.flex(32.0f);
				return new ThirdPersonHeldOverlay(
					false, prone ? 0.0f : 8.0f, sign * 16.0f, 0.0f,
					0.0f, -sign * 14.0f, 0.0f,
					onRight ? throwUpper : aimUpper, onRight ? throwLower : aimLower,
					onRight ? aimUpper : throwUpper, onRight ? aimLower : throwLower,
					false
				);
			}
			if (overhandWindup) {
				// Overhand cocked throw pose: -108 deg overhead & abducted (+18 yaw / +24 roll) so the grenade
				// stays cleanly framed in the upper-right 1P corner (never blocking crosshair!) AND clearly cocked in 3P!
				float cookSway = (float) Math.sin(t * (ctx.grenadeSpoonPopped() ? 6.2f : 3.8f))
					* (ctx.grenadeSpoonPopped() ? 2.6f : 1.4f);
				BonePose throwUpper = BonePose.rot(prone ? -124.0f : (-108.0f + cookSway), sign * 18.0f, sign * 24.0f);
				BonePose throwLower = BonePose.flex(64.0f);
				BonePose aimUpper = BonePose.rot(prone ? -116.0f : -72.0f, sign * 12.0f, -sign * 8.0f);
				BonePose aimLower = BonePose.flex(22.0f);
				return new ThirdPersonHeldOverlay(
					false, prone ? 0.0f : -4.0f, sign * 20.0f, 0.0f,
					0.0f, -sign * 16.0f, 0.0f,
					onRight ? throwUpper : aimUpper, onRight ? throwLower : aimLower,
					onRight ? aimUpper : throwUpper, onRight ? aimLower : throwLower,
					false
				);
			}
			// Explicit 3-stage two-handed pin pull (and smooth reverse on PIN_REINSERTING):
			// [0..0.36] off-hand reaches straight onto pin_ring while main hand presents grenade clearly in view;
			// [0..0.36..0.50] tactile resistance tug as cotter legs straighten;
			// [0.50..1.00] brisk outward yank pulling pin_ring cleanly clear + subtle main-hand pop recoil!
			// In PRONE (+88 deg torso pitch), rotZ swings arms horizontally across the chest instead of rotY.
			float reach = smoothstep01(Math.clamp(pinPull01 / 0.36f, 0.0f, 1.0f));
			float tug = smoothstep01(Math.clamp((pinPull01 - 0.36f) / 0.14f, 0.0f, 1.0f));
			float yank = smoothstep01(Math.clamp((pinPull01 - 0.50f) / 0.50f, 0.0f, 1.0f));
			float popRecoil = (float) Math.sin(yank * Math.PI);
			BonePose holdUpper;
			BonePose holdLower;
			BonePose pullUpper;
			BonePose pullLower;
			if (prone) {
				holdUpper = BonePose.rot(
					lerp(-128.0f, -118.0f, reach) - 3.5f * popRecoil,
					-sign * lerp(6.0f, 18.0f, reach),
					sign * (lerp(10.0f, -26.0f, reach) + 3.0f * tug + 10.0f * popRecoil)
				);
				holdLower = BonePose.flex(lerp(66.0f, 92.0f, reach) - 4.0f * popRecoil);
				pullUpper = BonePose.rot(
					lerp(-134.0f, -118.0f, reach) + 10.0f * yank,
					sign * lerp(8.0f, 22.0f, reach) - sign * 30.0f * yank,
					-sign * (lerp(16.0f, -34.0f, reach) + 4.0f * tug + 62.0f * yank)
				);
				pullLower = BonePose.flex(lerp(56.0f, 96.0f, reach) - 44.0f * yank);
			} else {
				holdUpper = BonePose.rot(
					lerp(-54.0f, -60.0f, reach) - 3.5f * popRecoil,
					-sign * (lerp(22.0f, 29.0f, reach) - 2.0f * tug - 6.0f * popRecoil),
					sign * (lerp(5.0f, 11.0f, reach) + 4.0f * popRecoil)
				);
				holdLower = BonePose.flex(lerp(76.0f, 96.0f, reach) - 4.0f * popRecoil);
				pullUpper = BonePose.rot(
					lerp(-34.0f, -62.0f, reach) + 14.0f * yank,
					sign * (lerp(10.0f, 44.0f, reach) - 4.0f * tug - 60.0f * yank),
					-sign * (lerp(16.0f, 3.0f, reach) + 26.0f * yank)
				);
				pullLower = BonePose.flex(lerp(48.0f, 102.0f, reach) - 48.0f * yank);
			}
			return new ThirdPersonHeldOverlay(
				false, prone ? 0.0f : (3.0f + 2.0f * tug), -sign * 7.0f * yank, 0.0f,
				prone ? 6.0f : 12.0f, 0.0f, 0.0f,
				onRight ? holdUpper : pullUpper, onRight ? holdLower : pullLower,
				onRight ? pullUpper : holdUpper, onRight ? pullLower : holdLower,
				false
			);
		}

		// 4) Tactical Radio PTT talking pose (smoothly held beside cheek/jaw!)
		boolean rightRadio = EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(ctx.rightItemId());
		boolean leftRadio = EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(ctx.leftItemId());
		if (ctx.radioTxActive() && (rightRadio || leftRadio)) {
			boolean onRight = rightRadio;
			float sign = onRight ? 1.0f : -1.0f;
			BonePose talkUpper = BonePose.rot(prone ? -122.0f : (-66.0f + breath * 1.5f), -sign * 32.0f, sign * 6.0f);
			BonePose talkLower = BonePose.flex(110.0f);
			return new ThirdPersonHeldOverlay(
				false, 0.0f, 0.0f, 0.0f,
				-4.0f, -sign * 6.0f, -sign * 7.0f,
				onRight ? talkUpper : null, onRight ? talkLower : null,
				onRight ? null : talkUpper, onRight ? null : talkLower,
				false
			);
		}

		// 5) Two-handed idle carries (Controllers, Tablet, UAVs, Launchers, EW Jammer, Held Gear, Kits)
		// Unified 1P=3P carry tracks look pitch gently so items stay cleanly framed in lower 1P view AND natural in 3P!
		float pitchFollow = prone ? 0.0f : (Math.clamp(safe(ctx.headPitchDeg()), -45.0f, 55.0f) * 0.62f);
		String dominant2H = isTwoHandedHeldItem(ctx.rightItemId()) ? ctx.rightItemId()
			: (isTwoHandedHeldItem(ctx.leftItemId()) ? ctx.leftItemId() : null);
		if (dominant2H != null) {
			HoldStyle style = classifyHoldStyle(dominant2H);
			float walkBob = sinW * 4.5f;
			if (style == HoldStyle.TWO_HAND_CONTROLLER) {
				float sl = Math.clamp(safe(ctx.stickLeftX()), -1.0f, 1.0f) * 5.0f;
				float sr = Math.clamp(safe(ctx.stickRightX()), -1.0f, 1.0f) * 5.0f;
				float shX = prone ? -114.0f : (-48.0f + pitchFollow + walkBob * 0.45f + breath * 0.9f);
				float elb = prone ? 76.0f : 96.0f;
				return new ThirdPersonHeldOverlay(
					false, prone ? 0.0f : 3.0f, 0.0f, 0.0f,
					ctx.gogglesLowered() ? 0.0f : (prone ? 6.0f : 14.0f), 0.0f, 0.0f,
					BonePose.rot(shX, -26.0f + sr, -2.0f), BonePose.flex(elb + sr * 0.5f),
					BonePose.rot(shX, 26.0f + sl, 2.0f), BonePose.flex(elb - sl * 0.5f),
					true
				);
			}
			if (style == HoldStyle.TWO_HAND_CRADLE_HEAVY) {
				float shX = prone ? -112.0f : (-48.0f + pitchFollow + walkBob * 0.75f + breath * 1.0f);
				float elb = prone ? 72.0f : 96.0f;
				return new ThirdPersonHeldOverlay(
					false, prone ? 0.0f : 3.0f, 0.0f, 0.0f,
					0.0f, 0.0f, 0.0f,
					BonePose.rot(shX, -24.0f, 4.0f), BonePose.flex(elb),
					BonePose.rot(shX, 24.0f, -4.0f), BonePose.flex(elb),
					true
				);
			}
			// TWO_HAND_CRADLE_MEDIUM (held helmet, plate, IFAK, CMS, splint, MRE, RPG warheads)
			float shX = prone ? -114.0f : (-50.0f + pitchFollow + walkBob * 0.6f + breath * 0.9f);
			float elb = prone ? 76.0f : 98.0f;
			return new ThirdPersonHeldOverlay(
				false, prone ? 0.0f : 2.0f, 0.0f, 0.0f,
				0.0f, 0.0f, 0.0f,
				BonePose.rot(shX, -24.0f, 4.0f), BonePose.flex(elb),
				BonePose.rot(shX, 24.0f, -4.0f), BonePose.flex(elb),
				true
			);
		}

		// 6) Unified bent-elbow 1-handed carry (radio idle, grenades idle, medical, provisions, mags/ammo/attachments, battery, goggles, drops)
		boolean right1H = classifyHoldStyle(ctx.rightItemId()) == HoldStyle.ONE_HAND_COMPACT;
		boolean left1H = classifyHoldStyle(ctx.leftItemId()) == HoldStyle.ONE_HAND_COMPACT;
		if (!right1H && !left1H) {
			return null;
		}
		if (prone) {
			boolean rightGren = EquipmentAssetRegistry.isGrenadeItemId(ctx.rightItemId());
			boolean leftGren = EquipmentAssetRegistry.isGrenadeItemId(ctx.leftItemId());
			if (!rightGren && !leftGren) {
				return null; // Keep authentic prone army-crawl arms when prone with compact 1H item
			}
			// Keep held grenade visibly framed slightly forward-up even while prone idle so pin pull transitions smoothly.
			return new ThirdPersonHeldOverlay(
				false, 0.0f, 0.0f, 0.0f,
				0.0f, 0.0f, 0.0f,
				rightGren ? BonePose.rot(-128.0f + breath * 1.1f, -6.0f, 10.0f) : null,
				rightGren ? BonePose.flex(66.0f) : null,
				leftGren ? BonePose.rot(-128.0f + breath * 1.1f, 6.0f, -10.0f) : null,
				leftGren ? BonePose.flex(66.0f) : null,
				false
			);
		}
		float cosW = (float) Math.cos(safe(ctx.walkPos()) * 0.6662f) * Math.min(1.0f, speed);
		float sprintFrac = Math.clamp((speed - 0.85f) / 0.45f, 0.0f, 1.0f);
		BonePose rUpper = null;
		BonePose rLower = null;
		BonePose lUpper = null;
		BonePose lLower = null;
		if (right1H) {
			float swayX = sinW * (8.0f + 7.5f * sprintFrac);
			float swayY = cosW * (3.2f + 3.8f * sprintFrac);
			boolean isRadio = EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(ctx.rightItemId());
			boolean isGren = EquipmentAssetRegistry.isGrenadeItemId(ctx.rightItemId());
			boolean isSyringe = MedicalAssetRegistry.isSyringeItem(ctx.rightItemId());
			// Keep radio upright under -86 deg forearm mount while lifting syringes, drinks, bandages & grenades cleanly into 1P viewport!
			float baseShX = isRadio ? -47.5f : (isGren ? -54.0f : (isSyringe ? -53.0f : -53.5f));
			float shX = baseShX + pitchFollow + swayX + breath * 0.9f + 4.0f * sprintFrac;
			float shY = (isRadio ? -20.0f : (isSyringe ? -23.0f : -21.0f)) - 7.0f * sprintFrac + swayY;
			float elb = (isRadio ? 64.0f : 68.0f) + 12.0f * sprintFrac + cosW * (3.5f + 4.0f * sprintFrac);
			rUpper = BonePose.rot(shX, shY, 4.0f + 5.0f * sprintFrac);
			rLower = BonePose.flex(Math.max(64.0f, elb));
		}
		if (left1H) {
			float swayX = -sinW * (8.0f + 7.5f * sprintFrac);
			float swayY = -cosW * (3.2f + 3.8f * sprintFrac);
			boolean isRadio = EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(ctx.leftItemId());
			boolean isGren = EquipmentAssetRegistry.isGrenadeItemId(ctx.leftItemId());
			boolean isSyringe = MedicalAssetRegistry.isSyringeItem(ctx.leftItemId());
			float baseShX = isRadio ? -47.5f : (isGren ? -54.0f : (isSyringe ? -53.0f : -53.5f));
			float shX = baseShX + pitchFollow + swayX + breath * 0.9f + 4.0f * sprintFrac;
			float shY = (isRadio ? 20.0f : (isSyringe ? 23.0f : 21.0f)) + 7.0f * sprintFrac + swayY;
			float elb = (isRadio ? 64.0f : 68.0f) + 12.0f * sprintFrac - cosW * (3.5f + 4.0f * sprintFrac);
			lUpper = BonePose.rot(shX, shY, -4.0f - 5.0f * sprintFrac);
			lLower = BonePose.flex(Math.max(64.0f, elb));
		}
		return new ThirdPersonHeldOverlay(
			false, 0.0f, 0.0f, 0.0f,
			0.0f, 0.0f, 0.0f,
			rUpper, rLower, lUpper, lLower,
			false
		);
	}

	private static ThirdPersonHeldOverlay solveMedicalOverlay(Context ctx, float t, boolean prone) {
		float wave = (float) Math.sin(t * 5.4f);
		float cosW = (float) Math.cos(t * 5.4f);
		String item = ctx.medicalAnimItemId() != null ? ctx.medicalAnimItemId() : "";
		if (item.isEmpty()) {
			item = ctx.rightMainArm()
				? (ctx.rightItemId() != null ? ctx.rightItemId() : "")
				: (ctx.leftItemId() != null ? ctx.leftItemId() : "");
		}
		return switch (ctx.medicalAnimKind()) {
			case MedicalClientState.ANIM_SELF_BANDAGE -> new ThirdPersonHeldOverlay(
				false, prone ? 0.0f : 8.0f, 0.0f, 0.0f,
				prone ? 10.0f : 24.0f, 0.0f, 0.0f,
				BonePose.rot(prone ? -114.0f : (-44.0f + wave * 8.0f), -32.0f + cosW * 6.0f, -4.0f),
				BonePose.flex(96.0f + wave * 10.0f),
				BonePose.rot(prone ? -116.0f : -36.0f, 32.0f, 6.0f),
				BonePose.flex(94.0f),
				false
			);
			case MedicalClientState.ANIM_SELF_INJECT -> {
				// 4-phase unified 1P=3P syringe choreography: left upper+forearm angles sum to ~90 deg
				// (rotX=-54, flex=36, rotY=+56, rotZ=-24) so the left forearm stays DEAD HORIZONTAL across
				// lower-center (NEVER lifted upward!) while the right hand stays elevated above-right and
				// plunges the needle steeply DOWN-LEFT into the middle of the horizontal left forearm!
				// [0..0.24] left hand pops safety cap -> [0.24..0.38] left forearm presents horizontally & right hand jabs
				// -> [0.38..0.82] steady plunger press & drain -> [0.82..1.0] crisp withdrawal & lower
				float p = ctx.medicalPhaseTag() != MED_PHASE_NONE
					? Math.clamp(safe(ctx.medicalPhaseProgress01()), 0.0f, 1.0f)
					: Math.clamp((t % 1.65f) / 1.65f, 0.0f, 1.0f);
				if (p < 0.24f) {
					float u = smoothstep01(p / 0.24f);
					float pop = smoothstep01((p - 0.08f) / 0.16f);
					yield new ThirdPersonHeldOverlay(
						false, prone ? 0.0f : 3.0f, 0.0f, 0.0f,
						prone ? 8.0f : 12.0f, 0.0f, 0.0f,
						BonePose.rot(prone ? -108.0f : lerp(-44.0f, -48.0f, u), lerp(-18.0f, -24.0f, u), lerp(8.0f, 16.0f, u)),
						BonePose.flex(lerp(82.0f, 88.0f, u)),
						BonePose.rot(prone ? -114.0f : lerp(-44.0f, -52.0f, u), lerp(36.0f, 52.0f, pop), lerp(-10.0f, -22.0f, pop)),
						BonePose.flex(lerp(48.0f, 38.0f, pop)),
						false
					);
				}
				if (p < 0.38f) {
					float u = smoothstep01((p - 0.24f) / 0.14f);
					float cock = (float) Math.sin(u * Math.PI) * 8.0f;
					yield new ThirdPersonHeldOverlay(
						false, prone ? 0.0f : (3.0f + 2.5f * u), 0.0f, 0.0f,
						prone ? 10.0f : (12.0f + 6.0f * u), 0.0f, 0.0f,
						BonePose.rot(prone ? (-108.0f + cock * 0.5f) : (lerp(-48.0f, -44.0f, u) - cock), lerp(-24.0f, -28.0f, u), lerp(16.0f, 20.0f, u)),
						BonePose.flex(lerp(88.0f, 92.0f, u) - cock * 0.4f),
						BonePose.rot(prone ? -116.0f : lerp(-52.0f, -54.0f, u), lerp(52.0f, 56.0f, u), lerp(-22.0f, -24.0f, u)),
						BonePose.flex(lerp(38.0f, 36.0f, u)),
						false
					);
				}
				if (p < 0.82f) {
					float drain = (p - 0.38f) / 0.44f;
					float microTrem = (float) Math.sin(p * 42.0f) * 0.6f * (float) Math.sin(drain * Math.PI);
					yield new ThirdPersonHeldOverlay(
						false, prone ? 0.0f : 5.5f, 0.0f, 0.0f,
						prone ? 10.0f : 18.0f, 0.0f, 0.0f,
						BonePose.rot(prone ? -106.0f : (-44.0f - 1.5f * drain + microTrem), -28.0f - 1.5f * drain, 20.0f),
						BonePose.flex(92.0f + 3.0f * drain),
						BonePose.rot(prone ? -116.0f : -54.0f, 56.0f, -24.0f),
						BonePose.flex(36.0f),
						false
					);
				}
				float ext = smoothstep01((p - 0.82f) / 0.18f);
				yield new ThirdPersonHeldOverlay(
					false, prone ? 0.0f : lerp(5.5f, 1.0f, ext), 0.0f, 0.0f,
					prone ? 8.0f : lerp(18.0f, 6.0f, ext), 0.0f, 0.0f,
					BonePose.rot(prone ? -108.0f : lerp(-45.5f, -44.0f, ext), lerp(-29.5f, -18.0f, ext), lerp(20.0f, 8.0f, ext)),
					BonePose.flex(lerp(95.0f, 76.0f, ext)),
					BonePose.rot(prone ? -114.0f : lerp(-54.0f, -28.0f, ext), lerp(56.0f, 18.0f, ext), lerp(-24.0f, -4.0f, ext)),
					BonePose.flex(lerp(36.0f, 52.0f, ext)),
					false
				);
			}
			case MedicalClientState.ANIM_SELF_PILLS -> {
				// 2-beat blister pop & swallow driven by real phase progress when available:
				// [0..0.52] left thumb presses pill cell out of right-hand blister -> [0.52..1.0] pop pill to mouth!
				boolean hasPhase = ctx.medicalPhaseTag() != MED_PHASE_NONE;
				float p = hasPhase
					? Math.clamp(safe(ctx.medicalPhaseProgress01()), 0.0f, 1.0f)
					: Math.clamp((t % 1.45f) / 1.45f, 0.0f, 1.0f);
				float popPress = smoothstep01(p / 0.25f) * (1.0f - smoothstep01((p - 0.42f) / 0.14f));
				float swallow = smoothstep01((p - 0.48f) / 0.24f) * (1.0f - smoothstep01((p - 0.82f) / 0.18f));
				yield new ThirdPersonHeldOverlay(
					false, prone ? 0.0f : (4.0f * popPress - 5.0f * swallow), 0.0f, 0.0f,
					prone ? 0.0f : (12.0f * popPress - 14.0f * swallow), 0.0f, 0.0f,
					BonePose.rot(prone ? -118.0f : (-50.0f - 10.0f * swallow), -26.0f - 8.0f * popPress, -4.0f),
					BonePose.flex(82.0f + 6.0f * popPress + 10.0f * swallow),
					BonePose.rot(prone ? -114.0f : (-36.0f - 18.0f * popPress), 28.0f + 16.0f * popPress, 4.0f),
					BonePose.flex(80.0f + 16.0f * popPress),
					false
				);
			}
			case MedicalClientState.ANIM_SELF_SURGERY -> new ThirdPersonHeldOverlay(
				!prone, prone ? 0.0f : 18.0f, 0.0f, 0.0f,
				prone ? 12.0f : 32.0f, 0.0f, 0.0f,
				BonePose.rot(prone ? -114.0f : (-42.0f + wave * 6.0f), -28.0f, -4.0f),
				BonePose.flex(98.0f - wave * 8.0f),
				BonePose.rot(prone ? -114.0f : -38.0f, 26.0f, 4.0f),
				BonePose.flex(92.0f),
				true
			);
			case MedicalClientState.ANIM_SELF_EAT_DRINK -> {
				int phaseTag = ctx.medicalPhaseTag();
				float p = Math.clamp(safe(ctx.medicalPhaseProgress01()), 0.0f, 1.0f);
				boolean spoonFood = MedicalAssetRegistry.ID_MRE_RATION.equals(item)
					|| MedicalAssetRegistry.ID_TUSHONKA_CAN.equals(item);
				boolean tearItem = MedicalAssetRegistry.ID_MRE_RATION.equals(item)
					|| MedicalAssetRegistry.ID_RATION_BAR.equals(item);
				boolean twistCap = MedicalAssetRegistry.ID_CANTEEN_WATER.equals(item)
					|| MedicalAssetRegistry.ID_WATER_BOTTLE.equals(item);
				if (phaseTag == MED_PHASE_OPENING) {
					// Two-handed opening cleanly in front of upper chest (z < -0.34 m); blends cleanly into CONSUMING start at p=1!
					float twist = twistCap ? ((float) Math.sin(p * Math.PI * 5.0f) * 8.0f * (1.0f - smoothstep01((p - 0.72f) / 0.28f))) : 0.0f;
					float tear = tearItem ? smoothstep01((p - 0.20f) / 0.56f) : smoothstep01((p - 0.50f) / 0.30f);
					float settleOut = smoothstep01((p - 0.76f) / 0.24f);
					float endRightY = spoonFood ? -34.0f : -30.0f;
					float endRightEl = 74.0f;
					float endLeftX = spoonFood ? -50.0f : -26.0f;
					float endLeftY = spoonFood ? 36.0f : 22.0f;
					float endLeftZ = spoonFood ? -2.0f : -6.0f;
					float endLeftEl = spoonFood ? 76.0f : 64.0f;
					float midLeftX = lerp(-54.0f, -48.0f, tear) + twist * 0.4f;
					float midLeftY = lerp(36.0f, tearItem ? 10.0f : 22.0f, tear) + twist;
					float midLeftZ = lerp(-2.0f, -14.0f, tear);
					float midLeftEl = lerp(82.0f, 66.0f, tear);
					yield new ThirdPersonHeldOverlay(
						false, prone ? 0.0f : lerp(4.0f, spoonFood ? 4.0f : 0.0f, settleOut), 0.0f, 0.0f,
						prone ? 8.0f : lerp(16.0f, spoonFood ? 10.0f : 0.0f, settleOut), 0.0f, 0.0f,
						BonePose.rot(prone ? -114.0f : lerp(-50.0f, -48.0f, settleOut), lerp(-34.0f, endRightY, settleOut), 2.0f),
						BonePose.flex(lerp(78.0f, endRightEl, settleOut)),
						BonePose.rot(
							prone ? -116.0f : lerp(midLeftX, endLeftX, settleOut),
							lerp(midLeftY, endLeftY, settleOut),
							lerp(midLeftZ, endLeftZ, settleOut)
						),
						BonePose.flex(lerp(midLeftEl, endLeftEl, settleOut)),
						false
					);
				}
				if (phaseTag == MED_PHASE_CLOSING) {
					float closeT = smoothstep01(p);
					// Start smoothly from CONSUMING rest pose (p=0) -> recap/fold midpoint -> relaxed carry (p=1)
					float recap = (float) Math.sin(closeT * Math.PI);
					float startRightY = spoonFood ? -34.0f : -30.0f;
					float startLeftX = spoonFood ? -50.0f : -26.0f;
					float startLeftY = spoonFood ? 36.0f : 22.0f;
					float startLeftZ = spoonFood ? -2.0f : -6.0f;
					float startLeftEl = spoonFood ? 76.0f : 64.0f;
					yield new ThirdPersonHeldOverlay(
						false, prone ? 0.0f : lerp(spoonFood ? 4.0f : 0.0f, 0.0f, closeT) + 3.0f * recap, 0.0f, 0.0f,
						prone ? 6.0f : lerp(spoonFood ? 10.0f : 0.0f, 2.0f, closeT) + 10.0f * recap, 0.0f, 0.0f,
						BonePose.rot(prone ? -114.0f : (lerp(-48.0f, -38.0f, closeT) - 4.0f * recap), lerp(startRightY, -18.0f, closeT) - 6.0f * recap, lerp(2.0f, 4.0f, closeT)),
						BonePose.flex(lerp(74.0f, 62.0f, closeT) + 6.0f * recap),
						BonePose.rot(prone ? -114.0f : (lerp(startLeftX, -26.0f, closeT) - 18.0f * recap), lerp(startLeftY, 16.0f, closeT) + 14.0f * recap, lerp(startLeftZ, -4.0f, closeT)),
						BonePose.flex(lerp(startLeftEl, 58.0f, closeT) + 16.0f * recap),
						false
					);
				}
				// CONSUMING (default): bring food/drink DEAD-CENTER directly in front of the mouth (|X| < 0.08, Y > 1.50, Z < -0.34 m)!
				float cyc = phaseTag == MED_PHASE_CONSUMING
					? (float) Math.sin(Math.clamp(p, 0.0f, 1.0f) * Math.PI)
					: (0.5f + 0.5f * (float) Math.sin(t * 3.8f));
				if (spoonFood) {
					// Right hand cradles open MRE/can steadily lower-right of chest; left hand scoops from can -> mouth!
					float scoopDip = smoothstep01(Math.clamp(p / 0.24f, 0.0f, 1.0f))
						* (1.0f - smoothstep01(Math.clamp((p - 0.24f) / 0.16f, 0.0f, 1.0f)));
					float scoopUp = smoothstep01(Math.clamp((p - 0.26f) / 0.30f, 0.0f, 1.0f))
						* (1.0f - smoothstep01(Math.clamp((p - 0.74f) / 0.26f, 0.0f, 1.0f)));
					float spoonWave = phaseTag == MED_PHASE_CONSUMING ? scoopUp : cyc;
					yield new ThirdPersonHeldOverlay(
						false, prone ? 0.0f : (3.0f - 2.0f * spoonWave), 0.0f, 0.0f,
						prone ? 4.0f : (10.0f - 16.0f * spoonWave), 0.0f, 0.0f,
						BonePose.rot(prone ? -114.0f : (-46.0f - 3.0f * scoopDip), -28.0f, 4.0f),
						BonePose.flex(78.0f + 4.0f * scoopDip),
						BonePose.rot(
							prone ? -118.0f : lerp(-48.0f - 4.0f * scoopDip, -66.0f, spoonWave),
							lerp(32.0f + 4.0f * scoopDip, 38.0f, spoonWave),
							lerp(-4.0f, -6.0f, spoonWave)
						),
						BonePose.flex(lerp(76.0f, 94.0f, spoonWave)),
						false
					);
				}
				// Drinks & ration bar: right wrist swings cleanly to mouth with crisp sip/bite cadence!
				float mouthLift = phaseTag == MED_PHASE_CONSUMING
					? (smoothstep01(Math.clamp(p / 0.28f, 0.0f, 1.0f))
						* (1.0f - smoothstep01(Math.clamp((p - 0.76f) / 0.24f, 0.0f, 1.0f))))
					: cyc;
				boolean isDrink = MedicalAssetRegistry.isDrinkProvision(item);
				float sipTilt = isDrink ? (mouthLift * 11.0f) : (mouthLift * 6.0f);
				float biteBob = isDrink
					? ((float) Math.sin(p * Math.PI * 3.0f) * 2.0f * mouthLift)
					: ((float) Math.sin(p * Math.PI * 4.0f) * 4.5f * mouthLift);
				yield new ThirdPersonHeldOverlay(
					false, prone ? 0.0f : (-3.0f * mouthLift), 0.0f, 0.0f,
					prone ? -4.0f : (-sipTilt), 0.0f, 0.0f,
					BonePose.rot(
						prone ? -120.0f : (lerp(-48.0f, isDrink ? -64.0f : -65.0f, mouthLift) + biteBob),
						lerp(-28.0f, isDrink ? -40.0f : -38.0f, mouthLift),
						lerp(2.0f, 4.0f, mouthLift)
					),
					BonePose.flex(lerp(74.0f, isDrink ? 90.0f : 92.0f, mouthLift)),
					BonePose.rot(prone ? -114.0f : -26.0f, 22.0f, -6.0f),
					BonePose.flex(64.0f),
					false
				);
			}
			case MedicalClientState.ANIM_TREAT_ALLY_KNEEL -> new ThirdPersonHeldOverlay(
				!prone, prone ? 0.0f : 22.0f, 0.0f, 0.0f,
				prone ? 10.0f : 26.0f, 0.0f, 0.0f,
				BonePose.rot(prone ? -116.0f : (-66.0f - wave * 6.0f), -14.0f, 4.0f),
				BonePose.flex(58.0f + wave * 10.0f),
				BonePose.rot(prone ? -116.0f : (-62.0f + wave * 6.0f), 14.0f, -4.0f),
				BonePose.flex(62.0f - wave * 10.0f),
				false
			);
			case MedicalClientState.ANIM_VOMIT_BEND -> new ThirdPersonHeldOverlay(
				!prone, prone ? 0.0f : 36.0f, 0.0f, 0.0f,
				prone ? 14.0f : 32.0f, 0.0f, 0.0f,
				BonePose.rot(prone ? -112.0f : -42.0f, -10.0f, 8.0f),
				BonePose.flex(54.0f),
				BonePose.rot(prone ? -112.0f : -42.0f, 10.0f, -8.0f),
				BonePose.flex(54.0f),
				false
			);
			default -> null;
		};
	}

	/**
	 * Composes a solved {@link ThirdPersonHeldOverlay} onto an existing 11-bone {@link Pose11},
	 * preserving legs/pelvis (or applying kneeling crouch when requested) and blending non-null arms.
	 */
	public static Pose11 applyOverlay(Pose11 base, ThirdPersonHeldOverlay ov) {
		if (base == null || ov == null) {
			return base;
		}
		BonePose p = base.pelvis();
		BonePose t = base.torso();
		BonePose h = base.head();
		BonePose rLU = base.rightLegUpper();
		BonePose rLL = base.rightLegLower();
		BonePose lLU = base.leftLegUpper();
		BonePose lLL = base.leftLegLower();
		if (ov.crouchOverride() && p.posY() > -0.18f) {
			p = new BonePose(p.posX(), p.posY() - 0.22f, p.posZ(), p.rotXDeg(), p.rotYDeg(), p.rotZDeg());
			rLU = BonePose.rot(Math.min(rLU.rotXDeg(), -34.0f), rLU.rotYDeg(), rLU.rotZDeg());
			lLU = BonePose.rot(Math.min(lLU.rotXDeg(), -34.0f), lLU.rotYDeg(), lLU.rotZDeg());
			rLL = BonePose.flex(Math.max(rLL.rotXDeg(), 68.0f));
			lLL = BonePose.flex(Math.max(lLL.rotXDeg(), 68.0f));
		}
		return new Pose11(
			p,
			new BonePose(
				t.posX(), t.posY(), t.posZ(),
				t.rotXDeg() + ov.torsoPitchBiasDeg(),
				t.rotYDeg() + ov.torsoYawBiasDeg(),
				t.rotZDeg() + ov.torsoRollBiasDeg()
			),
			new BonePose(
				h.posX(), h.posY(), h.posZ(),
				Math.clamp(h.rotXDeg() + ov.headPitchBiasDeg(), -75.0f, 75.0f),
				Math.clamp(h.rotYDeg() + ov.headYawBiasDeg(), -75.0f, 75.0f),
				Math.clamp(h.rotZDeg() + ov.headRollBiasDeg(), -35.0f, 35.0f)
			),
			ov.rightArmUpper() != null ? ov.rightArmUpper() : base.rightArmUpper(),
			ov.rightArmLower() != null ? ov.rightArmLower() : base.rightArmLower(),
			ov.leftArmUpper() != null ? ov.leftArmUpper() : base.leftArmUpper(),
			ov.leftArmLower() != null ? ov.leftArmLower() : base.leftArmLower(),
			rLU, rLL, lLU, lLL,
			base.proneBarrelRoll()
		);
	}

	private static float lerp(float a, float b, float t) {
		return a + (b - a) * Math.clamp(t, 0.0f, 1.0f);
	}

	private static float smoothstep01(float x) {
		float c = Math.clamp(Float.isFinite(x) ? x : 0.0f, 0.0f, 1.0f);
		return c * c * (3.0f - 2.0f * c);
	}

	private static float safe(float v) {
		return Float.isFinite(v) ? v : 0.0f;
	}
}
