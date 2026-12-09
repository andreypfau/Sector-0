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
		float headPitchDeg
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
				prone, rolling, downed, 0.0f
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
				prone, rolling, downed, headPitchDeg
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
			float wind = ap < 0.25f ? (ap / 0.25f) : (1.0f - smoothstep01((ap - 0.25f) / 0.20f));
			float whip = smoothstep01((ap - 0.18f) / 0.34f);
			float settle = smoothstep01((ap - 0.62f) / 0.38f);
			float rUX = lerp(lerp(-124.0f, -34.0f, whip), -18.0f, settle) - 10.0f * wind;
			float rElb = lerp(lerp(76.0f, 24.0f, whip), 48.0f, settle);
			float lUX = lerp(-70.0f, -24.0f, whip);
			float lElb = lerp(22.0f, 52.0f, whip);
			float torY = lerp(22.0f, -16.0f, whip) * (1.0f - settle);
			if (prone) {
				rUX = Math.min(rUX, -104.0f);
				lUX = -114.0f;
			}
			return new ThirdPersonHeldOverlay(
				false, prone ? 0.0f : (8.0f * whip * (1.0f - settle)), torY, 0.0f,
				0.0f, -torY * 0.6f, 0.0f,
				BonePose.rot(rUX, lerp(16.0f, -20.0f, whip), lerp(16.0f, -6.0f, whip)), BonePose.flex(rElb),
				BonePose.rot(lUX, 12.0f, -4.0f), BonePose.flex(lElb),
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

		// 3) Live grenade cook / pin-pull poses
		boolean hasRightGren = EquipmentAssetRegistry.isGrenadeItemId(ctx.rightItemId());
		boolean hasLeftGren = EquipmentAssetRegistry.isGrenadeItemId(ctx.leftItemId());
		if ((hasRightGren || hasLeftGren) && (ctx.grenadeSpoonPopped() || ctx.grenadePinPulled())) {
			boolean onRight = hasRightGren || !hasLeftGren;
			if (ctx.grenadeSpoonPopped()) {
				// Authentic infantry overhand throw windup!
				float sign = onRight ? 1.0f : -1.0f;
				BonePose throwUpper = BonePose.rot(prone ? -122.0f : -126.0f, sign * 18.0f, sign * 18.0f);
				BonePose throwLower = BonePose.flex(72.0f);
				BonePose aimUpper = BonePose.rot(prone ? -114.0f : -72.0f, sign * 8.0f, -sign * 4.0f);
				BonePose aimLower = BonePose.flex(18.0f);
				return new ThirdPersonHeldOverlay(
					false, prone ? 0.0f : -4.0f, sign * 22.0f, 0.0f,
					0.0f, -sign * 18.0f, 0.0f,
					onRight ? throwUpper : aimUpper, onRight ? throwLower : aimLower,
					onRight ? aimUpper : throwUpper, onRight ? aimLower : throwLower,
					false
				);
			}
			// Pin pull: both bent forearms brought together at chest level
			float pullOsc = (float) Math.sin(t * 5.0f) * 6.0f;
			return new ThirdPersonHeldOverlay(
				false, prone ? 0.0f : 4.0f, 0.0f, 0.0f,
				prone ? 6.0f : 14.0f, 0.0f, 0.0f,
				BonePose.rot(prone ? -116.0f : -44.0f, -28.0f, -4.0f), BonePose.flex(90.0f),
				BonePose.rot(prone ? -116.0f : -46.0f, 32.0f - pullOsc, 4.0f), BonePose.flex(94.0f + pullOsc),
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
				float shX = prone ? -112.0f : (-44.0f + pitchFollow + walkBob * 0.75f + breath * 1.0f);
				float elb = prone ? 72.0f : 92.0f;
				return new ThirdPersonHeldOverlay(
					false, prone ? 0.0f : 3.0f, 0.0f, 0.0f,
					0.0f, 0.0f, 0.0f,
					BonePose.rot(shX, -24.0f, 4.0f), BonePose.flex(elb),
					BonePose.rot(shX, 24.0f, -4.0f), BonePose.flex(elb),
					true
				);
			}
			// TWO_HAND_CRADLE_MEDIUM (held helmet, plate, IFAK, CMS, splint, MRE, RPG warheads)
			float shX = prone ? -114.0f : (-46.0f + pitchFollow + walkBob * 0.6f + breath * 0.9f);
			float elb = prone ? 76.0f : 95.0f;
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
			return null; // Keep authentic prone army-crawl arms when prone with compact 1H item
		}
		BonePose rUpper = null;
		BonePose rLower = null;
		BonePose lUpper = null;
		BonePose lLower = null;
		if (right1H) {
			float sway = sinW * 6.5f;
			boolean isRadio = EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(ctx.rightItemId());
			boolean isGren = EquipmentAssetRegistry.isGrenadeItemId(ctx.rightItemId());
			float shX = (isRadio ? -46.5f : (isGren ? -47.5f : -46.5f)) + pitchFollow + sway + breath * 0.9f;
			float shY = isRadio ? -20.0f : -16.0f;
			float elb = 64.0f;
			rUpper = BonePose.rot(shX, shY, 4.0f);
			rLower = BonePose.flex(elb);
		}
		if (left1H) {
			float sway = -sinW * 6.5f;
			boolean isRadio = EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(ctx.leftItemId());
			boolean isGren = EquipmentAssetRegistry.isGrenadeItemId(ctx.leftItemId());
			float shX = (isRadio ? -46.5f : (isGren ? -47.5f : -46.5f)) + pitchFollow + sway + breath * 0.9f;
			float shY = isRadio ? 20.0f : 16.0f;
			float elb = 64.0f;
			lUpper = BonePose.rot(shX, shY, -4.0f);
			lLower = BonePose.flex(elb);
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
				float plunge = Math.max(0.0f, (float) Math.sin(t * 3.6f));
				yield new ThirdPersonHeldOverlay(
					false, prone ? 0.0f : 6.0f, 0.0f, 0.0f,
					prone ? 10.0f : 22.0f, 0.0f, 0.0f,
					BonePose.rot(prone ? -114.0f : (-58.0f + plunge * 8.0f), -36.0f, 4.0f),
					BonePose.flex(84.0f + plunge * 14.0f),
					BonePose.rot(prone ? -116.0f : -38.0f, 38.0f, 6.0f),
					BonePose.flex(92.0f),
					false
				);
			}
			case MedicalClientState.ANIM_SELF_PILLS -> {
				float sip = Math.max(0.0f, (float) Math.sin(t * 4.2f));
				yield new ThirdPersonHeldOverlay(
					false, prone ? 0.0f : (-4.0f * sip), 0.0f, 0.0f,
					prone ? 0.0f : (-12.0f * sip), 0.0f, 0.0f,
					BonePose.rot(prone ? -118.0f : (-52.0f - 10.0f * sip), -20.0f, -4.0f),
					BonePose.flex(84.0f + 12.0f * sip),
					BonePose.rot(prone ? -114.0f : -28.0f, 22.0f, 4.0f),
					BonePose.flex(84.0f),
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
				float cyc = 0.5f + 0.5f * (float) Math.sin(t * 3.8f);
				boolean spoonFood = MedicalAssetRegistry.ID_MRE_RATION.equals(item)
					|| MedicalAssetRegistry.ID_TUSHONKA_CAN.equals(item);
				if (spoonFood) {
					yield new ThirdPersonHeldOverlay(
						false, prone ? 0.0f : 4.0f, 0.0f, 0.0f,
						prone ? 4.0f : (8.0f - 14.0f * cyc), 0.0f, 0.0f,
						BonePose.rot(prone ? -114.0f : -34.0f, -24.0f, -4.0f),
						BonePose.flex(90.0f),
						BonePose.rot(prone ? -118.0f : (-54.0f - 32.0f * cyc), 26.0f, 6.0f),
						BonePose.flex(94.0f + 22.0f * cyc),
						false
					);
				}
				// Drinks & ration bar: smooth raise right in front of mouth (Z = -0.38..-0.48 m, zero head clipping!)
				yield new ThirdPersonHeldOverlay(
					false, prone ? 0.0f : (-4.0f * cyc), 0.0f, 0.0f,
					prone ? -4.0f : (-14.0f * cyc), 0.0f, 0.0f,
					BonePose.rot(prone ? -120.0f : (-54.0f - 10.0f * cyc), -20.0f, -4.0f),
					BonePose.flex(84.0f + 14.0f * cyc),
					BonePose.rot(prone ? -114.0f : -22.0f, 18.0f, 4.0f),
					BonePose.flex(72.0f),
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
			rLU, rLL, lLU, lLL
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
