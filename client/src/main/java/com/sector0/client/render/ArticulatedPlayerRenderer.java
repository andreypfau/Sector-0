package com.sector0.client.render;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.math.Axis;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.gear.GearClientState;
import com.sector0.client.gear.GearWorldRenderer;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.PeerMedicalVisualSync;
import com.sector0.client.protocol.Sector0Messages.PeerRadioVisual;
import com.sector0.client.protocol.Sector0Messages.PeerUavVisualEntry;
import com.sector0.client.protocol.Sector0Messages.PlayerBodyAnimSync;
import com.sector0.client.protocol.Sector0Messages.PlayerGearSync;
import com.sector0.client.protocol.Sector0Messages.PlayerWeaponVisualSync;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.render.ArticulatedPlayerPose.BonePose;
import com.sector0.client.render.ArticulatedPlayerPose.FirstPersonVisibilityMask;
import com.sector0.client.render.ArticulatedPlayerPose.Pose11;
import com.sector0.client.render.ArticulatedPlayerPose.PoseInput;
import com.sector0.client.render.HeldItemPoseLibrary.ThirdPersonHeldOverlay;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.weapon.FirstPersonArmRenderer;
import com.sector0.client.weapon.WeaponAssetRegistry;
import com.sector0.client.weapon.WeaponClientState;
import com.sector0.client.weapon.WeaponWorldRenderer;
import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
import com.sector0.client.weapon.ui.MagPackingScreen;
import net.minecraft.world.entity.HumanoidArm;
import net.minecraft.client.Minecraft;
import net.minecraft.client.model.geom.ModelPart;
import net.minecraft.client.model.player.PlayerModel;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.player.AbstractClientPlayer;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.state.AvatarRenderState;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.resources.model.EquipmentAssetManager;
import net.minecraft.client.resources.model.EquipmentClientInfo;
import net.minecraft.core.BlockPos;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.util.Mth;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.player.PlayerModelType;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.DyedItemColor;
import net.minecraft.world.item.equipment.EquipmentAsset;
import net.minecraft.world.item.equipment.Equippable;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix3f;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

/**
 * 11-bone 2-segment articulated player body renderer for both 3P avatars (F5 + remote peers) and
 * visible 1P local torso/legs/armor/bandages. Splits Classic (4px) and Slim (3px) {@code 64x64} skins,
 * 2nd overlay layers, and vanilla/dyed {@code 64x32} armor across elbow and knee joints with sealed end-caps,
 * while migrating {@code Sector0EquipmentLayer} cleanly onto the articulated skeleton.
 */
public final class ArticulatedPlayerRenderer {
	private static final float PX = 1.0f / 16.0f;
	private static final float PELVIS_Y_M = 12.0f * PX; // 0.75 m above feet
	private static final float SEG_H_M = 6.0f * PX;     // 0.375 m per upper/lower limb segment
	private static final float TORSO_H_M = 12.0f * PX;  // 0.75 m torso height
	private static final float HEAD_SIZE_M = 8.0f * PX; // 0.50 m head cube
	private static final float OVERLAY_INFLATE_M = 0.25f * PX;
	private static int lastLocalNonFirearmSlot = -1;
	private static long localNonFirearmDrawStartNs;
	private static final float NON_FIREARM_DRAW_DURATION_S = 0.24f;
	private static boolean prevFirstPersonArmsVisible;
	private static long fpArmsAppearStartNs;
	private static final float FP_ARMS_APPEAR_DURATION_S = 0.26f;
	private static final float ARMOR_OUTER_INFLATE_M = 0.55f * PX;
	private static final float ARMOR_INNER_INFLATE_M = 0.32f * PX;
	private static final float SOCKET_INSET_M = 0.0025f;
	private static final float WAIST_RING_Y_M = 2.5f * PX;
	private static final class PlayerHitFlinchState {
		long startMs = Long.MIN_VALUE;
		long armorSuppressUntilMs = Long.MIN_VALUE;
		com.sector0.client.protocol.Sector0Messages.BodyZone zone = com.sector0.client.protocol.Sector0Messages.BodyZone.THORAX;
		float localDirRight;
		float localDirFwd;
	}

	private static final ConcurrentHashMap<Integer, PlayerHitFlinchState> PLAYER_HIT_FLINCH = new ConcurrentHashMap<>();
	private static final float PLAYER_HIT_FLINCH_DURATION_S = 0.38f;

	/**
	 * Suppresses body hit-flinch animation for a player struck on armor (vest/helmet) so armored hits
	 * play sound/spark effects ONLY with zero body flinch.
	 */
	public static void recordPlayerArmorImpact(int entityId, long nowMs) {
		PlayerHitFlinchState st = PLAYER_HIT_FLINCH.computeIfAbsent(entityId, k -> new PlayerHitFlinchState());
		st.armorSuppressUntilMs = nowMs + 140L;
		if (st.startMs != Long.MIN_VALUE && (nowMs - st.startMs) < 70L) {
			st.startMs = Long.MIN_VALUE;
		}
	}

	/**
	 * Starts a smooth anatomical hit-flinch animation when an unarmored bare body zone is struck.
	 */
	public static void recordPlayerUnarmoredFleshHit(
		int entityId,
		com.sector0.client.protocol.Sector0Messages.BodyZone zone,
		float localDirRight,
		float localDirFwd,
		long nowMs
	) {
		PlayerHitFlinchState st = PLAYER_HIT_FLINCH.computeIfAbsent(entityId, k -> new PlayerHitFlinchState());
		if (nowMs < st.armorSuppressUntilMs) {
			return;
		}
		float rx = Float.isFinite(localDirRight) ? localDirRight : 0.0f;
		float fz = Float.isFinite(localDirFwd) ? localDirFwd : -1.0f;
		float len = (float) Math.hypot(rx, fz);
		if (len > 1e-4f) {
			rx /= len;
			fz /= len;
		} else {
			rx = 0.0f;
			fz = -1.0f;
		}
		st.zone = zone != null ? zone : com.sector0.client.protocol.Sector0Messages.BodyZone.THORAX;
		st.localDirRight = rx;
		st.localDirFwd = fz;
		st.startMs = nowMs;
	}

	public static void clearPlayerHitFlinchForTests() {
		PLAYER_HIT_FLINCH.clear();
	}

	public static Pose11 applyPlayerHitFlinch(int entityId, Pose11 pose11, long nowMs, boolean firstPerson) {
		if (pose11 == null) {
			return null;
		}
		PlayerHitFlinchState st = PLAYER_HIT_FLINCH.get(entityId);
		if (st == null || st.startMs == Long.MIN_VALUE) {
			return pose11;
		}
		float ageS = (nowMs - st.startMs) * 0.001f;
		float env = com.sector0.client.vfx.RagdollNpcManager.computeHitFlinchEnvelope(ageS, PLAYER_HIT_FLINCH_DURATION_S);
		if (env <= 1e-4f) {
			if (ageS >= PLAYER_HIT_FLINCH_DURATION_S) {
				st.startMs = Long.MIN_VALUE;
			}
			return pose11;
		}
		float scale = firstPerson ? 0.42f : 1.0f;
		float e = env * scale;
		float dirR = st.localDirRight;
		float dirF = st.localDirFwd;

		float pelDy = 0.0f;
		float torRx = 0.0f, torRy = 0.0f, torRz = 0.0f;
		float headRx = 0.0f, headRy = 0.0f, headRz = 0.0f;
		float rArmRx = 0.0f, rArmRz = 0.0f;
		float lArmRx = 0.0f, lArmRz = 0.0f;
		float rLegRx = 0.0f, lLegRx = 0.0f;

		switch (st.zone) {
			case HEAD -> {
				headRx += -dirF * 28.0f * e;
				headRz += dirR * 22.0f * e;
				torRx += -dirF * 9.0f * e;
				rArmRx -= 10.0f * e;
				lArmRx -= 10.0f * e;
			}
			case RIGHT_ARM -> {
				torRy += 18.0f * e;
				torRz += -9.0f * e;
				rArmRx -= 26.0f * e;
				rArmRz += 24.0f * e;
				headRy -= 12.0f * e;
			}
			case LEFT_ARM -> {
				torRy -= 18.0f * e;
				torRz += 9.0f * e;
				lArmRx -= 26.0f * e;
				lArmRz -= 24.0f * e;
				headRy += 12.0f * e;
			}
			case RIGHT_LEG -> {
				pelDy = -0.07f * e;
				torRx += 14.0f * e;
				rLegRx += 22.0f * e;
				rArmRz += 14.0f * e;
				lArmRz -= 12.0f * e;
			}
			case LEFT_LEG -> {
				pelDy = -0.07f * e;
				torRx += 14.0f * e;
				lLegRx += 22.0f * e;
				rArmRz += 12.0f * e;
				lArmRz -= 14.0f * e;
			}
			default -> { // THORAX / STOMACH
				pelDy = -0.03f * e;
				torRx += -dirF * 19.0f * e;
				torRy += dirR * 15.0f * e;
				torRz += dirR * 11.0f * e;
				headRx += dirF * 11.0f * e;
				rArmRx -= 16.0f * e;
				lArmRx -= 16.0f * e;
				rArmRz += 14.0f * e;
				lArmRz -= 14.0f * e;
			}
		}

		BonePose p = pose11.pelvis();
		BonePose t = pose11.torso();
		BonePose h = pose11.head();
		BonePose ru = pose11.rightArmUpper();
		BonePose lu = pose11.leftArmUpper();
		BonePose rlu = pose11.rightLegUpper();
		BonePose llu = pose11.leftLegUpper();
		return new Pose11(
			new BonePose(p.posX(), p.posY() + pelDy, p.posZ(), p.rotXDeg(), p.rotYDeg(), p.rotZDeg()),
			new BonePose(t.posX(), t.posY(), t.posZ(), t.rotXDeg() + torRx, t.rotYDeg() + torRy, t.rotZDeg() + torRz),
			new BonePose(h.posX(), h.posY(), h.posZ(), h.rotXDeg() + headRx, h.rotYDeg() + headRy, h.rotZDeg() + headRz),
			new BonePose(ru.posX(), ru.posY(), ru.posZ(), ru.rotXDeg() + rArmRx, ru.rotYDeg(), ru.rotZDeg() + rArmRz),
			pose11.rightArmLower(),
			new BonePose(lu.posX(), lu.posY(), lu.posZ(), lu.rotXDeg() + lArmRx, lu.rotYDeg(), lu.rotZDeg() + lArmRz),
			pose11.leftArmLower(),
			new BonePose(rlu.posX(), rlu.posY(), rlu.posZ(), rlu.rotXDeg() + rLegRx, rlu.rotYDeg(), rlu.rotZDeg()),
			pose11.rightLegLower(),
			new BonePose(llu.posX(), llu.posY(), llu.posZ(), llu.rotXDeg() + lLegRx, llu.rotYDeg(), llu.rotZDeg()),
			pose11.leftLegLower(),
			pose11.proneBarrelRoll()
		);
	}

	private static final Pose11Crossfader POSE_CROSSFADER = new Pose11Crossfader();
	private static float smoothFpRearM = ArticulatedPlayerPose.DEFAULT_FP_REAR_OFFSET_M;
	private static float smoothFpDropYM = 0.0f;
	private static long lastFpOffsetNs = 0L;
	private static long lastLocalRollActiveNs = 0L;
	private static final long FP_ROLL_HIDE_COOLDOWN_NS = 180_000_000L;

	/**
	 * True while a local 1P combat roll is active or unwinding through the crossfader so tucked legs,
	 * pants, and torso never swing across the first-person camera lens.
	 */
	public static boolean shouldSuppressFirstPersonBodyDuringRoll(boolean rolling, long nowNs, long lastRollNs) {
		return rolling || (lastRollNs > 0L && nowNs >= lastRollNs && (nowNs - lastRollNs) < FP_ROLL_HIDE_COOLDOWN_NS);
	}

	/**
	 * Clamps the first-person local body vertical anchor against the live camera eye Y so stepping
	 * onto half-slabs or stairs (where entity Y jumps ahead of Minecraft's smoothed camera eyeHeight)
	 * can never lift the 1P torso or plate carrier up into the camera lens.
	 */
	public static double clampFirstPersonBodyOriginY(double rawBodyY, double camY, float neckLocalY, boolean prone) {
		if (!Double.isFinite(rawBodyY) || !Double.isFinite(camY) || !Float.isFinite(neckLocalY)) {
			return rawBodyY;
		}
		double minClearBelowEyeM = prone ? 0.09 : 0.12;
		double maxSafeBodyY = camY - ((double) neckLocalY + minClearBelowEyeM);
		return Math.min(rawBodyY, maxSafeBodyY);
	}

	/**
	 * Full 11-bone forward-kinematics transform bundle in entity-local space ({@code -Z} forward, {@code +Y} up, {@code +X} right).
	 */
	public record ArticulatedSkeleton11(
		Matrix4f pelvisM,
		Matrix4f torsoM,
		Matrix4f headM,
		Matrix4f rArmUM,
		Matrix4f rArmLM,
		Matrix4f lArmUM,
		Matrix4f lArmLM,
		Matrix4f rLegUM,
		Matrix4f rLegLM,
		Matrix4f lLegUM,
		Matrix4f lLegLM
	) {
		public Vector3f rightWristPos() {
			return rArmLM.transformPosition(0.0f, -SEG_H_M + 0.045f, 0.0f, new Vector3f());
		}

		public Vector3f leftWristPos() {
			return lArmLM.transformPosition(0.0f, -SEG_H_M + 0.045f, 0.0f, new Vector3f());
		}

		public Vector3f rightHandTipPos() {
			return rArmLM.transformPosition(0.0f, -SEG_H_M, 0.0f, new Vector3f());
		}

		public Vector3f leftHandTipPos() {
			return lArmLM.transformPosition(0.0f, -SEG_H_M, 0.0f, new Vector3f());
		}

		public Vector3f torsoUpDir() {
			return torsoM.transformDirection(0.0f, 1.0f, 0.0f, new Vector3f()).normalize();
		}

		public Vector3f torsoForwardDir() {
			return torsoM.transformDirection(0.0f, 0.0f, -1.0f, new Vector3f()).normalize();
		}
	}

	/**
	 * Entity-space hand socket bundle used to weld 3rd-person rifles physically into the articulated 11-bone hands.
	 */
	public record ArticulatedHandAnchors(
		Vector3f rightWrist,
		Vector3f leftWrist,
		Vector3f upRef,
		Vector3f fallbackForward,
		boolean twoHanded,
		boolean rolling,
		float cantRollDeg
	) {
	}

	public static ArticulatedSkeleton11 computeSkeletonMatrices(Pose11 pose11, boolean slim) {
		int armW = slim ? 3 : 4;
		float shoulderX = (4.0f + armW * 0.5f) * PX;
		Matrix4f pelvisM = applyPelvisTransform(new Matrix4f(), pose11);

		Matrix4f torsoM = applyBone(pelvisM, 0.0f, 0.0f, 0.0f, pose11.torso());
		Matrix4f headM = applyBone(torsoM, 0.0f, TORSO_H_M, 0.0f, pose11.head());
		float[] rClav = ArticulatedPlayerPose.computeClavicleOffsetM(pose11.rightArmUpper(), true);
		float[] lClav = ArticulatedPlayerPose.computeClavicleOffsetM(pose11.leftArmUpper(), false);
		Matrix4f rArmUM = applyBone(torsoM, shoulderX + rClav[0], TORSO_H_M - 2.0f * PX + rClav[1], rClav[2], pose11.rightArmUpper());
		Matrix4f rArmLM = new Matrix4f(rArmUM)
			.translate(0.0f, -SEG_H_M, 0.0f)
			.rotateX((float) Math.toRadians(pose11.rightArmLower().rotXDeg()));
		Matrix4f lArmUM = applyBone(torsoM, -shoulderX + lClav[0], TORSO_H_M - 2.0f * PX + lClav[1], lClav[2], pose11.leftArmUpper());
		Matrix4f lArmLM = new Matrix4f(lArmUM)
			.translate(0.0f, -SEG_H_M, 0.0f)
			.rotateX((float) Math.toRadians(pose11.leftArmLower().rotXDeg()));

		float rHipSeat = ArticulatedPlayerPose.computeHipSocketSeatM(pose11.rightLegUpper());
		float lHipSeat = ArticulatedPlayerPose.computeHipSocketSeatM(pose11.leftLegUpper());
		Matrix4f rLegUM = applyBone(pelvisM, 2.0f * PX, rHipSeat, 0.0f, pose11.rightLegUpper());
		Matrix4f rLegLM = new Matrix4f(rLegUM)
			.translate(0.0f, -SEG_H_M, 0.0f)
			.rotateX((float) Math.toRadians(-pose11.rightLegLower().rotXDeg()));
		Matrix4f lLegUM = applyBone(pelvisM, -2.0f * PX, lHipSeat, 0.0f, pose11.leftLegUpper());
		Matrix4f lLegLM = new Matrix4f(lLegUM)
			.translate(0.0f, -SEG_H_M, 0.0f)
			.rotateX((float) Math.toRadians(-pose11.leftLegLower().rotXDeg()));

		return new ArticulatedSkeleton11(
			pelvisM, torsoM, headM, rArmUM, rArmLM, lArmUM, lArmLM, rLegUM, rLegLM, lLegUM, lLegLM
		);
	}

	private static Matrix4f applyPelvisTransform(Matrix4f mat, Pose11 pose11) {
		BonePose p = pose11.pelvis();
		mat.translation(p.posX(), PELVIS_Y_M + p.posY(), p.posZ())
			.rotateY((float) Math.toRadians(-p.rotYDeg()))
			.rotateX((float) Math.toRadians(-p.rotXDeg()));
		if (pose11.proneBarrelRoll()) {
			// Spin around longitudinal spine (+Y before pitch) so prone lateral barrel roll goes shoulder -> back -> shoulder -> belly!
			mat.rotateY((float) Math.toRadians(p.rotZDeg()));
		} else {
			mat.rotateZ((float) Math.toRadians(p.rotZDeg()));
		}
		return mat;
	}

	private static void applyPelvisTransform(PoseStack poseStack, Pose11 pose11) {
		BonePose p = pose11.pelvis();
		poseStack.translate(p.posX(), PELVIS_Y_M + p.posY(), p.posZ());
		poseStack.rotateDegrees(Axis.YP, -p.rotYDeg());
		poseStack.rotateDegrees(Axis.XP, -p.rotXDeg());
		if (pose11.proneBarrelRoll()) {
			poseStack.rotateDegrees(Axis.YP, p.rotZDeg());
		} else {
			poseStack.rotateDegrees(Axis.ZP, p.rotZDeg());
		}
	}

	/**
	 * Replaces the 3P arm segment transforms with exact 2-bone analytic IK locking the articulated hands
	 * directly onto the rifle's real {@code hand_right_ik} (pistol grip) and {@code hand_left_ik} (handguard/foregrip)
	 * while preserving natural downward/ground-planted elbow orientation.
	 */
	public static ArticulatedSkeleton11 applyThirdPersonWeaponArmIk(
		ArticulatedSkeleton11 skel,
		boolean slim,
		Vector3f rightWristTarget,
		Vector3f leftWristTarget,
		boolean twoHanded,
		boolean leftHandWeapon,
		Vector3f rightElbowPole,
		Vector3f leftElbowPole
	) {
		return applyThirdPersonWeaponArmIk(
			skel, slim, rightWristTarget, leftWristTarget,
			twoHanded ? 1.0f : 0.0f, leftHandWeapon, rightElbowPole, leftElbowPole
		);
	}

	/**
	 * Overload supporting smooth {@code supportIkBlend01} ([0..1]) so the 3P support hand glides seamlessly
	 * from FK reload/pouch back onto the handguard IK target without a 1-frame teleport at reload end!
	 */
	public static ArticulatedSkeleton11 applyThirdPersonWeaponArmIk(
		ArticulatedSkeleton11 skel,
		boolean slim,
		Vector3f rightWristTarget,
		Vector3f leftWristTarget,
		float supportIkBlend01,
		boolean leftHandWeapon,
		Vector3f rightElbowPole,
		Vector3f leftElbowPole
	) {
		if (skel == null) {
			return null;
		}
		int armW = slim ? 3 : 4;
		float shoulderX = (4.0f + armW * 0.5f) * PX;
		Matrix4f rArmUM = skel.rArmUM();
		Matrix4f rArmLM = skel.rArmLM();
		Matrix4f lArmUM = skel.lArmUM();
		Matrix4f lArmLM = skel.lArmLM();

		float supBlend = Math.clamp(Float.isFinite(supportIkBlend01) ? supportIkBlend01 : 0.0f, 0.0f, 1.0f);
		float rBlend = leftHandWeapon ? supBlend : 1.0f;
		float lBlend = leftHandWeapon ? 1.0f : supBlend;
		boolean solveRight = rBlend > 1e-3f && rightWristTarget != null && rightWristTarget.isFinite();
		boolean solveLeft = lBlend > 1e-3f && leftWristTarget != null && leftWristTarget.isFinite();

		if (solveRight) {
			Vector3f rTarget = rBlend >= 0.999f
				? rightWristTarget
				: skel.rightHandTipPos().lerp(rightWristTarget, rBlend);
			Vector3f rShoulder = skel.rArmUM().getTranslation(new Vector3f());
			float rDist = rShoulder.distance(rTarget);
			float rSeg = Math.max(SEG_H_M, Math.min(SEG_H_M * 1.18f, rDist * 0.525f));
			var rIk = FirstPersonArmRenderer.solveTwoBoneArmIk(rShoulder, rTarget, rightElbowPole, rSeg, rSeg);
			Vector3f rHinge = computeStableArmHingeAxis(rShoulder, rIk.elbow(), rIk.wrist(), rightElbowPole);
			rArmUM = buildLimbSegmentMatrixWithHinge(rShoulder, rIk.elbow(), rHinge, rightElbowPole);
			rArmLM = buildLimbSegmentMatrixWithHinge(rIk.elbow(), rIk.wrist(), rHinge, rightElbowPole);
		}
		if (solveLeft) {
			Vector3f lTarget = lBlend >= 0.999f
				? leftWristTarget
				: skel.leftHandTipPos().lerp(leftWristTarget, lBlend);
			Vector3f lShoulder = skel.lArmUM().getTranslation(new Vector3f());
			float lDist = lShoulder.distance(lTarget);
			float lSeg = Math.max(SEG_H_M, Math.min(SEG_H_M * 1.18f, lDist * 0.525f));
			var lIk = FirstPersonArmRenderer.solveTwoBoneArmIk(lShoulder, lTarget, leftElbowPole, lSeg, lSeg);
			Vector3f lHinge = computeStableArmHingeAxis(lShoulder, lIk.elbow(), lIk.wrist(), leftElbowPole);
			lArmUM = buildLimbSegmentMatrixWithHinge(lShoulder, lIk.elbow(), lHinge, leftElbowPole);
			lArmLM = buildLimbSegmentMatrixWithHinge(lIk.elbow(), lIk.wrist(), lHinge, leftElbowPole);
		}

		return new ArticulatedSkeleton11(
			skel.pelvisM(), skel.torsoM(), skel.headM(),
			rArmUM, rArmLM, lArmUM, lArmLM,
			skel.rLegUM(), skel.rLegLM(), skel.lLegUM(), skel.lLegLM()
		);
	}

	/**
	 * Computes a single shared elbow hinge axis (+X) strictly perpendicular to the 2-bone IK bend plane
	 * so upper arm and forearm ALWAYS share an identical non-twisting frame (zero bowtie twist or texture shake
	 * when looking sharply up/down or lying prone).
	 */
	private static Vector3f computeStableArmHingeAxis(
		Vector3f shoulder,
		Vector3f elbow,
		Vector3f wrist,
		Vector3f poleHint
	) {
		Vector3f upperDir = new Vector3f(elbow).sub(shoulder);
		Vector3f lowerDir = new Vector3f(wrist).sub(elbow);
		// upperDir x lowerDir guarantees axisZ = hinge x (-segDir) aligns strictly WITH the outward elbow bend
		// bisector (upperDir - lowerDir) across ALL bend angles (0..180 deg) with zero 180-deg flip past 90 deg!
		Vector3f hinge = new Vector3f(upperDir).cross(lowerDir);
		if (hinge.lengthSquared() < 1e-6f) {
			Vector3f armSpan = new Vector3f(wrist).sub(shoulder);
			Vector3f pole = (poleHint != null && poleHint.isFinite() && poleHint.lengthSquared() > 1e-4f)
				? new Vector3f(poleHint)
				: new Vector3f(0.0f, -0.8f, 0.4f);
			hinge.set(pole).cross(armSpan);
			if (hinge.lengthSquared() < 1e-6f) {
				return new Vector3f(1.0f, 0.0f, 0.0f);
			}
			hinge.normalize();
			Vector3f spanUp = new Vector3f(armSpan);
			if (spanUp.lengthSquared() > 1e-6f) {
				spanUp.normalize().negate();
				if (new Vector3f(hinge).cross(spanUp).dot(pole) < 0.0f) {
					hinge.negate();
				}
			}
			return hinge;
		}
		return hinge.normalize();
	}

	private static Matrix4f buildLimbSegmentMatrixWithHinge(
		Vector3f start,
		Vector3f end,
		Vector3f sharedHingeX,
		Vector3f poleHint
	) {
		Vector3f delta = new Vector3f(end).sub(start);
		float len = delta.length();
		if (!Float.isFinite(len) || len < 1e-4f) {
			return new Matrix4f().translation(start);
		}
		// Limb box spans y = 0 (start) -> y = -SEG_H_M (end), so +Y points from end back to start!
		Vector3f axisY = new Vector3f(delta).div(-len);
		Vector3f axisX = new Vector3f(sharedHingeX).fma(-sharedHingeX.dot(axisY), axisY);
		if (axisX.lengthSquared() < 1e-5f) {
			Vector3f pole = (poleHint != null && poleHint.isFinite() && poleHint.lengthSquared() > 1e-4f)
				? new Vector3f(poleHint)
				: new Vector3f(0.0f, -0.8f, 0.4f);
			axisX.set(axisY).cross(pole);
			if (axisX.lengthSquared() < 1e-5f) {
				axisX.set(Math.abs(axisY.x) > 0.9f ? 0.0f : 1.0f, 0.0f, Math.abs(axisY.x) > 0.9f ? 1.0f : 0.0f);
				axisX.fma(-axisX.dot(axisY), axisY);
			}
		}
		axisX.normalize();
		Vector3f axisZ = new Vector3f(axisX).cross(axisY).normalize();

		float yScale = Math.clamp(len / SEG_H_M, 0.84f, 1.18f);
		return new Matrix4f(
			axisX.x, axisX.y, axisX.z, 0.0f,
			axisY.x * yScale, axisY.y * yScale, axisY.z * yScale, 0.0f,
			axisZ.x, axisZ.y, axisZ.z, 0.0f,
			start.x, start.y, start.z, 1.0f
		);
	}

	private static volatile EquipmentAssetManager equipmentAssets;
	private static volatile PlayerModel cachedClassicModel;
	private static volatile PlayerModel cachedSlimModel;
	private static final Map<Integer, Boolean> CLIMBING_BY_ENTITY = new ConcurrentHashMap<>();
	private static final Map<Integer, Float> PRONE_TRANSITION_BY_ENTITY = new ConcurrentHashMap<>();
	private static final Map<Integer, Float> LAST_BODY_YAW_BY_ENTITY = new ConcurrentHashMap<>();
	private static final Map<Integer, Float> PRONE_TURN_SHUFFLE_BY_ENTITY = new ConcurrentHashMap<>();
	private static final Map<Integer, Integer> LAST_FIRE_SEQ_BY_ENTITY = new ConcurrentHashMap<>();
	private static final Map<Integer, Float> FIRE_KICK_BY_ENTITY = new ConcurrentHashMap<>();
	private static final Map<Integer, Long> LAST_POSE_INPUT_NS_BY_ENTITY = new ConcurrentHashMap<>();
	private static final Map<Integer, RemoteActionInterp> REMOTE_ACTION_INTERP = new ConcurrentHashMap<>();
	private static final Map<Integer, RemoteRollInterp> REMOTE_ROLL_INTERP = new ConcurrentHashMap<>();
	private static final Map<Integer, TurnInPlaceState> TURN_IN_PLACE_BY_ENTITY = new ConcurrentHashMap<>();
	private static final Map<Integer, Float> LAST_EFFECTIVE_BODY_YAW_BY_ENTITY = new ConcurrentHashMap<>();
	private static final Map<Integer, RemoteParkourAnchorCache> REMOTE_PARKOUR_ANCHORS = new ConcurrentHashMap<>();
	private static final Map<Integer, RemoteLandingState> REMOTE_LANDING_BY_ENTITY = new ConcurrentHashMap<>();

	private static final class RemoteLandingState {
		boolean wasAirborne;
		float airDurationS;
		float compression01;
		long lastNs;
	}

	private static float stepRemoteLandingCompression(int entityId, boolean airborneNow, long nowNs) {
		RemoteLandingState st = REMOTE_LANDING_BY_ENTITY.computeIfAbsent(entityId, k -> new RemoteLandingState());
		float dtS = st.lastNs == 0L ? 0.016f : Math.clamp((nowNs - st.lastNs) * 1e-9f, 0.0f, 0.08f);
		st.lastNs = nowNs;
		if (airborneNow) {
			st.airDurationS += dtS;
			st.compression01 = 0.0f;
		} else {
			if (st.wasAirborne && st.airDurationS > 0.14f) {
				st.compression01 = Math.clamp(st.airDurationS / 0.55f, 0.32f, 1.0f);
			}
			st.airDurationS = 0.0f;
			if (st.compression01 > 0.0f) {
				st.compression01 = Math.max(0.0f, st.compression01 - dtS / 0.30f);
			}
		}
		st.wasAirborne = airborneNow;
		return st.compression01 * st.compression01 * (3.0f - 2.0f * st.compression01);
	}

	/** Returns the latest world-pass effective body yaw (including turn-in-place offset) for muzzle/shell alignment. */
	public static float lastEffectiveBodyYaw(int entityId, float fallbackBodyYawDeg) {
		Float v = LAST_EFFECTIVE_BODY_YAW_BY_ENTITY.get(entityId);
		return v != null && Float.isFinite(v) ? v : fallbackBodyYawDeg;
	}

	/** Clears all per-entity animation caches on disconnect / world unload so stale entity IDs never leak across sessions. */
	public static void clearClientState() {
		CLIMBING_BY_ENTITY.clear();
		PRONE_TRANSITION_BY_ENTITY.clear();
		LAST_BODY_YAW_BY_ENTITY.clear();
		PRONE_TURN_SHUFFLE_BY_ENTITY.clear();
		LAST_FIRE_SEQ_BY_ENTITY.clear();
		FIRE_KICK_BY_ENTITY.clear();
		LAST_POSE_INPUT_NS_BY_ENTITY.clear();
		REMOTE_ACTION_INTERP.clear();
		REMOTE_ROLL_INTERP.clear();
		TURN_IN_PLACE_BY_ENTITY.clear();
		LAST_EFFECTIVE_BODY_YAW_BY_ENTITY.clear();
		REMOTE_PARKOUR_ANCHORS.clear();
		REMOTE_LANDING_BY_ENTITY.clear();
		POSE_CROSSFADER.clear();
		smoothFpRearM = ArticulatedPlayerPose.DEFAULT_FP_REAR_OFFSET_M;
		smoothFpDropYM = 0.0f;
		lastFpOffsetNs = 0L;
		lastLocalRollActiveNs = 0L;
		lastLocalNonFirearmSlot = -1;
		localNonFirearmDrawStartNs = 0L;
		prevFirstPersonArmsVisible = false;
		fpArmsAppearStartNs = 0L;
		lastFpShouldersValid = false;
	}

	private static final class TurnInPlaceState {
		float bodyYawDeg;
		boolean initialized;
		long lastNs;
	}

	private static final class RemoteParkourAnchorCache {
		int actionKind = Sector0Messages.BODY_ACTION_NONE;
		final double[] leftWorld = new double[3];
		final double[] rightWorld = new double[3];
		boolean valid;
		boolean attempted;
	}

	/**
	 * Smooth turn-in-place body yaw solver: lets head look freely within an anatomical deadzone
	 * ({@code ±38°} unarmed, {@code ±20°} hipfire rifle, {@code ±12°} ADS) without spinning the torso on
	 * small glances, then smoothly pivots the torso ({@code 340°/s}) so arms NEVER cross through the chest.
	 * When movement resumes, smoothly converges back toward {@code vanillaBodyYawDeg} at {@code 480°/s} with zero 1-frame snap.
	 */
	public static float solveTurnInPlaceBodyYaw(
		int entityId,
		float vanillaBodyYawDeg,
		float worldHeadYawDeg,
		boolean movingOrSpecial,
		boolean holdingFirearm,
		boolean adsActive,
		long nowNs
	) {
		TurnInPlaceState st = TURN_IN_PLACE_BY_ENTITY.computeIfAbsent(entityId, k -> new TurnInPlaceState());
		if (!st.initialized) {
			st.bodyYawDeg = vanillaBodyYawDeg;
			st.initialized = true;
			st.lastNs = nowNs;
			return vanillaBodyYawDeg;
		}
		float dtS = st.lastNs == 0L ? 0.016f : Math.clamp((nowNs - st.lastNs) * 1e-9f, 0.0f, 0.08f);
		st.lastNs = nowNs;
		if (movingOrSpecial) {
			float err = Mth.wrapDegrees(vanillaBodyYawDeg - st.bodyYawDeg);
			float maxStep = 480.0f * dtS;
			if (Math.abs(err) <= maxStep || Math.abs(err) > 120.0f) {
				st.bodyYawDeg = vanillaBodyYawDeg;
			} else {
				st.bodyYawDeg = st.bodyYawDeg + Math.clamp(err, -maxStep, maxStep);
			}
			return st.bodyYawDeg;
		}
		float deadzone = holdingFirearm ? (adsActive ? 12.0f : 20.0f) : 38.0f;
		float diff = Mth.wrapDegrees(worldHeadYawDeg - st.bodyYawDeg);
		if (Math.abs(diff) > deadzone) {
			float target = worldHeadYawDeg - Math.signum(diff) * (deadzone * 0.45f);
			float stepErr = Mth.wrapDegrees(target - st.bodyYawDeg);
			float maxStep = 340.0f * dtS;
			st.bodyYawDeg = st.bodyYawDeg + Math.clamp(stepErr, -maxStep, maxStep);
			// Hard safety bound so fast mouse flicks never push arm through chest
			float postDiff = Mth.wrapDegrees(worldHeadYawDeg - st.bodyYawDeg);
			float hardMax = deadzone + 6.0f;
			if (Math.abs(postDiff) > hardMax) {
				st.bodyYawDeg = worldHeadYawDeg - Math.signum(postDiff) * hardMax;
			}
		}
		return st.bodyYawDeg;
	}

	/**
	 * Applies world-anchored 2-bone arm IK during parkour ({@code MANTLE_1B}, {@code VAULT_1B}, {@code CLIMB_2B})
	 * so palms stay physically planted on the actual top block rim while the body rises, pulls up, or vaults over.
	 */
	public static ArticulatedSkeleton11 applyParkourWorldHandIk(
		ArticulatedSkeleton11 skel,
		boolean slim,
		int parkourActionKind,
		float p01,
		double entityWorldX,
		double entityWorldY,
		double entityWorldZ,
		float bodyYawDeg,
		double[] leftAnchorWorld,
		double[] rightAnchorWorld
	) {
		if (skel == null || leftAnchorWorld == null || rightAnchorWorld == null
			|| leftAnchorWorld.length < 3 || rightAnchorWorld.length < 3) {
			return skel;
		}
		float p = Math.clamp(p01, 0.0f, 1.0f);
		float blend;
		boolean lockRight;
		boolean isClimb2B = parkourActionKind == Sector0Messages.BODY_ACTION_CLIMB_2B;
		if (parkourActionKind == Sector0Messages.BODY_ACTION_VAULT_1B) {
			blend = parkourEnvelope(p, 0.04f, 0.14f, 0.50f, 0.74f);
			lockRight = false; // Left palm plants on top of obstacle while right arm balances free outside torso
		} else if (parkourActionKind == Sector0Messages.BODY_ACTION_MANTLE_1B) {
			blend = parkourEnvelope(p, 0.04f, 0.16f, 0.66f, 0.86f);
			lockRight = true;
		} else if (isClimb2B) {
			blend = parkourEnvelope(p, 0.02f, 0.10f, 0.82f, 0.96f);
			lockRight = true;
		} else {
			return skel;
		}
		if (blend <= 1e-3f) {
			return skel;
		}
		int armW = slim ? 3 : 4;
		float shoulderX = (4.0f + armW * 0.5f) * PX;
		Vector3f lShoulder = skel.torsoM().transformPosition(-shoulderX, TORSO_H_M - 2.0f * PX, 0.0f, new Vector3f());
		Vector3f rShoulder = skel.torsoM().transformPosition(shoulderX, TORSO_H_M - 2.0f * PX, 0.0f, new Vector3f());
		float maxReachFromShoulder = SEG_H_M * 2.24f;
		float fadeStartDist = isClimb2B ? 1.45f : 0.95f;
		float fadeSpanDist = isClimb2B ? 0.90f : 0.85f;

		Quaternionf invBodyRot = Axis.YP.rotationDegrees(-(180.0f - bodyYawDeg));
		Vector3f leftLocal = new Vector3f(
			(float) (leftAnchorWorld[0] - entityWorldX),
			(float) (leftAnchorWorld[1] - entityWorldY),
			(float) (leftAnchorWorld[2] - entityWorldZ)
		);
		invBodyRot.transform(leftLocal);
		float lShoulderDist = lShoulder.distance(leftLocal);
		if (!Float.isFinite(lShoulderDist)) {
			return skel;
		}
		// Smooth distance-falloff blend (NEVER hard-cutoff teleport!) as the vaulting shoulder clears past the block.
		float lDistU = 1.0f - Math.clamp((lShoulderDist - fadeStartDist) / fadeSpanDist, 0.0f, 1.0f);
		float lBlend = blend * (lDistU * lDistU * (3.0f - 2.0f * lDistU));
		if (lBlend <= 1e-3f) {
			return skel;
		}
		if (lShoulderDist > maxReachFromShoulder && lShoulderDist > 1e-4f) {
			leftLocal.sub(lShoulder).mul(maxReachFromShoulder / lShoulderDist).add(lShoulder);
		}
		Vector3f lFkWrist = skel.leftWristPos();
		Vector3f lTarget = new Vector3f(lFkWrist).lerp(leftLocal, lBlend);
		Vector3f lPole = isClimb2B
			? new Vector3f(-0.68f, -0.45f, 0.56f).normalize()
			: new Vector3f(-0.55f, -0.55f, 0.45f).normalize();

		Vector3f rTarget = null;
		Vector3f rPole = isClimb2B
			? new Vector3f(0.68f, -0.45f, 0.56f).normalize()
			: new Vector3f(0.55f, -0.55f, 0.45f).normalize();
		if (lockRight) {
			Vector3f rightLocal = new Vector3f(
				(float) (rightAnchorWorld[0] - entityWorldX),
				(float) (rightAnchorWorld[1] - entityWorldY),
				(float) (rightAnchorWorld[2] - entityWorldZ)
			);
			invBodyRot.transform(rightLocal);
			float rShoulderDist = rShoulder.distance(rightLocal);
			if (Float.isFinite(rShoulderDist)) {
				float rDistU = 1.0f - Math.clamp((rShoulderDist - fadeStartDist) / fadeSpanDist, 0.0f, 1.0f);
				float rBlend = blend * (rDistU * rDistU * (3.0f - 2.0f * rDistU));
				if (rBlend > 1e-3f) {
					if (rShoulderDist > maxReachFromShoulder && rShoulderDist > 1e-4f) {
						rightLocal.sub(rShoulder).mul(maxReachFromShoulder / rShoulderDist).add(rShoulder);
					}
					Vector3f rFkWrist = skel.rightWristPos();
					rTarget = new Vector3f(rFkWrist).lerp(rightLocal, rBlend);
				}
			}
		}
		return applyThirdPersonWeaponArmIk(
			skel, slim,
			rTarget, lTarget,
			rTarget != null, rTarget == null,
			rPole, lPole
		);
	}

	private static float parkourEnvelope(float p, float inStart, float inEnd, float outStart, float outEnd) {
		if (p <= inStart || p >= outEnd) {
			return 0.0f;
		}
		if (p < inEnd) {
			float u = (p - inStart) / Math.max(1e-4f, inEnd - inStart);
			return u * u * (3.0f - 2.0f * u);
		}
		if (p > outStart) {
			float u = 1.0f - (p - outStart) / Math.max(1e-4f, outEnd - outStart);
			return u * u * (3.0f - 2.0f * u);
		}
		return 1.0f;
	}

	private static boolean resolveRemoteParkourAnchors(
		int entityId,
		int actionKind,
		double px,
		double py,
		double pz,
		float bodyYawDeg,
		ClientLevel level,
		double[] outLeft,
		double[] outRight
	) {
		if (actionKind < Sector0Messages.BODY_ACTION_MANTLE_1B || actionKind > Sector0Messages.BODY_ACTION_CLIMB_2B) {
			REMOTE_PARKOUR_ANCHORS.remove(entityId);
			return false;
		}
		RemoteParkourAnchorCache cache = REMOTE_PARKOUR_ANCHORS.computeIfAbsent(entityId, k -> new RemoteParkourAnchorCache());
		if (cache.actionKind != actionKind || !cache.attempted) {
			cache.actionKind = actionKind;
			cache.valid = false;
			cache.attempted = true;
			if (level != null) {
				BlockPos.MutableBlockPos mpos = new BlockPos.MutableBlockPos();
				com.sector0.client.state.DetachedTurretSim.SolidBlockQuery solid = (bx, by, bz) -> {
					mpos.set(bx, by, bz);
					return !level.getBlockState(mpos).getCollisionShape(level, mpos).isEmpty();
				};
				com.sector0.client.input.ParkourController.ObstacleShapeQuery shape = new com.sector0.client.input.ParkourController.ObstacleShapeQuery() {
					@Override
					public double topHeightM(int bx, int by, int bz) {
						mpos.set(bx, by, bz);
						var s = level.getBlockState(mpos).getCollisionShape(level, mpos);
						return s.isEmpty() ? 0.0 : s.max(net.minecraft.core.Direction.Axis.Y);
					}

					@Override
					public boolean isThinCenteredRail(int bx, int by, int bz) {
						mpos.set(bx, by, bz);
						var s = level.getBlockState(mpos).getCollisionShape(level, mpos);
						if (s.isEmpty()) {
							return false;
						}
						double minX = s.min(net.minecraft.core.Direction.Axis.X);
						double maxX = s.max(net.minecraft.core.Direction.Axis.X);
						double minZ = s.min(net.minecraft.core.Direction.Axis.Z);
						double maxZ = s.max(net.minecraft.core.Direction.Axis.Z);
						double spanX = maxX - minX;
						double spanZ = maxZ - minZ;
						if (spanX <= 0.60 && spanX <= spanZ) {
							double midX = 0.5 * (minX + maxX);
							return midX >= 0.35 && midX <= 0.65;
						}
						if (spanZ <= 0.60) {
							double midZ = 0.5 * (minZ + maxZ);
							return midZ >= 0.35 && midZ <= 0.65;
						}
						return false;
					}
				};
				// Probe [0, -0.5, -1.0] vertical offsets so peers whose body-anim sync arrives 1-2 ticks after launch still anchor to the ledge!
				for (double dy : new double[] {0.0, -0.5, -1.0}) {
					var probe = actionKind == Sector0Messages.BODY_ACTION_CLIMB_2B
						? com.sector0.client.input.ParkourController.probeAirborneClimb2B(px, py + dy, pz, bodyYawDeg, solid)
						: com.sector0.client.input.ParkourController.probeGrounded(px, py + dy, pz, bodyYawDeg, true, solid, shape);
					if (probe.isValid()) {
						cache.valid = com.sector0.client.input.ParkourController.computeLedgeHandAnchorsWorld(
							probe, px, pz, cache.leftWorld, cache.rightWorld
						);
						if (cache.valid) {
							break;
						}
					}
				}
			}
		}
		if (!cache.valid) {
			return false;
		}
		System.arraycopy(cache.leftWorld, 0, outLeft, 0, 3);
		System.arraycopy(cache.rightWorld, 0, outRight, 0, 3);
		return true;
	}

	private static final class RemoteActionInterp {
		int lastKind = Sector0Messages.BODY_ACTION_NONE;
		int lastServerProgQ = 0;
		PlayerBodyAnimSync lastSyncRef = null;
		float smoothProg01 = 0.0f;
		long lastFrameNs = 0L;
	}

	private static final class RemoteRollInterp {
		int lastServerProgQ = 0;
		PlayerBodyAnimSync lastSyncRef = null;
		float smoothProg01 = 0.0f;
		long lastFrameNs = 0L;
	}

	/**
	 * Extrapolates 5 Hz remote {@code 0x39 rollProgressQ} smoothly at render FPS (144 Hz) using the exact
	 * {@code ROLL_DURATION_S} so remote barrel/combat rolls never step 120-180 deg per packet.
	 */
	public static float smoothRemoteRollProgress01(int entityId, PlayerBodyAnimSync sync, long nowNs) {
		if (sync == null || (sync.locomotionFlags() & Sector0Messages.BODY_FLAG_ROLLING) == 0) {
			REMOTE_ROLL_INTERP.remove(entityId);
			return 0.0f;
		}
		int serverProgQ = sync.rollProgressQ();
		float serverP = Math.clamp(serverProgQ / 255.0f, 0.0f, 1.0f);
		RemoteRollInterp st = REMOTE_ROLL_INTERP.computeIfAbsent(entityId, k -> new RemoteRollInterp());
		boolean freshRestart = (sync != st.lastSyncRef && serverProgQ <= 20 && st.smoothProg01 > 0.45f)
			|| serverProgQ < st.lastServerProgQ - 24;
		if (st.lastFrameNs == 0L || freshRestart) {
			st.lastServerProgQ = serverProgQ;
			st.lastSyncRef = sync;
			st.smoothProg01 = serverP;
			st.lastFrameNs = nowNs;
			return serverP;
		}
		float dtS = Math.clamp((nowNs - st.lastFrameNs) * 1e-9f, 0.0f, 0.08f);
		boolean freshPacket = sync != st.lastSyncRef;
		st.lastFrameNs = nowNs;
		st.lastServerProgQ = serverProgQ;
		st.lastSyncRef = sync;
		float durS = com.sector0.client.weapon.WeaponProceduralPhysics.ROLL_DURATION_S;
		float predicted = Math.min(1.0f, st.smoothProg01 + dtS / Math.max(0.1f, durS));
		if (freshPacket) {
			if (serverP > predicted) {
				predicted += (serverP - predicted) * 0.45f;
			} else if (predicted - serverP > 0.22f) {
				predicted += (serverP - predicted) * 0.25f;
			}
		}
		st.smoothProg01 = Math.clamp(predicted, 0.0f, 1.0f);
		return st.smoothProg01;
	}

	public static float smoothRemoteActionProgress01(int entityId, PlayerBodyAnimSync sync, long nowNs) {
		return smoothRemoteActionProgress01(entityId, sync, nowNs, "");
	}

	public static float smoothRemoteActionProgress01(
		int entityId,
		PlayerBodyAnimSync sync,
		long nowNs,
		String heldWeaponId
	) {
		if (sync == null) {
			REMOTE_ACTION_INTERP.remove(entityId);
			return 0.0f;
		}
		int actionKind = sync.actionKind();
		int serverProgQ = sync.actionProgressQ();
		if (actionKind == Sector0Messages.BODY_ACTION_NONE) {
			REMOTE_ACTION_INTERP.remove(entityId);
			return 0.0f;
		}
		RemoteActionInterp st = REMOTE_ACTION_INTERP.computeIfAbsent(entityId, k -> new RemoteActionInterp());
		float serverP = Math.clamp(serverProgQ / 255.0f, 0.0f, 1.0f);
		boolean freshPacketRestart = sync != st.lastSyncRef && serverProgQ <= 16 && st.smoothProg01 > 0.45f;
		if (actionKind != st.lastKind || serverProgQ < st.lastServerProgQ - 20 || freshPacketRestart) {
			st.lastKind = actionKind;
			st.lastServerProgQ = serverProgQ;
			st.lastSyncRef = sync;
			st.smoothProg01 = serverP;
			st.lastFrameNs = nowNs;
			return serverP;
		}
		float dtS = st.lastFrameNs == 0L ? 0.016f : Math.clamp((nowNs - st.lastFrameNs) * 1e-9f, 0.0f, 0.08f);
		boolean freshPacket = sync != st.lastSyncRef;
		st.lastFrameNs = nowNs;
		st.lastServerProgQ = serverProgQ;
		st.lastSyncRef = sync;
		float estDurS = switch (actionKind) {
			case Sector0Messages.BODY_ACTION_PUNCH_AIR_R, Sector0Messages.BODY_ACTION_PUNCH_AIR_L -> 0.34f;
			case Sector0Messages.BODY_ACTION_PUNCH_HIT -> 0.42f;
			case Sector0Messages.BODY_ACTION_MINE_BLOCK -> 0.36f;
			case Sector0Messages.BODY_ACTION_MANTLE_1B -> 0.42f;
			case Sector0Messages.BODY_ACTION_VAULT_1B -> 0.50f;
			case Sector0Messages.BODY_ACTION_CLIMB_2B -> 0.92f;
			case Sector0Messages.BODY_ACTION_MELEE_BASH -> 0.48f;
			case Sector0Messages.BODY_ACTION_HOLSTER -> 0.38f;
			case Sector0Messages.BODY_ACTION_DRAW -> 0.70f;
			case Sector0Messages.BODY_ACTION_DRAW_FIRST -> 1.30f;
			case Sector0Messages.BODY_ACTION_RELOAD_TAC -> {
				var reg = Sector0ClientMod.weaponAssetRegistry();
				var cat = reg != null ? reg.catalog() : null;
				yield cat != null ? cat.weapon(heldWeaponId).map(w -> w.reloadTacticalS()).orElse(2.15f) : 2.15f;
			}
			case Sector0Messages.BODY_ACTION_RELOAD_DRY -> {
				var reg = Sector0ClientMod.weaponAssetRegistry();
				var cat = reg != null ? reg.catalog() : null;
				yield cat != null ? cat.weapon(heldWeaponId).map(w -> w.reloadDryS()).orElse(2.60f) : 2.60f;
			}
			case Sector0Messages.BODY_ACTION_MAG_CHECK -> 1.55f;
			case Sector0Messages.BODY_ACTION_INSPECT -> 2.40f;
			case Sector0Messages.BODY_ACTION_FIRE_MODE -> 0.28f;
			case Sector0Messages.BODY_ACTION_TAC_TOGGLE -> 0.22f;
			case Sector0Messages.BODY_ACTION_ITEM_THROW -> 0.32f;
			case Sector0Messages.BODY_ACTION_ITEM_PLACE -> 0.72f;
			case Sector0Messages.BODY_ACTION_ITEM_RECOVER -> 0.60f;
			case Sector0Messages.BODY_ACTION_GOGGLES_TOGGLE -> 0.45f;
			case Sector0Messages.BODY_ACTION_GRENADE_PIN -> 0.40f;
			case Sector0Messages.BODY_ACTION_GRENADE_COOK, Sector0Messages.BODY_ACTION_GRENADE_WINDUP_UNDERHAND -> 4.20f;
			default -> 1.20f;
		};
		float safeDurS = Float.isFinite(estDurS) ? Math.max(0.10f, estDurS) : 1.20f;
		float predicted = Math.min(1.0f, st.smoothProg01 + dtS / safeDurS);
		if (freshPacket) {
			if (serverP > predicted) {
				predicted += (serverP - predicted) * 0.45f;
			} else if (predicted - serverP > 0.20f) {
				predicted += (serverP - predicted) * 0.25f;
			}
		}
		st.smoothProg01 = Math.clamp(predicted, 0.0f, 1.0f);
		return st.smoothProg01;
	}
	private static final AvatarRenderState LOCAL_FP_AVATAR_STATE = new AvatarRenderState();
	private static final Vector3f LAST_FP_RIGHT_SHOULDER_CAM = new Vector3f();
	private static final Vector3f LAST_FP_LEFT_SHOULDER_CAM = new Vector3f();
	private static volatile boolean lastFpShouldersValid;
	private static volatile long lastFpShouldersTimeNs;

	private ArticulatedPlayerRenderer() {
	}

	/**
	 * Copies the latest real {@code skel.torsoM()} left &amp; right shoulder socket positions in camera view space
	 * ({@code +X right, +Y up, -Z forward}) published by Pass A ({@link #submitFirstPersonLocalBody}) so
	 * {@link WeaponWorldRenderer} connects firearm arms seamlessly to the real articulated shoulders.
	 */
	public static boolean copyLastFirstPersonShoulderSocketsCam(Vector3f outRightCam, Vector3f outLeftCam) {
		if (!lastFpShouldersValid || outRightCam == null || outLeftCam == null) {
			return false;
		}
		if ((System.nanoTime() - lastFpShouldersTimeNs) > 100_000_000L) {
			return false;
		}
		outRightCam.set(LAST_FP_RIGHT_SHOULDER_CAM);
		outLeftCam.set(LAST_FP_LEFT_SHOULDER_CAM);
		return outRightCam.isFinite() && outLeftCam.isFinite();
	}

	/**
	 * Shared gate between Pass A ({@link #submitFirstPersonLocalBody}) and Pass B
	 * ({@link EquipmentWorldRenderer#submitFirstPersonHands}) so both passes always agree whether the
	 * single unified 1P=3P articulated body owns local hands.
	 */
	public static boolean isUnifiedFirstPersonBodyActive(LocalPlayer player, ClientWorldState worldState) {
		if (!Sector0ShaderConfig.showFirstPersonBody() || player == null || worldState == null) {
			return false;
		}
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.options == null || !mc.options.getCameraType().isFirstPerson()) {
			return false;
		}
		if (player.isInvisible() || player.isSpectator()
			|| worldState.localSeat().isPresent()
			|| Sector0ClientMod.humanoidRagdollSolver().isPlayerInRagdoll(player.getId())
			|| worldState.isEntityDead(player.getId())) {
			return false;
		}
		boolean swimming = player.isVisuallySwimming() && player.isInWater();
		// Climbing & downed stay inside unified 1P body; defer underwater swim, elytra, passenger, sleep to vanilla.
		return !(swimming || player.isFallFlying() || player.isPassenger() || player.isSleeping());
	}

	/**
	 * True when the local player is holding an unrelated vanilla Minecraft item (e.g., dirt block, pickaxe)
	 * with no active Sector-0 firearm, item, or gear action, so vanilla Pass B renders the item while Pass A
	 * suppresses articulated arms (preventing 2 right hands even on vanilla blocks).
	 */
	public static boolean isLocalHoldingVanillaOnlyItem(
		LocalPlayer player,
		WeaponClientState ws,
		boolean gearHandsBusy
	) {
		if (player == null || gearHandsBusy || (ws != null && ws.isHoldingFirearm())) {
			return false;
		}
		ItemStack main = player.getMainHandItem();
		ItemStack off = player.getOffhandItem();
		if ((main == null || main.isEmpty()) && (off == null || off.isEmpty())) {
			return false;
		}
		String mainId = EquipmentAssetRegistry.resolveHeldItemId(main).orElse(null);
		String offId = EquipmentAssetRegistry.resolveHeldItemId(off).orElse(null);
		if (EquipmentWorldRenderer.isAnySector0VisualItemId(mainId)
			|| EquipmentWorldRenderer.isAnySector0VisualItemId(offId)
			|| WeaponAssetRegistry.isWeaponId(mainId)
			|| WeaponAssetRegistry.isWeaponId(offId)) {
			return false;
		}
		if (Sector0ClientMod.medicalUseAnimController().isActive()
			|| Sector0ClientMod.provisionLoopController().isActive()
			|| (EquipmentWorldRenderer.localGrenadeAnimPhase() != EquipmentWorldRenderer.GrenadeAnimPhase.IDLE
				&& !EquipmentWorldRenderer.isLocalGrenadeReinsertStowing())
			|| EquipmentWorldRenderer.activeLocalEquipmentActionKind() != EquipmentWorldRenderer.EquipmentActionKind.NONE) {
			return false;
		}
		return true;
	}

	public static void setEquipmentAssets(EquipmentAssetManager assets) {
		if (assets != null) {
			equipmentAssets = assets;
		}
	}

	public static void setCachedPlayerModel(boolean slim, PlayerModel model) {
		if (model != null) {
			if (slim) {
				cachedSlimModel = model;
			} else {
				cachedClassicModel = model;
			}
		}
	}

	public static void setEntityClimbing(int entityId, boolean climbing) {
		if (climbing) {
			CLIMBING_BY_ENTITY.put(entityId, Boolean.TRUE);
		} else {
			CLIMBING_BY_ENTITY.remove(entityId);
		}
	}

	/**
	 * Returns {@code true} when {@link ArticulatedPlayerRenderer} should replace vanilla {@link PlayerModel}
	 * for this avatar (all combat/on-foot poses; clean fallback for swim/elytra/climb/sleep/passenger/spectator).
	 */
	public static boolean shouldInterceptAvatar(AvatarRenderState state) {
		if (state == null || state.isInvisible || state.isSpectator || state.skin == null) {
			return false;
		}
		boolean climbing = Boolean.TRUE.equals(CLIMBING_BY_ENTITY.get(state.id));
		boolean sleeping = state.bedOrientation != null;
		boolean swimming = state.isVisuallySwimming && state.isInWater;
		return ArticulatedPlayerPose.shouldUseArticulatedRenderer(
			swimming, state.isFallFlying, state.isPassenger, sleeping, climbing
		);
	}

	private static final Map<Integer, LastSolvedAvatar> LAST_SOLVED_3P_BY_ENTITY = new ConcurrentHashMap<>();
	private static final AvatarRenderState SHADOW_AVATAR_STATE = new AvatarRenderState();

	private record LastSolvedAvatar(
		long frameNs,
		ArticulatedSkeleton11 skel,
		float effectiveBodyYaw,
		float scale,
		boolean slim,
		PoseInput input,
		WeaponWorldRenderer.PreparedThirdPersonWeapon preparedWeapon,
		boolean gearHandsBusy,
		boolean parkour3P,
		String gearHeldHint
	) {
	}

	/**
	 * Renders a 3rd-person articulated player (local F5 or remote peer) with 11-bone bending joints,
	 * segmented vanilla/dyed armor, and migrated {@code Sector0EquipmentLayer}.
	 */
	public static void submitThirdPersonAvatar(
		AvatarRenderState state,
		PlayerModel parentModel,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		CameraRenderState cameraRenderState
	) {
		Minecraft mc = Minecraft.getInstance();
		int localId = mc != null && mc.player != null ? mc.player.getId() : Integer.MIN_VALUE;
		ClientWorldState worldState = Sector0ClientMod.worldState();
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		boolean isLocal = state.id == localId;
		boolean isGuiPreview = cameraRenderState == null || !cameraRenderState.initialized;

		PoseInput rawInput = buildPoseInput(state, isLocal, localId, worldState, ws, mc != null ? mc.level : null, isGuiPreview);
		boolean parkour3P = rawInput.actionKind() >= Sector0Messages.BODY_ACTION_MANTLE_1B
			&& rawInput.actionKind() <= Sector0Messages.BODY_ACTION_CLIMB_2B;
		boolean movingOrSpecial = rawInput.walkSpeed01() > 0.08f || rawInput.prone() || rawInput.rolling()
			|| rawInput.downed() || rawInput.airborne() || parkour3P;
		float worldHeadYaw = state.bodyRot + state.yRot;
		float effectiveBodyYaw = isGuiPreview
			? state.bodyRot
			: solveTurnInPlaceBodyYaw(
				state.id, state.bodyRot, worldHeadYaw, movingOrSpecial,
				rawInput.holdingFirearm(), rawInput.adsActive(), System.nanoTime()
			);
		if (!isGuiPreview) {
			LAST_EFFECTIVE_BODY_YAW_BY_ENTITY.put(state.id, effectiveBodyYaw);
		}
		float effectiveHeadYawRel = Mth.wrapDegrees(worldHeadYaw - effectiveBodyYaw);
		PoseInput input = Math.abs(effectiveHeadYawRel - rawInput.headYawRelDeg()) > 0.05f
			? new PoseInput(
				rawInput.walkPos(), rawInput.walkSpeed01(), effectiveHeadYawRel, rawInput.headPitchDeg(), rawInput.timeSec(),
				rawInput.holdingFirearm(), rawInput.holdingItemRight(), rawInput.holdingItemLeft(), rawInput.adsActive(),
				rawInput.sprinting(), rawInput.tacSprinting(), rawInput.crouching(), rawInput.prone(), rawInput.crawling(),
				rawInput.rolling(), rawInput.rollProne(), rawInput.airborne(), rawInput.downed(), rawInput.limpMode(),
				rawInput.actionKind(), rawInput.actionProgress01(), rawInput.rollDirX(), rawInput.rollDirZ(),
				rawInput.rollProgress01(), rawInput.proneTransition01(), rawInput.kneeTuck01(),
				rawInput.proneTurnShuffle01(), rawInput.fireKick01(), rawInput.landingCompression01(),
				rawInput.holdingPistol()
			)
			: rawInput;
		Pose11 pose11 = ArticulatedPlayerPose.solve(input);
		PlayerGearSync gearSync = worldState.playerGear(state.id).orElse(null);
		boolean wearingVest3P = gearSync != null && gearSync.vestId() != null && !gearSync.vestId().isEmpty();
		pose11 = ArticulatedPlayerPose.applyVestAbductionClearance(
			pose11, wearingVest3P, input.holdingFirearm(), input.prone(), input.rolling()
		);
		boolean gearHandsBusy = false;
		if (gearSync != null) {
			var gAnim = Sector0ClientMod.gearClientState().stateFor(state.id);
			boolean bpOpen = (gearSync.gearFlags() & Sector0Messages.GEAR_FLAG_BACKPACK_OPEN) != 0
				&& !gearSync.backpackId().isEmpty();
			GearClientState.ThirdPersonGearArms gArms = GearClientState.computeThirdPersonGearArms(
				gearSync.activeActionKind(), gAnim.smoothActionT, bpOpen
			);
			if (gArms != null) {
				gearHandsBusy = true;
				BonePose t = pose11.torso();
				BonePose h = pose11.head();
				pose11 = new Pose11(
					pose11.pelvis(),
					new BonePose(t.posX(), t.posY(), t.posZ(), t.rotXDeg() + gArms.torsoPitchBiasDeg(), t.rotYDeg(), t.rotZDeg()),
					new BonePose(h.posX(), h.posY(), h.posZ(), h.rotXDeg() + gArms.headPitchBiasDeg(), h.rotYDeg(), h.rotZDeg()),
					gArms.rightArmUpper(),
					gArms.rightArmLower(),
					gArms.leftArmUpper(),
					gArms.leftArmLower(),
					pose11.rightLegUpper(),
					pose11.rightLegLower(),
					pose11.leftLegUpper(),
					pose11.leftLegLower(),
					pose11.proneBarrelRoll()
				);
			}
		}
		if (isLocal) {
			stepLocalMedicalControllers();
		}
		HeldItemPoseLibrary.Context heldCtx3P = null;
		if (!gearHandsBusy) {
			heldCtx3P = buildHeldItemPoseContext(
				state, input, isLocal, worldState, Sector0ClientMod.radioClientState(), System.currentTimeMillis()
			);
			ThirdPersonHeldOverlay heldOverlay = HeldItemPoseLibrary.solve(heldCtx3P);
			if (heldOverlay != null) {
				pose11 = HeldItemPoseLibrary.applyOverlay(pose11, heldOverlay);
			}
		}
		if (!isGuiPreview) {
			pose11 = applyPlayerHitFlinch(state.id, pose11, System.currentTimeMillis(), false);
			int gearActKey = gearSync != null ? gearSync.activeActionKind() : 0;
			boolean bpOpenKey = gearSync != null
				&& (gearSync.gearFlags() & Sector0Messages.GEAR_FLAG_BACKPACK_OPEN) != 0
				&& !gearSync.backpackId().isEmpty();
			int stateKey3P = computePoseTransitionKey(input, gearActKey, bpOpenKey, heldCtx3P);
			float blendS3P = (input.prone() || input.crouching() || gearHandsBusy)
				? Pose11Crossfader.STANCE_BLEND_S
				: (input.actionKind() == Sector0Messages.BODY_ACTION_ITEM_THROW ? 0.08f : Pose11Crossfader.DEFAULT_BLEND_S);
			pose11 = POSE_CROSSFADER.step(state.id, false, stateKey3P, pose11, input.rolling(), blendS3P, System.nanoTime());
		}
		Identifier skinTex = state.skin.body().texturePath();
		boolean slim = state.skin.model() == PlayerModelType.SLIM;
		int packedLight = state.lightCoords;
		int hurtTint = state.hasRedOverlay ? 0xFFFF9898 : 0xFFFFFFFF;
		FirstPersonVisibilityMask fullMask = new FirstPersonVisibilityMask(true, true, true, true);
		ArticulatedSkeleton11 skel = computeSkeletonMatrices(pose11, slim);
		long nowMs = System.currentTimeMillis();
		if (parkour3P) {
			double[] pkLeft = new double[3];
			double[] pkRight = new double[3];
			boolean hasAnchors = isLocal
				? Sector0ClientMod.parkourController().copyLedgeHandAnchorsWorld(pkLeft, pkRight)
				: resolveRemoteParkourAnchors(state.id, input.actionKind(), state.x, state.y, state.z, effectiveBodyYaw, mc != null ? mc.level : null, pkLeft, pkRight);
			if (hasAnchors) {
				skel = applyParkourWorldHandIk(
					skel, slim, input.actionKind(), input.actionProgress01(),
					state.x, state.y, state.z, effectiveBodyYaw, pkLeft, pkRight
				);
			}
		} else if (!isLocal) {
			REMOTE_PARKOUR_ANCHORS.remove(state.id);
		}
		WeaponWorldRenderer.PreparedThirdPersonWeapon preparedWeapon = null;
		if (input.holdingFirearm() && !gearHandsBusy && !parkour3P && !input.downed()) {
			preparedWeapon = WeaponWorldRenderer.prepareThirdPersonWeaponArticulated(state, skel, input, slim, isGuiPreview);
			if (preparedWeapon != null) {
				var p = preparedWeapon.placement();
				float supportIkBlend = p.twoHanded() ? 1.0f : 0.0f;
				int actK = input.actionKind();
				if (!p.twoHanded()
					&& (actK == Sector0Messages.BODY_ACTION_RELOAD_TAC || actK == Sector0Messages.BODY_ACTION_RELOAD_DRY)) {
					// Smoothly glide 3P left hand from FK mag/bolt return onto the handguard IK target over p=0.76..0.98 (zero reload-end snap!)
					float u = Math.clamp((input.actionProgress01() - 0.76f) / 0.22f, 0.0f, 1.0f);
					supportIkBlend = u * u * (3.0f - 2.0f * u);
				}
				skel = applyThirdPersonWeaponArmIk(
					skel, slim,
					preparedWeapon.rightWristTarget(), preparedWeapon.leftWristTarget(),
					supportIkBlend, preparedWeapon.leftHandWeapon(),
					p.rightElbowPole(), p.leftElbowPole()
				);
			}
		}

		poseStack.pushPose();
		// Align entity horizontal facing (-Z forward in our upright articulated frame)
		poseStack.rotateDegrees(Axis.YP, 180.0f - effectiveBodyYaw);
		float s = state.scale > 0.01f ? state.scale : 1.0f;
		if (Math.abs(s - 1.0f) > 1e-3f) {
			poseStack.scale(s, s, s);
		}
		submitArticulatedBodyAndArmor(
			poseStack, collector, skel, skinTex, slim,
			state.showHat, state.showJacket, state.showRightSleeve, state.showLeftSleeve,
			state.showRightPants, state.showLeftPants,
			state.headEquipment, state.chestEquipment, state.legsEquipment, state.feetEquipment,
			fullMask, false, packedLight, hurtTint
		);
		String gearHeldHint = resolvePeerHeldVisualId(state, worldState);
		if (!isGuiPreview) {
			LAST_SOLVED_3P_BY_ENTITY.put(
				state.id,
				new LastSolvedAvatar(
					Sector0WorldRenderer.frameTimeNs(), skel, effectiveBodyYaw, s, slim, input,
					preparedWeapon, gearHandsBusy, parkour3P, gearHeldHint
				)
			);
		}
		GearWorldRenderer.submitArticulatedPlayerGear(
			poseStack, collector, skel, state.id, false, input.prone(), input.rolling(), packedLight, hurtTint, gearHeldHint
		);
		if (preparedWeapon != null) {
			WeaponWorldRenderer.submitPreparedThirdPersonWeapon(
				poseStack, collector, packedLight, state, preparedWeapon
			);
		} else if (input.holdingFirearm() && !gearHandsBusy && !parkour3P) {
			ArticulatedHandAnchors anchors = buildHandAnchors(skel, input);
			WeaponWorldRenderer.submitThirdPersonWeaponArticulated(
				poseStack, collector, packedLight, state, anchors, nowMs
			);
		} else if (!input.holdingFirearm()) {
			WeaponWorldRenderer.clearThirdPersonMuzzle(state.id);
		}
		EquipmentWorldRenderer.submitThirdPersonArticulatedHeldItems(
			skel, poseStack, collector, packedLight, state,
			Sector0ClientMod.radioClientState(), worldState, nowMs,
			gearHandsBusy || parkour3P, input.holdingFirearm(), input.actionKind(), hurtTint
		);
		poseStack.popPose();

		// Migrate 7-zone blood stains & 3D medical dressings onto legacy PlayerModel frame (held items already welded on skel above!)
		if (parentModel != null) {
			poseStack.pushPose();
			poseStack.rotateDegrees(Axis.YP, 180.0f - effectiveBodyYaw);
			if (Math.abs(s - 1.0f) > 1e-3f) {
				poseStack.scale(s, s, s);
			}
			applyPelvisTransform(poseStack, pose11);
			poseStack.translate(0.0f, -PELVIS_Y_M, 0.0f);
			poseStack.scale(-1.0f, -1.0f, 1.0f);
			poseStack.translate(0.0f, -1.501f, 0.0f);
			syncPlayerModelFromSkeleton(parentModel, skel);
			EquipmentWorldRenderer.submitThirdPersonPlayerEquipment(
				parentModel, poseStack, collector, packedLight, state,
				Sector0ClientMod.radioClientState(), worldState, nowMs,
				true, true
			);
			poseStack.popPose();
		}
	}

	private static final Identifier NPC_MILITARY_SKIN_TEX =
		Identifier.fromNamespaceAndPath("sector0", "textures/entity/npc_soldier_military.png");

	/**
	 * Renders a living standing tactical NPC through the EXACT SAME 1-to-1 11-bone player articulated pipeline
	 * ({@link ArticulatedPlayerPose}, {@link WeaponWorldRenderer#prepareThirdPersonWeaponForNpc}, 2-bone arm IK,
	 * {@link #submitArticulatedBodyAndArmor}, and {@link GearWorldRenderer#submitArticulatedNpcGear}) so bots
	 * share identical movement, aiming, recoil, reload, weapon placement, and shadow silhouettes with players.
	 */
	public static void submitLivingArticulatedNpc(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Vec3 cam,
		com.sector0.client.vfx.RagdollNpcManager.LivingArticulatedNpc npc,
		int packedLight,
		boolean flirActive,
		Identifier flirWhiteTex
	) {
		if (poseStack == null || collector == null || cam == null || npc == null) {
			return;
		}
		String weaponId = resolveNpcWeaponModelId(npc.weaponVisualId());
		boolean holdingFirearm = weaponId != null;
		boolean holdingPistol = holdingFirearm && WeaponAssetRegistry.isPistolId(weaponId);
		int actionKind = (holdingFirearm && npc.reloading()) ? Sector0Messages.BODY_ACTION_RELOAD_TAC : Sector0Messages.BODY_ACTION_NONE;
		float actionProg = npc.reloading() ? npc.reloadProgress01() : 0.0f;

		// NPC yaw_rad uses dir=(sin(y), 0, cos(y)); MC bodyRot uses dir=(-sin(b), 0, cos(b)) => bodyRot = -deg(yaw_rad).
		float mcBodyYawDeg = -(float) Math.toDegrees(npc.yawRad());
		float aimPitchDeg = 0.0f;
		if ((npc.aiming() || npc.firing()) && holdingFirearm) {
			Minecraft mcPitch = Minecraft.getInstance();
			if (mcPitch != null && mcPitch.player != null) {
				double dxT = mcPitch.player.getX() - npc.x();
				double dzT = mcPitch.player.getZ() - npc.z();
				double horizDist = Math.hypot(dxT, dzT);
				if (horizDist > 0.6 && horizDist < 72.0) {
					double fwdDot = (dxT * Math.sin(npc.yawRad()) + dzT * Math.cos(npc.yawRad())) / horizDist;
					if (fwdDot > 0.72) {
						double npcEyeY = npc.y() + (npc.crouching() ? 1.15 : 1.50);
						double playerMidY = mcPitch.player.getY() + (mcPitch.player.isCrouching() ? 0.75 : 1.05);
						aimPitchDeg = (float) Math.clamp(Math.toDegrees(Math.atan2(npcEyeY - playerMidY, horizDist)), -32.0, 32.0);
					}
				}
			}
		}
		float flinchPitch = aimPitchDeg + npc.flinchEnvelope01() * -14.0f;
		float timeSec = (System.nanoTime() % 3_600_000_000_000L) * 1e-9f;
		boolean npcSprinting = npc.sprinting() && !npc.crouching() && !npc.reloading() && !npc.limping() && !npc.firing();
		boolean npcAiming = holdingFirearm && (npc.aiming() || npc.firing()) && !npc.reloading() && !npcSprinting;
		PoseInput input = new PoseInput(
			npc.walkPos(),
			npc.walkSpeed01(),
			0.0f,
			flinchPitch,
			timeSec,
			holdingFirearm,
			false,
			false,
			npcAiming,
			npcSprinting,
			false,
			npc.crouching(),
			false,
			false,
			false,
			false,
			false,
			false,
			npc.limping() ? 1 : 0,
			actionKind,
			actionProg,
			0.0f,
			0.0f,
			0.0f,
			0.0f,
			0.0f,
			0.0f,
			npc.recoilKick01(),
			0.0f,
			holdingPistol
		);
		Pose11 pose11 = ArticulatedPlayerPose.solve(input);
		ArticulatedSkeleton11 skel = computeSkeletonMatrices(pose11, false);
		WeaponWorldRenderer.PreparedThirdPersonWeapon preparedWeapon = null;
		if (holdingFirearm) {
			preparedWeapon = WeaponWorldRenderer.prepareThirdPersonWeaponForNpc(npc.npcId(), weaponId, skel, input, false);
			if (preparedWeapon != null) {
				var p = preparedWeapon.placement();
				skel = applyThirdPersonWeaponArmIk(
					skel, false,
					preparedWeapon.rightWristTarget(), preparedWeapon.leftWristTarget(),
					p.twoHanded() ? 1.0f : 0.0f, preparedWeapon.leftHandWeapon(),
					p.rightElbowPole(), p.leftElbowPole()
				);
			}
		}

		double relX = npc.x() - cam.x;
		double relY = npc.y() - cam.y;
		double relZ = npc.z() - cam.z;
		Identifier skinTex = (flirActive && flirWhiteTex != null) ? flirWhiteTex : NPC_MILITARY_SKIN_TEX;
		int tint = flirActive ? 0xFFF2F2F2 : (npc.flinchEnvelope01() > 0.25f ? 0xFFFFB0B0 : 0xFFFFFFFF);
		FirstPersonVisibilityMask fullMask = new FirstPersonVisibilityMask(true, true, true, true);

		poseStack.pushPose();
		poseStack.translate(relX, relY, relZ);
		poseStack.rotateDegrees(Axis.YP, 180.0f - mcBodyYawDeg);
		submitArticulatedBodyAndArmor(
			poseStack, collector, skel, skinTex, false,
			true, true, true, true, true, true,
			ItemStack.EMPTY, ItemStack.EMPTY, ItemStack.EMPTY, ItemStack.EMPTY,
			fullMask, false, packedLight, tint
		);
		GearWorldRenderer.submitArticulatedNpcGear(
			poseStack, collector, skel, npc.helmetVisualId(), npc.vestVisualId(), packedLight, tint
		);
		if (preparedWeapon != null) {
			WeaponWorldRenderer.submitPreparedThirdPersonWeaponMesh(
				poseStack, collector, packedLight, preparedWeapon, flirActive
			);
		}
		if (Sector0ShadowRenderer.isCollecting()) {
			float maxR = Sector0ShadowRenderer.collectRangeM() + 6.0f;
			if (relX * relX + relY * relY + relZ * relZ <= (double) maxR * (double) maxR) {
				SubmitNodeCollector shadowCapture = Sector0ShadowCaptureCollector.captureOnly(
					Sector0ShadowRenderer.collector(), -(npc.npcId() + 10_000)
				);
				submitArticulatedBodyAndArmor(
					poseStack, shadowCapture, skel, skinTex, false,
					false, false, false, false, false, false,
					ItemStack.EMPTY, ItemStack.EMPTY, ItemStack.EMPTY, ItemStack.EMPTY,
					fullMask, false, 0x00F000F0, 0xFFFFFFFF
				);
				GearWorldRenderer.submitArticulatedNpcGear(
					poseStack, shadowCapture, skel, npc.helmetVisualId(), npc.vestVisualId(), 0x00F000F0, 0xFFFFFFFF
				);
				if (preparedWeapon != null) {
					WeaponWorldRenderer.submitPreparedThirdPersonWeaponMesh(
						poseStack, shadowCapture, 0x00F000F0, preparedWeapon, false
					);
				}
			}
		}
		poseStack.popPose();
	}

	private static String resolveNpcWeaponModelId(int visualId) {
		return switch (visualId) {
			case Sector0Messages.NPC_WEAPON_VISUAL_AK12 -> WeaponAssetRegistry.ID_AK12_2023;
			case Sector0Messages.NPC_WEAPON_VISUAL_M4A1 -> WeaponAssetRegistry.ID_M4A1_BLOCK2;
			case Sector0Messages.NPC_WEAPON_VISUAL_SVDS -> WeaponAssetRegistry.ID_SVDS;
			case Sector0Messages.NPC_WEAPON_VISUAL_AWM -> WeaponAssetRegistry.ID_AWM_338;
			case Sector0Messages.NPC_WEAPON_VISUAL_GLOCK17 -> WeaponAssetRegistry.ID_GLOCK17;
			case Sector0Messages.NPC_WEAPON_VISUAL_DEAGLE -> WeaponAssetRegistry.ID_DEAGLE_50;
			default -> null;
		};
	}

	/**
	 * Emits realistic full-silhouette shadow geometry for EVERY nearby on-foot player during {@code COLLECT_SUBMITS},
	 * including the local player in 1st person (with full 11 bones + head + helmet/vest/backpack + rifle/attachments +
	 * Sector-0 equipment + vanilla held items at true feet coordinates) and off-frustum remote peers.
	 */
	public static void emitPlayerShadows(
		PoseStack poseStack,
		ClientLevel level,
		ClientWorldState worldState,
		Vec3 cam,
		float partialTick,
		float maxDistM
	) {
		if (poseStack == null || level == null || worldState == null || cam == null || !Sector0ShadowRenderer.isCollecting()) {
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		int localId = mc != null && mc.player != null ? mc.player.getId() : Integer.MIN_VALUE;
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		long frameNs = Sector0WorldRenderer.frameTimeNs();
		long nowMs = System.currentTimeMillis();
		double maxDistSq = (double) maxDistM * (double) maxDistM;
		Sector0ShadowCollector shadowCol = Sector0ShadowRenderer.collector();
		FirstPersonVisibilityMask fullMask = new FirstPersonVisibilityMask(true, true, true, true);
		Matrix4f handCamMat = new Matrix4f();

		for (AbstractClientPlayer player : level.players()) {
			if (player == null || player.isRemoved() || player.isSpectator() || player.isInvisible() || !player.isAlive()) {
				continue;
			}
			int entityId = player.getId();
			boolean isLocal = entityId == localId;
			if ((isLocal && worldState.localSeat().isPresent())
				|| worldState.isPlayerSeated(entityId)
				|| worldState.isEntityDead(entityId)
				|| Sector0ClientMod.humanoidRagdollSolver().isPlayerInRagdoll(entityId)) {
				continue;
			}

			double px;
			double py;
			double pz;
			var parkourCtrl = isLocal ? Sector0ClientMod.parkourController() : null;
			if (parkourCtrl != null && parkourCtrl.isActive()) {
				double[] pkPos = parkourCtrl.evaluatePositionAt(parkourCtrl.progress01());
				px = pkPos[0];
				py = pkPos[1];
				pz = pkPos[2];
			} else {
				px = Mth.lerp(partialTick, player.xo, player.getX());
				py = Mth.lerp(partialTick, player.yo, player.getY());
				pz = Mth.lerp(partialTick, player.zo, player.getZ());
			}
			double dx = px - cam.x;
			double dy = py - cam.y;
			double dz = pz - cam.z;
			if (dx * dx + dy * dy + dz * dz > maxDistSq) {
				continue;
			}

			AvatarRenderState st = SHADOW_AVATAR_STATE;
			st.id = entityId;
			st.isInvisible = false;
			st.isSpectator = false;
			st.skin = player.getSkin();
			if (st.skin == null) {
				continue;
			}
			st.mainArm = player.getMainArm();
			ItemStack rightStack = st.mainArm == HumanoidArm.RIGHT ? player.getMainHandItem() : player.getOffhandItem();
			ItemStack leftStack = st.mainArm == HumanoidArm.RIGHT ? player.getOffhandItem() : player.getMainHandItem();
			st.rightHandItemStack = rightStack;
			st.leftHandItemStack = leftStack;
			st.headEquipment = player.getItemBySlot(EquipmentSlot.HEAD);
			st.chestEquipment = player.getItemBySlot(EquipmentSlot.CHEST);
			st.legsEquipment = player.getItemBySlot(EquipmentSlot.LEGS);
			st.feetEquipment = player.getItemBySlot(EquipmentSlot.FEET);
			st.x = px;
			st.y = py;
			st.z = pz;
			st.scale = player.getScale();
			st.isCrouching = player.isCrouching();
			st.isVisuallySwimming = player.isVisuallySwimming();
			st.isInWater = player.isInWater();
			st.isFallFlying = player.isFallFlying();
			st.isPassenger = player.isPassenger();
			st.bedOrientation = player.getBedOrientation();
			st.walkAnimationPos = player.walkAnimation.position(partialTick);
			st.walkAnimationSpeed = player.walkAnimation.speed(partialTick);
			float rawBodyYaw = Mth.rotLerp(partialTick, player.yBodyRotO, player.yBodyRot);
			float headYaw = Mth.rotLerp(partialTick, player.yHeadRotO, player.yHeadRot);
			st.bodyRot = rawBodyYaw;
			st.yRot = Mth.wrapDegrees(headYaw - rawBodyYaw);
			st.xRot = Mth.lerp(partialTick, player.xRotO, player.getXRot());
			st.ageInTicks = player.tickCount + partialTick;
			st.lightCoords = 0x00F000F0;

			ArticulatedSkeleton11 skel;
			float effectiveBodyYaw;
			float scale = st.scale > 0.01f ? st.scale : 1.0f;
			boolean slim = st.skin.model() == PlayerModelType.SLIM;
			PoseInput input;
			WeaponWorldRenderer.PreparedThirdPersonWeapon preparedWeapon;
			boolean gearHandsBusy;
			boolean parkour3P;
			String gearHeldHint;

			LastSolvedAvatar cached = LAST_SOLVED_3P_BY_ENTITY.get(entityId);
			if (cached != null && cached.frameNs() == frameNs) {
				skel = cached.skel();
				effectiveBodyYaw = cached.effectiveBodyYaw();
				scale = cached.scale();
				slim = cached.slim();
				input = cached.input();
				preparedWeapon = cached.preparedWeapon();
				gearHandsBusy = cached.gearHandsBusy();
				parkour3P = cached.parkour3P();
				gearHeldHint = cached.gearHeldHint();
			} else {
				if (isLocal && player instanceof LocalPlayer localPlayer) {
					float maxBodyLagDeg = ws.isHoldingFirearm() ? 5.0f : 18.0f;
					float yawDiff = Math.clamp(Mth.wrapDegrees(rawBodyYaw - headYaw), -maxBodyLagDeg, maxBodyLagDeg);
					effectiveBodyYaw = headYaw + yawDiff;
					SolidBlockQuery solidQuery = (bx, by, bz) -> !level.getBlockState(new BlockPos(bx, by, bz))
						.getCollisionShape(level, new BlockPos(bx, by, bz)).isEmpty();
					input = buildLocalFirstPersonPoseInput(
						localPlayer, effectiveBodyYaw, st.walkAnimationPos, st.walkAnimationSpeed,
						Mth.wrapDegrees(headYaw - effectiveBodyYaw), st.xRot, worldState, ws, solidQuery
					);
				} else {
					PoseInput rawInput = buildPoseInput(st, isLocal, localId, worldState, ws, level, false);
					effectiveBodyYaw = LAST_EFFECTIVE_BODY_YAW_BY_ENTITY.getOrDefault(entityId, rawBodyYaw);
					float effHeadRel = Mth.wrapDegrees(headYaw - effectiveBodyYaw);
					input = Math.abs(effHeadRel - rawInput.headYawRelDeg()) > 0.05f
						? new PoseInput(
							rawInput.walkPos(), rawInput.walkSpeed01(), effHeadRel, rawInput.headPitchDeg(), rawInput.timeSec(),
							rawInput.holdingFirearm(), rawInput.holdingItemRight(), rawInput.holdingItemLeft(), rawInput.adsActive(),
							rawInput.sprinting(), rawInput.tacSprinting(), rawInput.crouching(), rawInput.prone(), rawInput.crawling(),
							rawInput.rolling(), rawInput.rollProne(), rawInput.airborne(), rawInput.downed(), rawInput.limpMode(),
							rawInput.actionKind(), rawInput.actionProgress01(), rawInput.rollDirX(), rawInput.rollDirZ(),
							rawInput.rollProgress01(), rawInput.proneTransition01(), rawInput.kneeTuck01(),
							rawInput.proneTurnShuffle01(), rawInput.fireKick01(), rawInput.landingCompression01(),
							rawInput.holdingPistol()
						)
						: rawInput;
				}
				parkour3P = input.actionKind() >= Sector0Messages.BODY_ACTION_MANTLE_1B
					&& input.actionKind() <= Sector0Messages.BODY_ACTION_CLIMB_2B;
				Pose11 pose11 = ArticulatedPlayerPose.solve(input);
				PlayerGearSync gearSync = worldState.playerGear(entityId).orElse(null);
				boolean wearingVest = gearSync != null && gearSync.vestId() != null && !gearSync.vestId().isEmpty();
				pose11 = ArticulatedPlayerPose.applyVestAbductionClearance(
					pose11, wearingVest, input.holdingFirearm(), input.prone(), input.rolling()
				);
				gearHandsBusy = false;
				if (gearSync != null) {
					var gAnim = Sector0ClientMod.gearClientState().stateFor(entityId);
					boolean bpOpen = (gearSync.gearFlags() & Sector0Messages.GEAR_FLAG_BACKPACK_OPEN) != 0
						&& !gearSync.backpackId().isEmpty();
					GearClientState.ThirdPersonGearArms gArms = GearClientState.computeThirdPersonGearArms(
						gearSync.activeActionKind(), gAnim.smoothActionT, bpOpen
					);
					if (gArms != null) {
						gearHandsBusy = true;
						BonePose t = pose11.torso();
						BonePose h = pose11.head();
						pose11 = new Pose11(
							pose11.pelvis(),
							new BonePose(t.posX(), t.posY(), t.posZ(), t.rotXDeg() + gArms.torsoPitchBiasDeg(), t.rotYDeg(), t.rotZDeg()),
							new BonePose(h.posX(), h.posY(), h.posZ(), h.rotXDeg() + gArms.headPitchBiasDeg(), h.rotYDeg(), h.rotZDeg()),
							gArms.rightArmUpper(), gArms.rightArmLower(), gArms.leftArmUpper(), gArms.leftArmLower(),
							pose11.rightLegUpper(), pose11.rightLegLower(), pose11.leftLegUpper(), pose11.leftLegLower(),
							pose11.proneBarrelRoll()
						);
					}
				}
				if (!gearHandsBusy && !input.holdingFirearm()) {
					HeldItemPoseLibrary.Context heldCtx = buildHeldItemPoseContext(
						st, input, isLocal, worldState, Sector0ClientMod.radioClientState(), nowMs
					);
					ThirdPersonHeldOverlay heldOverlay = HeldItemPoseLibrary.solve(heldCtx);
					if (heldOverlay != null) {
						pose11 = HeldItemPoseLibrary.applyOverlay(pose11, heldOverlay);
					}
				}
				skel = computeSkeletonMatrices(pose11, slim);
				if (parkour3P) {
					double[] pkLeft = new double[3];
					double[] pkRight = new double[3];
					boolean hasAnchors = isLocal
						? Sector0ClientMod.parkourController().copyLedgeHandAnchorsWorld(pkLeft, pkRight)
						: resolveRemoteParkourAnchors(entityId, input.actionKind(), px, py, pz, effectiveBodyYaw, level, pkLeft, pkRight);
					if (hasAnchors) {
						skel = applyParkourWorldHandIk(
							skel, slim, input.actionKind(), input.actionProgress01(),
							px, py, pz, effectiveBodyYaw, pkLeft, pkRight
						);
					}
				}
				preparedWeapon = null;
				if (input.holdingFirearm() && !gearHandsBusy && !parkour3P && !input.downed()) {
					preparedWeapon = WeaponWorldRenderer.prepareThirdPersonWeaponArticulated(st, skel, input, slim, false);
					if (preparedWeapon != null) {
						var p = preparedWeapon.placement();
						float supportIkBlend = p.twoHanded() ? 1.0f : 0.0f;
						int actK = input.actionKind();
						if (!p.twoHanded()
							&& (actK == Sector0Messages.BODY_ACTION_RELOAD_TAC || actK == Sector0Messages.BODY_ACTION_RELOAD_DRY)) {
							float u = Math.clamp((input.actionProgress01() - 0.76f) / 0.22f, 0.0f, 1.0f);
							supportIkBlend = u * u * (3.0f - 2.0f * u);
						}
						skel = applyThirdPersonWeaponArmIk(
							skel, slim,
							preparedWeapon.rightWristTarget(), preparedWeapon.leftWristTarget(),
							supportIkBlend, preparedWeapon.leftHandWeapon(),
							p.rightElbowPole(), p.leftElbowPole()
						);
					}
				}
				gearHeldHint = resolvePeerHeldVisualId(st, worldState);
			}

			int casterId = -entityId;
			SubmitNodeCollector shadowCapture = Sector0ShadowCaptureCollector.captureOnly(shadowCol, casterId);

			poseStack.pushPose();
			poseStack.translate(dx, dy, dz);
			poseStack.rotateDegrees(Axis.YP, 180.0f - effectiveBodyYaw);
			if (Math.abs(scale - 1.0f) > 1e-3f) {
				poseStack.scale(scale, scale, scale);
			}

			// 1) Full 11-bone articulated body (including head!) + vanilla armor (skip transparent 2nd-layer skin boxes)
			submitArticulatedBodyAndArmor(
				poseStack, shadowCapture, skel, st.skin.body().texturePath(), slim,
				false, false, false, false, false, false,
				st.headEquipment, st.chestEquipment, st.legsEquipment, st.feetEquipment,
				fullMask, false, 0x00F000F0, 0xFFFFFFFF
			);
			// 2) Full tactical gear (helmet + NVG + vest/plates + backpack) — always firstPersonLocalBody=false so 1P casts helmet/vest shadow!
			GearWorldRenderer.submitArticulatedPlayerGear(
				poseStack, shadowCapture, skel, entityId, false, input.prone(), input.rolling(), 0x00F000F0, 0xFFFFFFFF, gearHeldHint
			);
			// 3) Held firearm + all mounted attachments (optics, suppressors, magazines, lasers, grips)
			if (preparedWeapon != null) {
				WeaponWorldRenderer.submitPreparedThirdPersonWeapon(
					poseStack, shadowCapture, 0x00F000F0, st, preparedWeapon
				);
			} else if (input.holdingFirearm() && !gearHandsBusy && !parkour3P) {
				ArticulatedHandAnchors anchors = buildHandAnchors(skel, input);
				WeaponWorldRenderer.submitThirdPersonWeaponArticulated(
					poseStack, shadowCapture, 0x00F000F0, st, anchors, nowMs
				);
			}
			// 4) Sector-0 held equipment, medical, radio, grenades, UAV controller, goggles
			EquipmentWorldRenderer.submitThirdPersonArticulatedHeldItems(
				skel, poseStack, shadowCapture, 0x00F000F0, st,
				Sector0ClientMod.radioClientState(), worldState, nowMs,
				gearHandsBusy || parkour3P, input.holdingFirearm(), input.actionKind(), 0xFFFFFFFF, false
			);
			// 5) Vanilla Minecraft held items (blocks, swords/tools, shields, bows, crossbows, tridents, torches, generic)
			if (!gearHandsBusy && !parkour3P) {
				Matrix4f playerRootMat = poseStack.last().pose();
				if (!input.holdingFirearm() && isVanillaHeldItem(rightStack)) {
					handCamMat.set(playerRootMat).mul(skel.rArmLM());
					shadowCol.emitVanillaHeldItem(rightStack, handCamMat, false, casterId);
				}
				if ((!input.holdingFirearm() || input.holdingPistol()) && isVanillaHeldItem(leftStack)) {
					handCamMat.set(playerRootMat).mul(skel.lArmLM());
					shadowCol.emitVanillaHeldItem(leftStack, handCamMat, true, casterId);
				}
			}
			poseStack.popPose();
		}
	}

	private static boolean isVanillaHeldItem(ItemStack stack) {
		if (stack == null || stack.isEmpty()) {
			return false;
		}
		String id = EquipmentAssetRegistry.resolveHeldItemId(stack).orElse(null);
		if (id == null || id.isEmpty()) {
			return true;
		}
		return !WeaponAssetRegistry.isFirearmRelatedItem(id)
			&& !EquipmentAssetRegistry.isSector0ItemId(id)
			&& !MedicalAssetRegistry.isMedicalOrProvision(id)
			&& !EquipmentWorldRenderer.isAnySector0VisualItemId(id);
	}

	private static String resolvePeerHeldVisualId(AvatarRenderState state, ClientWorldState worldState) {
		String rightId = EquipmentAssetRegistry.resolveHeldItemId(state.rightHandItemStack).orElse(null);
		if (rightId != null && !rightId.isEmpty()) {
			return rightId;
		}
		String leftId = EquipmentAssetRegistry.resolveHeldItemId(state.leftHandItemStack).orElse(null);
		if (leftId != null && !leftId.isEmpty()) {
			return leftId;
		}
		PeerUavVisualEntry peerUav = worldState != null ? worldState.peerUavVisual(state.id).orElse(null) : null;
		return peerUav != null && peerUav.heldItemId() != null ? peerUav.heldItemId() : "";
	}

	private static HeldItemPoseLibrary.Context buildHeldItemPoseContext(
		AvatarRenderState state,
		PoseInput input,
		boolean isLocal,
		ClientWorldState worldState,
		RadioClientState radioState,
		long nowMs
	) {
		String rightId = EquipmentAssetRegistry.resolveHeldItemId(state.rightHandItemStack).orElse(null);
		String leftId = EquipmentAssetRegistry.resolveHeldItemId(state.leftHandItemStack).orElse(null);
		PeerUavVisualEntry peerUav = worldState != null ? worldState.peerUavVisual(state.id).orElse(null) : null;
		PeerRadioVisual peerRadio = radioState != null ? radioState.peerVisual(state.id).orElse(null) : null;
		if (isLocal
			&& EquipmentWorldRenderer.localGrenadeAnimPhase() != EquipmentWorldRenderer.GrenadeAnimPhase.IDLE
			&& !EquipmentWorldRenderer.isLocalGrenadeReinsertStowing()
			&& EquipmentWorldRenderer.localGrenadeId() != null) {
			boolean grenOnRight = (state.mainArm == HumanoidArm.RIGHT) ^ EquipmentWorldRenderer.isLocalGrenadeInOffHand();
			if (grenOnRight && rightId == null) {
				rightId = EquipmentWorldRenderer.localGrenadeId();
			} else if (!grenOnRight && leftId == null) {
				leftId = EquipmentWorldRenderer.localGrenadeId();
			}
		}
		if (!isLocal && rightId == null && leftId == null) {
			if (peerUav != null && EquipmentWorldRenderer.isAnySector0VisualItemId(peerUav.heldItemId())) {
				if (state.mainArm == HumanoidArm.RIGHT) {
					rightId = peerUav.heldItemId();
				} else {
					leftId = peerUav.heldItemId();
				}
			} else if (peerRadio != null && peerRadio.jammerHeld()) {
				rightId = EquipmentAssetRegistry.ID_EW_JAMMER_DOME;
			} else if (peerRadio != null && peerRadio.radioHeld()) {
				if (state.mainArm == HumanoidArm.RIGHT) {
					rightId = EquipmentAssetRegistry.ID_TACTICAL_RADIO;
				} else {
					leftId = EquipmentAssetRegistry.ID_TACTICAL_RADIO;
				}
			}
		}

		PeerMedicalVisualSync peerMed = worldState != null ? worldState.peerMedicalVisual(state.id).orElse(null) : null;
		int medAnim = peerMed != null ? peerMed.animKind() : MedicalClientState.ANIM_NONE;
		String medItem = peerMed != null ? peerMed.heldItemId() : "";
		int medPhaseTag = HeldItemPoseLibrary.MED_PHASE_NONE;
		float medPhaseP = 0.0f;
		if (isLocal) {
			var localUse = Sector0ClientMod.medicalUseAnimController();
			var localProv = Sector0ClientMod.provisionLoopController();
			if (localUse.isActive()) {
				medItem = localUse.itemId();
				medPhaseTag = HeldItemPoseLibrary.MED_PHASE_CONSUMING;
				medPhaseP = localUse.progress01();
				medAnim = switch (localUse.kind()) {
					case SYRINGE_INJECT -> MedicalClientState.ANIM_SELF_INJECT;
					case PILL_SWALLOW -> MedicalClientState.ANIM_SELF_PILLS;
					case BANDAGE_FINISH -> MedicalAssetRegistry.ID_CMS_KIT.equals(medItem)
						? MedicalClientState.ANIM_SELF_SURGERY
						: MedicalClientState.ANIM_SELF_BANDAGE;
					default -> medAnim;
				};
			} else if (localProv.isActive()) {
				medAnim = MedicalClientState.ANIM_SELF_EAT_DRINK;
				medItem = localProv.itemId();
				medPhaseTag = switch (localProv.phase()) {
					case OPENING -> HeldItemPoseLibrary.MED_PHASE_OPENING;
					case CONSUMING -> HeldItemPoseLibrary.MED_PHASE_CONSUMING;
					case CLOSING -> HeldItemPoseLibrary.MED_PHASE_CLOSING;
					default -> HeldItemPoseLibrary.MED_PHASE_NONE;
				};
				float dur = Math.max(0.05f, localProv.currentPhaseDurationS());
				medPhaseP = Math.clamp(localProv.renderPhaseTimeS() / dur, 0.0f, 1.0f);
			} else if (medAnim == MedicalClientState.ANIM_SELF_INJECT) {
				// Never play self-inject locally while merely dialing the syringe dose menu; only commit triggers localUse.
				medAnim = MedicalClientState.ANIM_NONE;
			}
		} else if (medAnim == MedicalClientState.ANIM_SELF_EAT_DRINK && worldState != null) {
			float elapsedS = worldState.peerMedicalVisualElapsedSec(state.id, System.nanoTime());
			float openDur = Math.max(0.05f, com.sector0.client.medical.MedicalPoseAnimator.ProvisionLoopController.phaseDurationS(
				medItem, com.sector0.client.medical.MedicalPoseAnimator.ProvisionLoopController.Phase.OPENING
			));
			if (elapsedS < openDur) {
				medPhaseTag = HeldItemPoseLibrary.MED_PHASE_OPENING;
				medPhaseP = Math.clamp(elapsedS / openDur, 0.0f, 1.0f);
			} else {
				float consumeDur = Math.max(0.05f, com.sector0.client.medical.MedicalPoseAnimator.ProvisionLoopController.phaseDurationS(
					medItem, com.sector0.client.medical.MedicalPoseAnimator.ProvisionLoopController.Phase.CONSUMING
				));
				medPhaseTag = HeldItemPoseLibrary.MED_PHASE_CONSUMING;
				medPhaseP = Math.clamp(((elapsedS - openDur) % consumeDur) / consumeDur, 0.0f, 1.0f);
			}
		} else if (medAnim == MedicalClientState.ANIM_SELF_INJECT && worldState != null) {
			float elapsedS = worldState.peerMedicalVisualElapsedSec(state.id, System.nanoTime());
			medPhaseTag = HeldItemPoseLibrary.MED_PHASE_CONSUMING;
			medPhaseP = Math.clamp(
				elapsedS / com.sector0.client.medical.MedicalPoseAnimator.FirstPersonUseAnimController.INJECT_DURATION_S,
				0.0f, 1.0f
			);
		}

		boolean radioTx = isLocal
			? (radioState != null && radioState.handheldTx())
			: (peerRadio != null && peerRadio.txActive());
		var gPose = EquipmentWorldRenderer.resolveEntityGrenadeHandPose(state.id, isLocal, peerUav, nowMs);
		boolean grenadeUnderhand;
		if (isLocal) {
			grenadeUnderhand = EquipmentWorldRenderer.localGrenadeUnderhand();
		} else if (input.actionKind() == Sector0Messages.BODY_ACTION_GRENADE_WINDUP_UNDERHAND) {
			grenadeUnderhand = true;
		} else if (input.actionKind() == Sector0Messages.BODY_ACTION_ITEM_THROW && worldState != null) {
			grenadeUnderhand = worldState.bodyAnimState(state.id).map(s -> s.rollDirXQ() != 0).orElse(false);
		} else {
			grenadeUnderhand = false;
		}
		boolean gogglesDown = isLocal
			? (EquipmentWorldRenderer.isLocalFpvGogglesLowered() || (peerUav != null && peerUav.gogglesDown()))
			: (peerUav != null && peerUav.gogglesDown());
		float slx = 0.0f;
		float srx = 0.0f;
		if (isLocal) {
			float[] axes = EquipmentWorldRenderer.controllerStickInput();
			if (axes.length >= 4) {
				slx = axes[0];
				srx = axes[2];
			}
		} else if (peerUav != null) {
			slx = peerUav.stickLeftX();
			srx = peerUav.stickRightX();
		}

		float heldActionProgress = input.actionProgress01();
		if (!isLocal && input.actionKind() == Sector0Messages.BODY_ACTION_ITEM_THROW) {
			// Server emits BODY_ACTION_ITEM_THROW AT release (after client's 0.18 s windup), so start remote
			// follow-through directly at the release whip ap=0.34..1.00 (ZERO backward windup after release!).
			heldActionProgress = 0.34f + Math.clamp(heldActionProgress, 0.0f, 1.0f) * 0.66f;
		}
		return HeldItemPoseLibrary.Context.full(
			rightId, leftId, state.mainArm == HumanoidArm.RIGHT,
			input.actionKind(), heldActionProgress,
			medAnim, medItem, medPhaseTag, medPhaseP,
			radioTx, gPose.pinPulled(), gPose.pinPullProgress01(), gPose.spoonPopped(), grenadeUnderhand,
			gogglesDown, slx, srx,
			input.walkPos(), input.walkSpeed01(), input.timeSec(),
			input.prone(), input.rolling(), input.downed(),
			input.headPitchDeg()
		);
	}

	private static ArticulatedHandAnchors buildHandAnchors(ArticulatedSkeleton11 skel, PoseInput in) {
		Vector3f rWrist = skel.rightWristPos();
		Vector3f lWrist = skel.leftWristPos();
		int act = in.actionKind();
		boolean oneHandedAction = act == Sector0Messages.BODY_ACTION_RELOAD_TAC
			|| act == Sector0Messages.BODY_ACTION_RELOAD_DRY
			|| act == Sector0Messages.BODY_ACTION_HOLSTER
			|| act == Sector0Messages.BODY_ACTION_DRAW
			|| act == Sector0Messages.BODY_ACTION_DRAW_FIRST
			|| act == Sector0Messages.BODY_ACTION_MAG_CHECK
			|| act == Sector0Messages.BODY_ACTION_INSPECT;
		boolean twoHanded = !oneHandedAction && !in.rolling() && !in.downed();
		Vector3f upRef = in.rolling() ? skel.torsoUpDir() : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f aimFwd = new Vector3f(0.0f, (float) Math.sin(Math.toRadians(-Math.clamp(in.headPitchDeg(), -40.0f, 40.0f))) * 0.55f, -1.0f);
		if (in.prone()) {
			aimFwd.set(-0.08f, 0.06f, -1.0f);
		} else if (in.rolling()) {
			aimFwd.set(-0.65f, -0.35f, -0.65f);
		} else if (act == Sector0Messages.BODY_ACTION_RELOAD_TAC || act == Sector0Messages.BODY_ACTION_RELOAD_DRY) {
			aimFwd.set(-0.32f, 0.14f, -0.92f);
		} else if (act == Sector0Messages.BODY_ACTION_HOLSTER) {
			aimFwd.set(-0.20f, -0.78f, -0.58f);
		} else if (act == Sector0Messages.BODY_ACTION_INSPECT || act == Sector0Messages.BODY_ACTION_MAG_CHECK) {
			aimFwd.set(-0.48f, 0.18f, -0.85f);
		}
		if (aimFwd.lengthSquared() > 1e-6f) {
			aimFwd.normalize();
		} else {
			aimFwd.set(0.0f, 0.0f, -1.0f);
		}
		float cantRoll = 0.0f;
		if (in.tacSprinting()) {
			cantRoll = -22.0f;
		} else if (in.sprinting()) {
			cantRoll = 18.0f;
		} else if (act == Sector0Messages.BODY_ACTION_RELOAD_TAC || act == Sector0Messages.BODY_ACTION_RELOAD_DRY) {
			cantRoll = -24.0f;
		} else if (act == Sector0Messages.BODY_ACTION_INSPECT || act == Sector0Messages.BODY_ACTION_MAG_CHECK) {
			cantRoll = -28.0f;
		} else if (act == Sector0Messages.BODY_ACTION_CUSTOMIZE) {
			cantRoll = -22.0f;
		} else if (in.rolling()) {
			cantRoll = 24.0f;
		}
		return new ArticulatedHandAnchors(rWrist, lWrist, upRef, aimFwd, twoHanded, in.rolling(), cantRoll);
	}

	/**
	 * Renders the local player's single unified 1P = 3P articulated body: sealed opaque torso, legs,
	 * worn tactical armor &amp; on-chest ballistic plates, pull-off-back backpack, both real articulated arms,
	 * and all 66 non-firearm held items (while publishing real shoulder sockets for rifle 2-bone IK).
	 */
	public static void submitFirstPersonLocalBody(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		ClientWorldState worldState,
		Vec3 cam,
		float partialTick,
		ClientLevel level
	) {
		lastFpShouldersValid = false;
		if (level == null || cam == null) {
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.player == null) {
			return;
		}
		LocalPlayer player = mc.player;
		if (!isUnifiedFirstPersonBodyActive(player, worldState)) {
			return;
		}

		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		long nowMs = System.currentTimeMillis();
		var parkourCtrl = Sector0ClientMod.parkourController();
		double px;
		double py;
		double pz;
		if (parkourCtrl.isActive()) {
			parkourCtrl.stepRenderFrame(Sector0WorldRenderer.frameTimeNs());
			double[] pkPos = parkourCtrl.evaluatePositionAt(parkourCtrl.progress01());
			px = pkPos[0];
			py = pkPos[1];
			pz = pkPos[2];
		} else {
			px = Mth.lerp(partialTick, player.xo, player.getX());
			py = Mth.lerp(partialTick, player.yo, player.getY());
			pz = Mth.lerp(partialTick, player.zo, player.getZ());
		}
		float rawBodyYaw = Mth.rotLerp(partialTick, player.yBodyRotO, player.yBodyRot);
		float headYaw = Mth.rotLerp(partialTick, player.yHeadRotO, player.yHeadRot);
		// Keep 1P body aligned closely with camera yaw (tighter +-5 deg with firearm so body-anchored shoulders never lag sideways).
		float maxBodyLagDeg = ws.isHoldingFirearm() ? 5.0f : 18.0f;
		float yawDiff = Math.clamp(Mth.wrapDegrees(rawBodyYaw - headYaw), -maxBodyLagDeg, maxBodyLagDeg);
		float bodyYaw = headYaw + yawDiff;
		float headPitch = Mth.lerp(partialTick, player.xRotO, player.getXRot());

		SolidBlockQuery solidQuery = (bx, by, bz) -> !level.getBlockState(new BlockPos(bx, by, bz))
			.getCollisionShape(level, new BlockPos(bx, by, bz)).isEmpty();
		float rearOffsetM = ArticulatedPlayerPose.resolveFirstPersonRearOffsetM(
			cam.x, cam.y, cam.z, bodyYaw, solidQuery
		);

		float walkPos = player.walkAnimation.position(partialTick);
		float walkSpeed = player.walkAnimation.speed(partialTick);
		PoseInput input = buildLocalFirstPersonPoseInput(
			player, bodyYaw, walkPos, walkSpeed, Mth.wrapDegrees(headYaw - bodyYaw), headPitch, worldState, ws, solidQuery
		);

		// Step local 144 Hz syringe/medical & provision controllers in unified 1P so audio cues & progress stay silky smooth!
		stepLocalMedicalControllers();

		// Populate reusable local AvatarRenderState snapshot so unified 1P uses the EXACT 3P held-item & gear pipeline!
		AvatarRenderState localState = LOCAL_FP_AVATAR_STATE;
		localState.id = player.getId();
		localState.isInvisible = player.isInvisible();
		localState.skin = player.getSkin();
		localState.mainArm = player.getMainArm();
		localState.rightHandItemStack = player.getMainArm() == HumanoidArm.RIGHT
			? player.getMainHandItem() : player.getOffhandItem();
		localState.leftHandItemStack = player.getMainArm() == HumanoidArm.RIGHT
			? player.getOffhandItem() : player.getMainHandItem();
		localState.headEquipment = player.getItemBySlot(EquipmentSlot.HEAD);

		Pose11 pose11 = ArticulatedPlayerPose.solve(input);
		PlayerGearSync gearSync = worldState.playerGear(player.getId()).orElse(null);
		boolean wearingVestInit = gearSync != null && gearSync.vestId() != null && !gearSync.vestId().isEmpty();
		pose11 = ArticulatedPlayerPose.applyVestAbductionClearance(
			pose11, wearingVestInit, input.holdingFirearm(), input.prone(), input.rolling()
		);
		boolean gearHandsBusy = false;
		if (gearSync != null) {
			var gAnim = Sector0ClientMod.gearClientState().stateFor(player.getId());
			boolean bpOpen = (gearSync.gearFlags() & Sector0Messages.GEAR_FLAG_BACKPACK_OPEN) != 0
				&& !gearSync.backpackId().isEmpty();
			GearClientState.ThirdPersonGearArms gArms = GearClientState.computeThirdPersonGearArms(
				gearSync.activeActionKind(), gAnim.smoothActionT, bpOpen
			);
			if (gArms != null) {
				gearHandsBusy = true;
				BonePose t = pose11.torso();
				BonePose h = pose11.head();
				pose11 = new Pose11(
					pose11.pelvis(),
					new BonePose(t.posX(), t.posY(), t.posZ(), t.rotXDeg() + gArms.torsoPitchBiasDeg(), t.rotYDeg(), t.rotZDeg()),
					new BonePose(h.posX(), h.posY(), h.posZ(), h.rotXDeg() + gArms.headPitchBiasDeg(), h.rotYDeg(), h.rotZDeg()),
					gArms.rightArmUpper(),
					gArms.rightArmLower(),
					gArms.leftArmUpper(),
					gArms.leftArmLower(),
					pose11.rightLegUpper(),
					pose11.rightLegLower(),
					pose11.leftLegUpper(),
					pose11.leftLegLower(),
					pose11.proneBarrelRoll()
				);
			}
		}
		HeldItemPoseLibrary.Context heldCtx1P = null;
		if (!gearHandsBusy && !input.holdingFirearm()) {
			heldCtx1P = buildHeldItemPoseContext(
				localState, input, true, worldState, Sector0ClientMod.radioClientState(), nowMs
			);
			ThirdPersonHeldOverlay heldOverlay = HeldItemPoseLibrary.solve(heldCtx1P);
			if (heldOverlay != null) {
				pose11 = HeldItemPoseLibrary.applyOverlay(pose11, heldOverlay);
				int curSlot = player.getInventory().getSelectedSlot();
				long nowDrawNs = System.nanoTime();
				if (curSlot != lastLocalNonFirearmSlot) {
					lastLocalNonFirearmSlot = curSlot;
					localNonFirearmDrawStartNs = nowDrawNs;
				}
				float drawElapsedS = (nowDrawNs - localNonFirearmDrawStartNs) * 1.0e-9f;
				if (drawElapsedS >= 0.0f && drawElapsedS < NON_FIREARM_DRAW_DURATION_S) {
					float u = drawElapsedS / NON_FIREARM_DRAW_DURATION_S;
					float smooth = u * u * (3.0f - 2.0f * u);
					float dipDeg = (1.0f - smooth) * 34.0f;
					BonePose ru = pose11.rightArmUpper();
					BonePose lu = pose11.leftArmUpper();
					pose11 = new Pose11(
						pose11.pelvis(), pose11.torso(), pose11.head(),
						new BonePose(ru.posX(), ru.posY(), ru.posZ(), ru.rotXDeg() + dipDeg, ru.rotYDeg(), ru.rotZDeg()),
						pose11.rightArmLower(),
						heldOverlay.twoHandedCarry()
							? new BonePose(lu.posX(), lu.posY(), lu.posZ(), lu.rotXDeg() + dipDeg, lu.rotYDeg(), lu.rotZDeg())
							: lu,
						pose11.leftArmLower(),
						pose11.rightLegUpper(), pose11.rightLegLower(),
						pose11.leftLegUpper(), pose11.leftLegLower()
					);
				}
			} else {
				lastLocalNonFirearmSlot = player.getInventory().getSelectedSlot();
			}
		} else {
			lastLocalNonFirearmSlot = player.getInventory().getSelectedSlot();
		}
		boolean parkour1P = input.actionKind() >= Sector0Messages.BODY_ACTION_MANTLE_1B
			&& input.actionKind() <= Sector0Messages.BODY_ACTION_CLIMB_2B;
		pose11 = applyPlayerHitFlinch(player.getId(), pose11, nowMs, true);
		pose11 = ArticulatedPlayerPose.sanitizePoseForFirstPerson(pose11, input.crouching(), parkour1P);
		long nowFpNs = System.nanoTime();
		int gearActKey1P = gearSync != null ? gearSync.activeActionKind() : 0;
		boolean bpOpenKey1P = gearSync != null
			&& (gearSync.gearFlags() & Sector0Messages.GEAR_FLAG_BACKPACK_OPEN) != 0
			&& !gearSync.backpackId().isEmpty();
		int stateKey1P = computePoseTransitionKey(input, gearActKey1P, bpOpenKey1P, heldCtx1P);
		float blendS1P = (input.prone() || input.crouching() || gearHandsBusy)
			? Pose11Crossfader.STANCE_BLEND_S
			: (input.actionKind() == Sector0Messages.BODY_ACTION_ITEM_THROW ? 0.08f : Pose11Crossfader.DEFAULT_BLEND_S);
		pose11 = POSE_CROSSFADER.step(player.getId(), true, stateKey1P, pose11, input.rolling(), blendS1P, nowFpNs);

		boolean rifleShoulderIkActive = input.holdingFirearm() && !gearHandsBusy && !parkour1P;
		boolean vanillaHeldFallback = !parkour1P && isLocalHoldingVanillaOnlyItem(player, ws, gearHandsBusy);
		if (input.rolling()) {
			lastLocalRollActiveNs = nowFpNs;
		}
		boolean localDeadNow = worldState.isEntityDead(player.getId());
		boolean suppressRollBody1P = shouldSuppressFirstPersonBodyDuringRoll(input.rolling(), nowFpNs, lastLocalRollActiveNs)
			|| localDeadNow;
		boolean hideTorsoDuringRollOrProne = suppressRollBody1P
			|| input.downed()
			|| (rifleShoulderIkActive && input.proneTransition01() > 0.35f);
		FirstPersonVisibilityMask mask = suppressRollBody1P
			? new FirstPersonVisibilityMask(false, false, false, false)
			: ArticulatedPlayerPose.resolveUnifiedFirstPersonMask(
				rifleShoulderIkActive, vanillaHeldFallback, hideTorsoDuringRollOrProne
			);
		// Smoothly glide 1P Pass A arms up whenever switching off a holstered rifle/vanilla item (zero 1-frame pop-in, especially prone!)
		long nowAppearNs = System.nanoTime();
		if (mask.renderArms() && !prevFirstPersonArmsVisible && !parkour1P && !gearHandsBusy) {
			fpArmsAppearStartNs = nowAppearNs;
		}
		prevFirstPersonArmsVisible = mask.renderArms();
		if (mask.renderArms() && !parkour1P && !gearHandsBusy && fpArmsAppearStartNs > 0L) {
			float appearS = (nowAppearNs - fpArmsAppearStartNs) * 1.0e-9f;
			if (appearS >= 0.0f && appearS < FP_ARMS_APPEAR_DURATION_S) {
				float u = appearS / FP_ARMS_APPEAR_DURATION_S;
				float smooth = u * u * (3.0f - 2.0f * u);
				float inv = 1.0f - smooth;
				float dipPitch = input.prone() ? 58.0f * inv : 46.0f * inv;
				float tuckElbow = input.prone() ? 22.0f * inv : 14.0f * inv;
				BonePose ru = pose11.rightArmUpper();
				BonePose rl = pose11.rightArmLower();
				BonePose lu = pose11.leftArmUpper();
				BonePose ll = pose11.leftArmLower();
				pose11 = new Pose11(
					pose11.pelvis(), pose11.torso(), pose11.head(),
					new BonePose(ru.posX(), ru.posY(), ru.posZ(), ru.rotXDeg() + dipPitch, ru.rotYDeg(), ru.rotZDeg()),
					new BonePose(rl.posX(), rl.posY(), rl.posZ(), Math.clamp(rl.rotXDeg() + tuckElbow, 0.0f, 130.0f), rl.rotYDeg(), rl.rotZDeg()),
					new BonePose(lu.posX(), lu.posY(), lu.posZ(), lu.rotXDeg() + dipPitch, lu.rotYDeg(), lu.rotZDeg()),
					new BonePose(ll.posX(), ll.posY(), ll.posZ(), Math.clamp(ll.rotXDeg() + tuckElbow, 0.0f, 130.0f), ll.rotYDeg(), ll.rotZDeg()),
					pose11.rightLegUpper(), pose11.rightLegLower(),
					pose11.leftLegUpper(), pose11.leftLegLower(),
					pose11.proneBarrelRoll()
				);
			}
		}

		// In prone, shift body rearward by 0.64 m so shoulders sit cleanly under chin (ZERO torso slab in front of face!).
		// When nodding down or wearing bulky plate carriers / sprinting, shift along real neck-pivot clearance so
		// camera views from upper chest (nipple line) down and NEVER enters the neck stump or 6B45 vest interior.
		float proneRearM = ArticulatedPlayerPose.computeFirstPersonProneRearShiftM(input.proneTransition01());
		float rollArch = input.rolling() ? Mth.sin(Math.clamp(input.rollProgress01(), 0.0f, 1.0f) * Mth.PI) : 0.0f;
		float backWallScale = Math.clamp(
			(rearOffsetM - ArticulatedPlayerPose.MIN_FP_REAR_OFFSET_M)
				/ Math.max(0.01f, ArticulatedPlayerPose.DEFAULT_FP_REAR_OFFSET_M - ArticulatedPlayerPose.MIN_FP_REAR_OFFSET_M),
			0.0f, 1.0f
		);
		boolean wearingVest = gearSync != null && gearSync.vestId() != null && !gearSync.vestId().isEmpty();
		float lookDownRearM = ArticulatedPlayerPose.computeFirstPersonLookDownRearShiftM(headPitch) * backWallScale;
		float torsoClearRearM = ArticulatedPlayerPose.computeFirstPersonTorsoClearanceRearShiftM(
			pose11.torso().rotXDeg(), wearingVest, input.sprinting() || input.tacSprinting()
		) * backWallScale;
		float targetRearM = rearOffsetM + lookDownRearM + torsoClearRearM + proneRearM + 0.26f * rollArch;
		var localProvCtrl = Sector0ClientMod.provisionLoopController();
		boolean localConsumableOrMedActive = !input.holdingFirearm() && !input.prone() && !input.rolling()
			&& (localProvCtrl.isActive() || Sector0ClientMod.medicalUseAnimController().isActive());
		float targetDropYM = -0.14f * rollArch;
		if (parkour1P) {
			// Keep 1P parkour chest/vest safely outside camera near-plane (>= 0.16 m) while hands stay framed on ledge
			targetRearM = Math.max(0.16f, Math.min(targetRearM, 0.20f));
		} else if (localConsumableOrMedActive) {
			// Keep elbows & canteen/syringe outside near-plane without snapping chest into lens
			targetRearM = Math.max(0.13f, Math.min(targetRearM, 0.15f));
			if (localProvCtrl.isActive()
				&& localProvCtrl.phase() == com.sector0.client.medical.MedicalPoseAnimator.ProvisionLoopController.Phase.CONSUMING) {
				targetDropYM -= 0.075f;
			}
		}
		float fpOffDtS = (lastFpOffsetNs == 0L || (nowFpNs - lastFpOffsetNs) > 250_000_000L)
			? 1.0f
			: Math.clamp((nowFpNs - lastFpOffsetNs) * 1.0e-9f, 0.0f, 0.08f);
		lastFpOffsetNs = nowFpNs;
		float fpOffAlpha = fpOffDtS >= 0.99f ? 1.0f : Pose11Crossfader.expAlpha(fpOffDtS, 16.0f);
		smoothFpRearM += (targetRearM - smoothFpRearM) * fpOffAlpha;
		smoothFpDropYM += (targetDropYM - smoothFpDropYM) * fpOffAlpha;
		float totalRearM = smoothFpRearM;
		float rollDropYM = smoothFpDropYM;

		double yawRad = Math.toRadians(bodyYaw);
		double backX = Math.sin(yawRad) * totalRearM;
		double backZ = -Math.cos(yawRad) * totalRearM;

		Identifier skinTex = player.getSkin().body().texturePath();
		boolean slim = player.getSkin().model() == PlayerModelType.SLIM;
		int packedLight = Sector0WorldRenderer.sampleWorldLight(level, px, py + 0.9, pz);
		ArticulatedSkeleton11 skel = computeSkeletonMatrices(pose11, slim);
		Vector3f neckLocal = skel.torsoM().transformPosition(0.0f, TORSO_H_M, 0.0f, new Vector3f());
		double effectiveBodyY = clampFirstPersonBodyOriginY(py + rollDropYM, cam.y, neckLocal.y, input.prone());
		if (parkour1P) {
			double[] pkLeft = new double[3];
			double[] pkRight = new double[3];
			if (Sector0ClientMod.parkourController().copyLedgeHandAnchorsWorld(pkLeft, pkRight)) {
				skel = applyParkourWorldHandIk(
					skel, slim, input.actionKind(), input.actionProgress01(),
					px + backX, effectiveBodyY, pz + backZ, bodyYaw, pkLeft, pkRight
				);
			}
		}

		// Publish real camera-view-space shoulder sockets so WeaponWorldRenderer anchors rifle arms directly to torso shoulders!
		if (rifleShoulderIkActive && mc.gameRenderer != null && mc.gameRenderer.mainCamera() != null) {
			var camObj = mc.gameRenderer.mainCamera();
			Quaternionf bodyRotQ = Axis.YP.rotationDegrees(180.0f - bodyYaw);
			double orgX = px + backX - cam.x;
			double orgY = effectiveBodyY - cam.y;
			double orgZ = pz + backZ - cam.z;
			projectBodyPointToCameraView(
				skel.rArmUM(), 0.0f, 0.0f, 0.0f,
				bodyRotQ, orgX, orgY, orgZ, camObj, LAST_FP_RIGHT_SHOULDER_CAM
			);
			projectBodyPointToCameraView(
				skel.lArmUM(), 0.0f, 0.0f, 0.0f,
				bodyRotQ, orgX, orgY, orgZ, camObj, LAST_FP_LEFT_SHOULDER_CAM
			);
			lastFpShouldersTimeNs = System.nanoTime();
			lastFpShouldersValid = true;
		}

		poseStack.pushPose();
		poseStack.translate(px + backX - cam.x, effectiveBodyY - cam.y, pz + backZ - cam.z);
		poseStack.rotateDegrees(Axis.YP, 180.0f - bodyYaw);
		submitArticulatedBodyAndArmor(
			poseStack, collector, skel, skinTex, slim,
			false, true, true, true, true, true,
			ItemStack.EMPTY,
			player.getItemBySlot(EquipmentSlot.CHEST),
			player.getItemBySlot(EquipmentSlot.LEGS),
			player.getItemBySlot(EquipmentSlot.FEET),
			mask, true, packedLight, 0xFFFFFFFF
		);
		if (mask.renderTorso() && !input.downed() && !localDeadNow) {
			String gearHeldHint = resolvePeerHeldVisualId(localState, worldState);
			GearWorldRenderer.submitArticulatedPlayerGear(
				poseStack, collector, skel, player.getId(), true, input.prone() || input.downed(), input.rolling(), packedLight, 0xFFFFFFFF, gearHeldHint
			);
		}
		if (mask.renderArms() && !parkour1P) {
			EquipmentWorldRenderer.submitThirdPersonArticulatedHeldItems(
				skel, poseStack, collector, packedLight, localState,
				Sector0ClientMod.radioClientState(), worldState, nowMs,
				gearHandsBusy, input.holdingFirearm(), input.actionKind(), 0xFFFFFFFF, true
			);
		}
		PlayerModel medModel = slim ? cachedSlimModel : cachedClassicModel;
		if (medModel != null && mask.renderTorso()) {
			poseStack.pushPose();
			applyPelvisTransform(poseStack, pose11);
			poseStack.translate(0.0f, -PELVIS_Y_M, 0.0f);
			poseStack.scale(-1.0f, -1.0f, 1.0f);
			poseStack.translate(0.0f, -1.501f, 0.0f);
			syncPlayerModelFromSkeleton(medModel, skel);
			EquipmentWorldRenderer.submitFirstPersonBodyMedicalLayers(
				medModel, poseStack, collector, packedLight, player.getId(), worldState, mask.renderArms()
			);
			poseStack.popPose();
		}
		poseStack.popPose();
	}

	private static void projectBodyPointToCameraView(
		Matrix4f boneMat,
		float lx, float ly, float lz,
		Quaternionf bodyRotQ,
		double orgX, double orgY, double orgZ,
		net.minecraft.client.Camera camObj,
		Vector3f outCamView
	) {
		Vector3f p = boneMat.transformPosition(lx, ly, lz, new Vector3f());
		bodyRotQ.transform(p);
		float rx = (float) (orgX + p.x);
		float ry = (float) (orgY + p.y);
		float rz = (float) (orgZ + p.z);
		var fwd = camObj.forwardVector();
		var up = camObj.upVector();
		var left = camObj.leftVector();
		outCamView.set(
			-(rx * left.x() + ry * left.y() + rz * left.z()),
			rx * up.x() + ry * up.y() + rz * up.z(),
			-(rx * fwd.x() + ry * fwd.y() + rz * fwd.z())
		);
	}

	private static void submitArticulatedBodyAndArmor(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		ArticulatedSkeleton11 skel,
		Identifier skinTex,
		boolean slim,
		boolean showHat,
		boolean showJacket,
		boolean showRightSleeve,
		boolean showLeftSleeve,
		boolean showRightPants,
		boolean showLeftPants,
		ItemStack headEquip,
		ItemStack chestEquip,
		ItemStack legsEquip,
		ItemStack feetEquip,
		FirstPersonVisibilityMask mask,
		boolean firstPersonBody,
		int packedLight,
		int tintArgb
	) {
		int armW = slim ? 3 : 4;
		float armHalfW = (armW * 0.5f) * PX;
		float armHalfD = 2.0f * PX;
		float legHalfW = 2.0f * PX;
		float legHalfD = 2.0f * PX;
		float torsoHalfW = 4.0f * PX;
		float torsoHalfD = firstPersonBody ? ArticulatedPlayerPose.FP_TORSO_HALF_DEPTH_M : (2.0f * PX);
		float torsoTopH = firstPersonBody ? ArticulatedPlayerPose.FP_TORSO_HEIGHT_M : TORSO_H_M;
		int torsoVOff = firstPersonBody ? 3 : 0;
		int torsoSliceH = firstPersonBody ? 9 : 12;

		Matrix4f pelvisM = skel.pelvisM();
		Matrix4f torsoM = skel.torsoM();
		Matrix4f headM = skel.headM();
		Matrix4f rArmUM = skel.rArmUM();
		Matrix4f rArmLM = skel.rArmLM();
		Matrix4f lArmUM = skel.lArmUM();
		Matrix4f lArmLM = skel.lArmLM();
		Matrix4f rLegUM = skel.rLegUM();
		Matrix4f rLegLM = skel.rLegLM();
		Matrix4f lLegUM = skel.lLegUM();
		Matrix4f lLegLM = skel.lLegLM();

		// 1) Base skin + 2nd overlay layers (64x64) — seamless 3-ring skinned joints & sealed sockets (100% vanilla at rest!)
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(skinTex),
			(pose, vc) -> {
				Matrix4f bp = pose.pose();
				Matrix3f bn = pose.normal();
				if (mask.renderTorso()) {
					// Continuous 3-ring waist-skinned torso welded to pelvisM at y=0 & torsoM at top (zero waist/hip gap!)
					FirstPersonArmRenderer.emitConnectedTorso(
						vc, bp, bn, pelvisM, torsoM,
						-torsoHalfW, torsoHalfW, 0.0f, WAIST_RING_Y_M, torsoTopH, -torsoHalfD, torsoHalfD,
						1.0f, 16, 16, 8, 4, torsoVOff, torsoSliceH, false, 64f, 64f, tintArgb, packedLight
					);
					if (showJacket) {
						FirstPersonArmRenderer.emitConnectedTorso(
							vc, bp, bn, pelvisM, torsoM,
							-torsoHalfW - OVERLAY_INFLATE_M, torsoHalfW + OVERLAY_INFLATE_M,
							-OVERLAY_INFLATE_M, WAIST_RING_Y_M, torsoTopH + OVERLAY_INFLATE_M,
							-torsoHalfD - OVERLAY_INFLATE_M, torsoHalfD + OVERLAY_INFLATE_M,
							1.0f, 16, 32, 8, 4, torsoVOff, torsoSliceH, false, 64f, 64f, tintArgb, packedLight
						);
					}
				}
				if (mask.renderHead()) {
					float hHalf = HEAD_SIZE_M * 0.5f;
					emitBox(vc, bp, bn, headM, -hHalf, hHalf, 0.0f, HEAD_SIZE_M, -hHalf, hHalf, 0, 0, 8, 8, 8, 64f, 64f, tintArgb, packedLight);
					// 2-bone skinned neck collar anchored inside torsoM & headM (zero poke-out on 75 deg head turns!)
					emitNeckCollarSocket(vc, bp, bn, torsoM, headM, torsoHalfD, 64f, 64f, tintArgb, packedLight);
					if (showHat) {
						float ho = OVERLAY_INFLATE_M * 1.4f;
						emitBox(vc, bp, bn, headM, -hHalf - ho, hHalf + ho, -ho, HEAD_SIZE_M + ho, -hHalf - ho, hHalf + ho, 32, 0, 8, 8, 8, 64f, 64f, tintArgb, packedLight);
					}
				}
				if (mask.renderArms()) {
					FirstPersonArmRenderer.emitConnectedLimb(
						vc, bp, bn, rArmUM, rArmLM, SEG_H_M,
						-armHalfW, armHalfW, 2.0f * PX, -SEG_H_M, -armHalfD, armHalfD,
						40, 16, armW, 4, 6, 64f, 64f, tintArgb, packedLight
					);
					if (mask.renderTorso()) {
						emitShoulderSocket(vc, bp, bn, torsoM, rArmUM, torsoHalfW, torsoHalfD, torsoTopH, armHalfW, armHalfD, true, 40, 16, armW, 4, 64f, 64f, tintArgb, packedLight);
					}
					if (showRightSleeve) {
						FirstPersonArmRenderer.emitConnectedLimb(
							vc, bp, bn, rArmUM, rArmLM, SEG_H_M,
							-armHalfW - OVERLAY_INFLATE_M, armHalfW + OVERLAY_INFLATE_M, 2.0f * PX + OVERLAY_INFLATE_M, -SEG_H_M - OVERLAY_INFLATE_M,
							-armHalfD - OVERLAY_INFLATE_M, armHalfD + OVERLAY_INFLATE_M,
							40, 32, armW, 4, 6, 64f, 64f, tintArgb, packedLight
						);
					}
					FirstPersonArmRenderer.emitConnectedLimb(
						vc, bp, bn, lArmUM, lArmLM, SEG_H_M,
						-armHalfW, armHalfW, 2.0f * PX, -SEG_H_M, -armHalfD, armHalfD,
						32, 48, armW, 4, 6, 64f, 64f, tintArgb, packedLight
					);
					if (mask.renderTorso()) {
						emitShoulderSocket(vc, bp, bn, torsoM, lArmUM, torsoHalfW, torsoHalfD, torsoTopH, armHalfW, armHalfD, false, 32, 48, armW, 4, 64f, 64f, tintArgb, packedLight);
					}
					if (showLeftSleeve) {
						FirstPersonArmRenderer.emitConnectedLimb(
							vc, bp, bn, lArmUM, lArmLM, SEG_H_M,
							-armHalfW - OVERLAY_INFLATE_M, armHalfW + OVERLAY_INFLATE_M, 2.0f * PX + OVERLAY_INFLATE_M, -SEG_H_M - OVERLAY_INFLATE_M,
							-armHalfD - OVERLAY_INFLATE_M, armHalfD + OVERLAY_INFLATE_M,
							48, 48, armW, 4, 6, 64f, 64f, tintArgb, packedLight
						);
					}
				}
				if (mask.renderLegs()) {
					FirstPersonArmRenderer.emitConnectedLimb(
						vc, bp, bn, rLegUM, rLegLM, SEG_H_M,
						-legHalfW, legHalfW, 0.0f, -SEG_H_M, -legHalfD, legHalfD,
						0, 16, 4, 4, 6, 64f, 64f, tintArgb, packedLight
					);
					if (mask.renderTorso()) {
						emitHipSocket(vc, bp, bn, pelvisM, rLegUM, true, torsoHalfD, legHalfW, legHalfD, 0, 16, 4, 4, 64f, 64f, tintArgb, packedLight);
					}
					if (showRightPants) {
						FirstPersonArmRenderer.emitConnectedLimb(
							vc, bp, bn, rLegUM, rLegLM, SEG_H_M,
							-legHalfW - OVERLAY_INFLATE_M, legHalfW + OVERLAY_INFLATE_M, OVERLAY_INFLATE_M, -SEG_H_M - OVERLAY_INFLATE_M,
							-legHalfD - OVERLAY_INFLATE_M, legHalfD + OVERLAY_INFLATE_M,
							0, 32, 4, 4, 6, 64f, 64f, tintArgb, packedLight
						);
					}
					FirstPersonArmRenderer.emitConnectedLimb(
						vc, bp, bn, lLegUM, lLegLM, SEG_H_M,
						-legHalfW, legHalfW, 0.0f, -SEG_H_M, -legHalfD, legHalfD,
						16, 48, 4, 4, 6, 64f, 64f, tintArgb, packedLight
					);
					if (mask.renderTorso()) {
						emitHipSocket(vc, bp, bn, pelvisM, lLegUM, false, torsoHalfD, legHalfW, legHalfD, 16, 48, 4, 4, 64f, 64f, tintArgb, packedLight);
					}
					if (showLeftPants) {
						FirstPersonArmRenderer.emitConnectedLimb(
							vc, bp, bn, lLegUM, lLegLM, SEG_H_M,
							-legHalfW - OVERLAY_INFLATE_M, legHalfW + OVERLAY_INFLATE_M, OVERLAY_INFLATE_M, -SEG_H_M - OVERLAY_INFLATE_M,
							-legHalfD - OVERLAY_INFLATE_M, legHalfD + OVERLAY_INFLATE_M,
							0, 48, 4, 4, 6, 64f, 64f, tintArgb, packedLight
						);
					}
				}
			}
		);

		// 2) Continuous skinned vanilla/dyed armor (64x32 sheets welded cleanly across waist, elbows, and knees!)
		if (mask.renderHead() && !headEquip.isEmpty()) {
			submitArmorSlot(poseStack, collector, headEquip, EquipmentClientInfo.LayerType.HUMANOID, packedLight, (vc, bp, bn, argb) -> {
				float hHalf = HEAD_SIZE_M * 0.5f + ARMOR_OUTER_INFLATE_M;
				emitBox(vc, bp, bn, headM, -hHalf, hHalf, -ARMOR_OUTER_INFLATE_M, HEAD_SIZE_M + ARMOR_OUTER_INFLATE_M, -hHalf, hHalf, 0, 0, 8, 8, 8, 64f, 32f, argb, packedLight);
			});
		}
		if (!chestEquip.isEmpty()) {
			submitArmorSlot(poseStack, collector, chestEquip, EquipmentClientInfo.LayerType.HUMANOID, packedLight, (vc, bp, bn, argb) -> {
				float cInfl = firstPersonBody ? (ARMOR_INNER_INFLATE_M * 0.7f) : ARMOR_OUTER_INFLATE_M;
				if (mask.renderTorso()) {
					FirstPersonArmRenderer.emitConnectedTorso(
						vc, bp, bn, pelvisM, torsoM,
						-torsoHalfW - cInfl, torsoHalfW + cInfl, -cInfl, WAIST_RING_Y_M, torsoTopH + cInfl,
						-torsoHalfD - cInfl, torsoHalfD + cInfl,
						1.0f, 16, 16, 8, 4, torsoVOff, torsoSliceH, false, 64f, 32f, argb, packedLight
					);
				}
				if (mask.renderArms()) {
					float aw = 2.0f * PX + ARMOR_OUTER_INFLATE_M;
					FirstPersonArmRenderer.emitConnectedLimb(
						vc, bp, bn, rArmUM, rArmLM, SEG_H_M,
						-aw, aw, 2.0f * PX + ARMOR_OUTER_INFLATE_M, -SEG_H_M - ARMOR_OUTER_INFLATE_M, -aw, aw,
						40, 16, 4, 4, 6, 64f, 32f, argb, packedLight
					);
					if (mask.renderTorso()) {
						emitShoulderSocket(vc, bp, bn, torsoM, rArmUM, torsoHalfW + cInfl, torsoHalfD + cInfl, torsoTopH + cInfl, aw, aw, true, 40, 16, 4, 4, 64f, 32f, argb, packedLight);
					}
					FirstPersonArmRenderer.emitConnectedLimb(
						vc, bp, bn, lArmUM, lArmLM, SEG_H_M,
						-aw, aw, 2.0f * PX + ARMOR_OUTER_INFLATE_M, -SEG_H_M - ARMOR_OUTER_INFLATE_M, -aw, aw,
						40, 16, 4, 4, 6, 64f, 32f, argb, packedLight
					);
					if (mask.renderTorso()) {
						emitShoulderSocket(vc, bp, bn, torsoM, lArmUM, torsoHalfW + cInfl, torsoHalfD + cInfl, torsoTopH + cInfl, aw, aw, false, 40, 16, 4, 4, 64f, 32f, argb, packedLight);
					}
				}
			});
		}
		if (!legsEquip.isEmpty()) {
			submitArmorSlot(poseStack, collector, legsEquip, EquipmentClientInfo.LayerType.HUMANOID_LEGGINGS, packedLight, (vc, bp, bn, argb) -> {
				if (mask.renderTorso()) {
					// Continuous pelvis-to-waist leggings belt (bottom 5 px; topBlendWeight=5/12 matches 3P torso waist linear blend!)
					FirstPersonArmRenderer.emitConnectedTorso(
						vc, bp, bn, pelvisM, torsoM,
						-torsoHalfW - ARMOR_INNER_INFLATE_M, torsoHalfW + ARMOR_INNER_INFLATE_M,
						0.0f, 0.0f, 5.0f * PX, -torsoHalfD - ARMOR_INNER_INFLATE_M, torsoHalfD + ARMOR_INNER_INFLATE_M,
						5.0f / 12.0f, 16, 16, 8, 4, 7, 5, false, 64f, 32f, argb, packedLight
					);
				}
				if (mask.renderLegs()) {
					float lw = legHalfW + ARMOR_INNER_INFLATE_M;
					FirstPersonArmRenderer.emitConnectedLimb(
						vc, bp, bn, rLegUM, rLegLM, SEG_H_M,
						-lw, lw, ARMOR_INNER_INFLATE_M, -SEG_H_M, -lw, lw,
						0, 16, 4, 4, 6, 64f, 32f, argb, packedLight
					);
					if (mask.renderTorso()) {
						emitHipSocket(vc, bp, bn, pelvisM, rLegUM, true, torsoHalfD + ARMOR_INNER_INFLATE_M, lw, lw, 0, 16, 4, 4, 64f, 32f, argb, packedLight);
					}
					FirstPersonArmRenderer.emitConnectedLimb(
						vc, bp, bn, lLegUM, lLegLM, SEG_H_M,
						-lw, lw, ARMOR_INNER_INFLATE_M, -SEG_H_M, -lw, lw,
						0, 16, 4, 4, 6, 64f, 32f, argb, packedLight
					);
					if (mask.renderTorso()) {
						emitHipSocket(vc, bp, bn, pelvisM, lLegUM, false, torsoHalfD + ARMOR_INNER_INFLATE_M, lw, lw, 0, 16, 4, 4, 64f, 32f, argb, packedLight);
					}
				}
			});
		}
		if (mask.renderLegs() && !feetEquip.isEmpty()) {
			submitArmorSlot(poseStack, collector, feetEquip, EquipmentClientInfo.LayerType.HUMANOID, packedLight, (vc, bp, bn, argb) -> {
				float bw = legHalfW + ARMOR_OUTER_INFLATE_M;
				emitSeg(vc, bp, bn, rLegLM, -bw, bw, -SEG_H_M - ARMOR_OUTER_INFLATE_M, -0.5f * PX, -bw, bw, 0, 16, 4, 4, 6, true, 64f, 32f, argb, packedLight);
				emitSeg(vc, bp, bn, lLegLM, -bw, bw, -SEG_H_M - ARMOR_OUTER_INFLATE_M, -0.5f * PX, -bw, bw, 0, 16, 4, 4, 6, true, 64f, 32f, argb, packedLight);
			});
		}
	}

	@FunctionalInterface
	private interface ArmorEmitter {
		void emit(VertexConsumer vc, Matrix4f basePose, Matrix3f baseNorm, int argb);
	}

	private static void submitArmorSlot(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		ItemStack stack,
		EquipmentClientInfo.LayerType layerType,
		int packedLight,
		ArmorEmitter emitter
	) {
		Equippable equippable = stack.get(DataComponents.EQUIPPABLE);
		if (equippable == null || equippable.assetId().isEmpty()) {
			return;
		}
		EquipmentAssetManager mgr = equipmentAssets;
		if (mgr == null) {
			return;
		}
		ResourceKey<EquipmentAsset> key = equippable.assetId().get();
		EquipmentClientInfo info = mgr.get(key);
		List<EquipmentClientInfo.Layer> layers = info.getLayers(layerType);
		for (EquipmentClientInfo.Layer layer : layers) {
			Identifier tex = layer.getTextureLocation(layerType);
			int argb = 0xFFFFFFFF;
			if (layer.dyeable().isPresent()) {
				int rgb = DyedItemColor.getOrDefault(stack, DyedItemColor.LEATHER_COLOR);
				argb = 0xFF000000 | (rgb & 0x00FFFFFF);
			}
			final int finalArgb = argb;
			collector.submitCustomGeometry(
				poseStack,
				RenderTypes.armorCutoutNoCull(tex),
				(pose, vc) -> emitter.emit(vc, pose.pose(), pose.normal(), finalArgb)
			);
		}
	}

	private static PoseInput buildPoseInput(
		AvatarRenderState state,
		boolean isLocal,
		int localId,
		ClientWorldState worldState,
		WeaponClientState ws,
		ClientLevel level,
		boolean isGuiPreview
	) {
		float nowS = (System.currentTimeMillis() & 0xFFFFFL) * 0.001f;
		PlayerBodyAnimSync sync = worldState.bodyAnimState(state.id).orElse(null);
		PlayerWeaponVisualSync weaponVis = isLocal
			? ws.getLocalWeaponVisual(localId).orElse(null)
			: ws.getRemoteWeaponVisual(state.id).orElse(null);
		String rawRight = EquipmentAssetRegistry.resolveHeldItemId(state.rightHandItemStack).orElse(null);
		String rawLeft = EquipmentAssetRegistry.resolveHeldItemId(state.leftHandItemStack).orElse(null);
		String active3pWeaponId = (weaponVis != null && WeaponAssetRegistry.isWeaponId(weaponVis.weaponId()))
			? weaponVis.weaponId()
			: (WeaponAssetRegistry.isWeaponId(rawRight) ? rawRight
				: (WeaponAssetRegistry.isWeaponId(rawLeft) ? rawLeft : null));
		boolean holdingFirearm = active3pWeaponId != null;
		boolean holdingPistol = WeaponAssetRegistry.isPistolId(active3pWeaponId);
		boolean downed = isEntityDowned(state.id, localId, worldState);

		PlayerStance stance = ws.getEffectiveStance(state.id, localId);
		boolean prone = !isGuiPreview && (stance == PlayerStance.PRONE || (sync != null && (sync.locomotionFlags() & Sector0Messages.BODY_FLAG_PRONE) != 0));
		long nowInputNs = System.nanoTime();
		float dtInputS = 0.016f;
		if (!isGuiPreview) {
			Long prevNs = LAST_POSE_INPUT_NS_BY_ENTITY.put(state.id, nowInputNs);
			dtInputS = prevNs == null ? 0.016f : Math.clamp((nowInputNs - prevNs) * 1.0e-9f, 0.0f, 0.08f);
		}
		float prevProneT = PRONE_TRANSITION_BY_ENTITY.getOrDefault(state.id, prone ? 1.0f : 0.0f);
		float targetProneT = prone ? 1.0f : 0.0f;
		float proneT = isGuiPreview
			? 0.0f
			: (prevProneT + (targetProneT - prevProneT) * Pose11Crossfader.expAlpha(dtInputS, 14.0f));
		if (!isGuiPreview) {
			PRONE_TRANSITION_BY_ENTITY.put(state.id, proneT);
		}

		// Track in-place prone camera pivot leg shuffle (100% dt-independent yaw velocity detector; read-only in GUI preview!)
		float shuffle = 0.0f;
		if (!isGuiPreview) {
			float prevYaw = LAST_BODY_YAW_BY_ENTITY.getOrDefault(state.id, state.bodyRot);
			float dyaw = Math.abs(Mth.wrapDegrees(state.bodyRot - prevYaw));
			LAST_BODY_YAW_BY_ENTITY.put(state.id, state.bodyRot);
			float yawSpeedDegS = dyaw / Math.max(dtInputS, 0.004f);
			float prevShuf = PRONE_TURN_SHUFFLE_BY_ENTITY.getOrDefault(state.id, 0.0f);
			float targetShuf = (prone && yawSpeedDegS > 36.0f) ? 1.0f : 0.0f;
			float rateHz = targetShuf > prevShuf ? 12.0f : 9.5f;
			shuffle = Math.clamp(prevShuf + (targetShuf - prevShuf) * Pose11Crossfader.expAlpha(dtInputS, rateHz), 0.0f, 1.0f);
			PRONE_TURN_SHUFFLE_BY_ENTITY.put(state.id, shuffle);
		}

		// Track 3P firing recoil pulse from 0x39 fire_seq (dt-independent exponential decay)
		float fireKick = isGuiPreview
			? 0.0f
			: (FIRE_KICK_BY_ENTITY.getOrDefault(state.id, 0.0f) * (float) Math.exp(-dtInputS * 15.0f));
		if (!isGuiPreview) {
			if (sync != null) {
				int prevSeq = LAST_FIRE_SEQ_BY_ENTITY.getOrDefault(state.id, sync.fireSeq());
				if (sync.fireSeq() != prevSeq) {
					fireKick = 1.0f;
					LAST_FIRE_SEQ_BY_ENTITY.put(state.id, sync.fireSeq());
				}
			}
			FIRE_KICK_BY_ENTITY.put(state.id, fireKick);
		}

		float kneeTuck = 0.0f;
		if (prone && level != null) {
			net.minecraft.world.entity.Entity proneEnt = isLocal ? Minecraft.getInstance().player : level.getEntity(state.id);
			if (proneEnt != null) {
				kneeTuck = computeProneNarrowNicheKneeTuckLevel(proneEnt.getX(), proneEnt.getY(), proneEnt.getZ(), state.bodyRot, level);
			}
		}

		if (sync != null && !isLocal) {
			String remoteWeaponId = (weaponVis != null && !weaponVis.weaponId().isEmpty())
				? weaponVis.weaponId()
				: (WeaponAssetRegistry.isWeaponId(rawRight) ? rawRight
					: (WeaponAssetRegistry.isWeaponId(rawLeft) ? rawLeft : ""));
			float smoothProg = smoothRemoteActionProgress01(state.id, sync, nowInputNs, remoteWeaponId);
			float smoothRoll = smoothRemoteRollProgress01(state.id, sync, nowInputNs);
			boolean remoteAirborne = (sync.locomotionFlags() & Sector0Messages.BODY_FLAG_AIRBORNE) != 0;
			float remoteLandC = stepRemoteLandingCompression(state.id, remoteAirborne, nowInputNs);
			PoseInput baseRemote = PoseInput.fromBodyAnimSync(
				sync, state.walkAnimationPos, state.walkAnimationSpeed,
				state.yRot, state.xRot, nowS,
				holdingFirearm, !state.rightHandItemStack.isEmpty(), !state.leftHandItemStack.isEmpty(),
				downed, proneT, kneeTuck, shuffle, fireKick, state.bodyRot
			);
			return new PoseInput(
				baseRemote.walkPos(), baseRemote.walkSpeed01(), baseRemote.headYawRelDeg(), baseRemote.headPitchDeg(), baseRemote.timeSec(),
				baseRemote.holdingFirearm(), baseRemote.holdingItemRight(), baseRemote.holdingItemLeft(), baseRemote.adsActive(),
				baseRemote.sprinting(), baseRemote.tacSprinting(), baseRemote.crouching() || state.isCrouching, baseRemote.prone(), baseRemote.crawling(),
				baseRemote.rolling(), baseRemote.rollProne(), baseRemote.airborne(), baseRemote.downed(), baseRemote.limpMode(),
				baseRemote.actionKind(), smoothProg, baseRemote.rollDirX(), baseRemote.rollDirZ(), smoothRoll,
				baseRemote.proneTransition01(), baseRemote.kneeTuck01(), baseRemote.proneTurnShuffle01(), baseRemote.fireKick01(),
				remoteLandC, holdingPistol
			);
		}

		// Local F5 mirrors live client prediction seamlessly (including customize, mag-pack, and equipment actions!)
		boolean rolling = isLocal && ws.physics().isRolling();
		boolean rollProne = isLocal && ws.physics().isRollProne();
		int actKind = isLocal ? mapLocalActionToBodyKind(ws.actionAnim()) : Sector0Messages.BODY_ACTION_NONE;
		float actProg = isLocal && ws.actionAnimDurationS() > 1e-3f
			? Math.clamp(ws.actionAnimTimeS() / ws.actionAnimDurationS(), 0.0f, 1.0f)
			: 0.0f;
		if (isLocal && Sector0ClientMod.parkourController().isActive()) {
			actKind = Sector0ClientMod.parkourController().activeBodyActionKind();
			actProg = Sector0ClientMod.parkourController().progress01();
		} else if (isLocal && actKind == Sector0Messages.BODY_ACTION_NONE) {
			Minecraft mcInst = Minecraft.getInstance();
			if (!ws.isHoldingFirearm() && ws.unarmedActionKind() != Sector0Messages.BODY_ACTION_NONE) {
				actKind = ws.unarmedActionKind();
				actProg = ws.unarmedActionProgress01();
			} else if (ws.customizeProgress01() > 0.2f) {
				actKind = Sector0Messages.BODY_ACTION_CUSTOMIZE;
				actProg = 0.5f;
			} else if (mcInst != null && mcInst.gui != null && mcInst.gui.screen() instanceof MagPackingScreen) {
				actKind = Sector0Messages.BODY_ACTION_MAG_PACK;
				actProg = 0.5f;
			} else if (EquipmentWorldRenderer.localGrenadeAnimPhase() != EquipmentWorldRenderer.GrenadeAnimPhase.IDLE
				&& !EquipmentWorldRenderer.isLocalGrenadeReinsertStowing()) {
				int[] gAct = resolveLocalGrenadeBodyAction();
				actKind = gAct[0];
				actProg = Float.intBitsToFloat(gAct[1]);
			} else {
				EquipmentWorldRenderer.EquipmentActionKind eqAct = EquipmentWorldRenderer.activeLocalEquipmentActionKind();
				if (eqAct != EquipmentWorldRenderer.EquipmentActionKind.NONE) {
					actProg = EquipmentWorldRenderer.activeLocalEquipmentActionProgress01();
					actKind = switch (eqAct) {
						case THROW_HEAVE, PUMA_LAUNCH -> Sector0Messages.BODY_ACTION_ITEM_THROW;
						case PLACE_MOUNT -> Sector0Messages.BODY_ACTION_ITEM_PLACE;
						case RECOVER_HOIST -> Sector0Messages.BODY_ACTION_ITEM_RECOVER;
						case GOGGLES_FLIP -> Sector0Messages.BODY_ACTION_GOGGLES_TOGGLE;
						default -> Sector0Messages.BODY_ACTION_NONE;
					};
				}
			}
		}
		float[] localRoll = isLocal
			? ArticulatedPlayerPose.projectWorldDirToBodyLocal(ws.physics().rollWorldDirX(), ws.physics().rollWorldDirZ(), state.bodyRot)
			: new float[] {0.0f, 0.0f};
		return new PoseInput(
			state.walkAnimationPos, state.walkAnimationSpeed, state.yRot, state.xRot, nowS,
			holdingFirearm, !state.rightHandItemStack.isEmpty(), !state.leftHandItemStack.isEmpty(),
			isLocal ? ws.adsProgress01() > 0.35f : (weaponVis != null && weaponVis.ads01Q() > 96),
			isLocal && ws.isSprintActive(),
			isLocal && ws.isTacSprinting(),
			stance == PlayerStance.CROUCHING || state.isCrouching,
			prone,
			ws.isEntityCrawling(state.id, localId),
			rolling, rollProne,
			isLocal && Minecraft.getInstance().player != null && !Minecraft.getInstance().player.onGround(),
			downed,
			0,
			actKind, actProg,
			localRoll[0], localRoll[1],
			isLocal ? ws.physics().rollProgress01() : 0.0f,
			proneT, kneeTuck, shuffle, fireKick,
			isLocal ? ws.physics().landingBodyCompression01() : 0.0f,
			holdingPistol
		);
	}

	private static void stepLocalMedicalControllers() {
		var localUseAnim = Sector0ClientMod.medicalUseAnimController();
		if (localUseAnim.isActive()) {
			localUseAnim.stepFrame();
			if (localUseAnim.consumeCapPopIfReached()) {
				com.sector0.client.audio.MedicalAudioController.playTactileFx(
					com.sector0.client.audio.MedicalAudioController.FX_SYRINGE_CAP_POP, 0.82f, 1.0f
				);
			}
			if (localUseAnim.consumeJabImpactIfReached()) {
				com.sector0.client.audio.MedicalAudioController.playTactileFx(
					com.sector0.client.audio.MedicalAudioController.FX_SYRINGE_INJECT, 0.86f, 1.0f
				);
				Sector0ClientMod.cameraShake().addFlinchKick(-0.9f, 0.5f, 1.2f, 0.16f);
			}
		}
		var localProvAnim = Sector0ClientMod.provisionLoopController();
		if (localProvAnim.isActive()) {
			localProvAnim.stepRenderFrame(System.nanoTime());
		}
	}

	private static PoseInput buildLocalFirstPersonPoseInput(
		LocalPlayer player,
		float bodyYawDeg,
		float walkPos,
		float walkSpeed,
		float headYawRel,
		float headPitch,
		ClientWorldState worldState,
		WeaponClientState ws,
		SolidBlockQuery solid
	) {
		float nowS = (System.currentTimeMillis() & 0xFFFFFL) * 0.001f;
		boolean prone = ws.getLocalStance() == PlayerStance.PRONE;
		float proneT = ws.physics().proneProgress01();
		if (prone && proneT < 0.01f) {
			// Avoid 1-frame snap to 1.0f on frame 0 of a live stand/sprint -> prone dive!
			proneT = ws.physics().stanceTransitionProgress01() < 0.999f ? 0.002f : 1.0f;
		}
		float kneeTuck = prone ? computeProneNarrowNicheKneeTuck(player.getX(), player.getY(), player.getZ(), bodyYawDeg, solid) : 0.0f;
		float[] localRoll = ArticulatedPlayerPose.projectWorldDirToBodyLocal(
			ws.physics().rollWorldDirX(), ws.physics().rollWorldDirZ(), bodyYawDeg
		);
		int actKind = mapLocalActionToBodyKind(ws.actionAnim());
		float actProg = ws.actionAnimDurationS() > 1e-3f
			? Math.clamp(ws.actionAnimTimeS() / ws.actionAnimDurationS(), 0.0f, 1.0f)
			: 0.0f;
		if (Sector0ClientMod.parkourController().isActive()) {
			actKind = Sector0ClientMod.parkourController().activeBodyActionKind();
			actProg = Sector0ClientMod.parkourController().progress01();
		} else if (actKind == Sector0Messages.BODY_ACTION_NONE) {
			Minecraft mcInst = Minecraft.getInstance();
			if (!ws.isHoldingFirearm() && ws.unarmedActionKind() != Sector0Messages.BODY_ACTION_NONE) {
				actKind = ws.unarmedActionKind();
				actProg = ws.unarmedActionProgress01();
			} else if (ws.customizeProgress01() > 0.2f) {
				actKind = Sector0Messages.BODY_ACTION_CUSTOMIZE;
				actProg = 0.5f;
			} else if (mcInst != null && mcInst.gui != null && mcInst.gui.screen() instanceof MagPackingScreen) {
				actKind = Sector0Messages.BODY_ACTION_MAG_PACK;
				actProg = 0.5f;
			} else if (EquipmentWorldRenderer.localGrenadeAnimPhase() != EquipmentWorldRenderer.GrenadeAnimPhase.IDLE
				&& !EquipmentWorldRenderer.isLocalGrenadeReinsertStowing()) {
				int[] gAct = resolveLocalGrenadeBodyAction();
				actKind = gAct[0];
				actProg = Float.intBitsToFloat(gAct[1]);
			} else {
				EquipmentWorldRenderer.EquipmentActionKind eqAct = EquipmentWorldRenderer.activeLocalEquipmentActionKind();
				if (eqAct != EquipmentWorldRenderer.EquipmentActionKind.NONE) {
					actProg = EquipmentWorldRenderer.activeLocalEquipmentActionProgress01();
					actKind = switch (eqAct) {
						case THROW_HEAVE, PUMA_LAUNCH -> Sector0Messages.BODY_ACTION_ITEM_THROW;
						case PLACE_MOUNT -> Sector0Messages.BODY_ACTION_ITEM_PLACE;
						case RECOVER_HOIST -> Sector0Messages.BODY_ACTION_ITEM_RECOVER;
						case GOGGLES_FLIP -> Sector0Messages.BODY_ACTION_GOGGLES_TOGGLE;
						default -> Sector0Messages.BODY_ACTION_NONE;
					};
				}
			}
		}
		return new PoseInput(
			walkPos, walkSpeed, headYawRel, headPitch, nowS,
			ws.isHoldingFirearm(), !player.getMainHandItem().isEmpty(), !player.getOffhandItem().isEmpty(),
			ws.adsProgress01() > 0.35f,
			ws.isSprintActive(),
			ws.isTacSprinting(),
			ws.getLocalStance() == PlayerStance.CROUCHING || player.isCrouching(),
			prone,
			ws.isLocalCrawling(),
			ws.physics().isRolling(),
			ws.physics().isRollProne(),
			!player.onGround() && !player.getAbilities().flying,
			isEntityDowned(player.getId(), player.getId(), worldState),
			0,
			actKind, actProg,
			localRoll[0], localRoll[1], ws.physics().rollProgress01(),
			proneT, kneeTuck, 0.0f, 0.0f,
			ws.physics().landingBodyCompression01(),
			WeaponAssetRegistry.isPistolId(ws.heldWeaponId())
		);
	}

	/** Maps live 6-phase local grenade state into Unified 1P = 3P body action & 144 Hz progress. */
	private static int[] resolveLocalGrenadeBodyAction() {
		var phase = EquipmentWorldRenderer.localGrenadeAnimPhase();
		return switch (phase) {
			case PIN_PULLING, PIN_REINSERTING -> new int[] {
				Sector0Messages.BODY_ACTION_GRENADE_PIN,
				Float.floatToRawIntBits(EquipmentWorldRenderer.localGrenadePinPullProgressSmooth01())
			};
			case PIN_HELD -> new int[] {
				EquipmentWorldRenderer.localGrenadeUnderhand()
					? Sector0Messages.BODY_ACTION_GRENADE_WINDUP_UNDERHAND
					: Sector0Messages.BODY_ACTION_GRENADE_COOK,
				Float.floatToRawIntBits(1.0f)
			};
			case THROW_WINDUP -> new int[] {
				Sector0Messages.BODY_ACTION_ITEM_THROW,
				Float.floatToRawIntBits(EquipmentWorldRenderer.localGrenadePhaseProgressSmooth01() * 0.34f)
			};
			case THROW_FOLLOW_THROUGH -> new int[] {
				Sector0Messages.BODY_ACTION_ITEM_THROW,
				Float.floatToRawIntBits(0.34f + EquipmentWorldRenderer.localGrenadePhaseProgressSmooth01() * 0.66f)
			};
			default -> new int[] {Sector0Messages.BODY_ACTION_NONE, Float.floatToRawIntBits(0.0f)};
		};
	}

	private static float computeProneNarrowNicheKneeTuckLevel(double x, double y, double z, float bodyYawDeg, ClientLevel level) {
		return computeProneNarrowNicheKneeTuck(x, y, z, bodyYawDeg, (bx, by, bz) ->
			!level.getBlockState(new BlockPos(bx, by, bz)).getCollisionShape(level, new BlockPos(bx, by, bz)).isEmpty()
		);
	}

	private static float computeProneNarrowNicheKneeTuck(double x, double y, double z, float bodyYawDeg, SolidBlockQuery solid) {
		double yawRad = Math.toRadians(bodyYawDeg);
		double backX = Math.sin(yawRad);
		double backZ = -Math.cos(yawRad);
		int by = (int) Math.floor(y + 0.25);
		for (double d = 0.30; d <= 0.95; d += 0.12) {
			if (solid.isSolid((int) Math.floor(x + backX * d), by, (int) Math.floor(z + backZ * d))) {
				return (float) Math.clamp((0.95 - d) / 0.45, 0.0, 1.0);
			}
		}
		return 0.0f;
	}

	private static int mapLocalActionToBodyKind(WeaponClientState.WeaponActionAnim a) {
		if (a == null) {
			return Sector0Messages.BODY_ACTION_NONE;
		}
		return switch (a) {
			case PUT_AWAY -> Sector0Messages.BODY_ACTION_HOLSTER;
			case EQUIP -> Sector0Messages.BODY_ACTION_DRAW;
			case DRAW_FIRST -> Sector0Messages.BODY_ACTION_DRAW_FIRST;
			case RELOAD_TACTICAL -> Sector0Messages.BODY_ACTION_RELOAD_TAC;
			case RELOAD_DRY -> Sector0Messages.BODY_ACTION_RELOAD_DRY;
			case MAG_CHECK -> Sector0Messages.BODY_ACTION_MAG_CHECK;
			case INSPECT, INSPECT_EMPTY -> Sector0Messages.BODY_ACTION_INSPECT;
			case MELEE_BASH -> Sector0Messages.BODY_ACTION_MELEE_BASH;
			case FIRE_MODE_SWITCH -> Sector0Messages.BODY_ACTION_FIRE_MODE;
			case TACTICAL_TOGGLE -> Sector0Messages.BODY_ACTION_TAC_TOGGLE;
			default -> Sector0Messages.BODY_ACTION_NONE;
		};
	}

	/**
	 * Resets the shared {@link PlayerModel} pose completely and syncs every {@link ModelPart}'s exact
	 * pivot position and ZYX orientation from the solved 11-bone pelvis-relative FK matrices so goggles,
	 * dressings, blood stains, radios, grenades, and UAVs stay physically glued to the articulated body.
	 */
	private static void syncPlayerModelFromSkeleton(PlayerModel m, ArticulatedSkeleton11 skel) {
		m.root().resetPose();
		Matrix4f invPelvis = new Matrix4f(skel.pelvisM()).invert();
		Matrix4f torsoRel = new Matrix4f(invPelvis).mul(skel.torsoM());
		Matrix4f headRel = new Matrix4f(invPelvis).mul(skel.headM());
		Matrix4f rArmRel = new Matrix4f(invPelvis).mul(skel.rArmUM());
		Matrix4f lArmRel = new Matrix4f(invPelvis).mul(skel.lArmUM());
		Matrix4f rLegRel = new Matrix4f(invPelvis).mul(skel.rLegUM());
		Matrix4f lLegRel = new Matrix4f(invPelvis).mul(skel.lLegUM());

		// PlayerModel body & head pivot at the neck (top of torsoM = (0, TORSO_H_M, 0))!
		syncPartFromPelvisRelative(m.body, torsoRel, 0.0f, TORSO_H_M, 0.0f);
		syncPartFromPelvisRelative(m.head, headRel, 0.0f, 0.0f, 0.0f);
		syncPartFromPelvisRelative(m.rightArm, rArmRel, 0.0f, 0.0f, 0.0f);
		syncPartFromPelvisRelative(m.leftArm, lArmRel, 0.0f, 0.0f, 0.0f);
		syncPartFromPelvisRelative(m.rightLeg, rLegRel, 0.0f, 0.0f, 0.0f);
		syncPartFromPelvisRelative(m.leftLeg, lLegRel, 0.0f, 0.0f, 0.0f);
	}

	private static void syncPartFromPelvisRelative(ModelPart part, Matrix4f relMat, float localOffX, float localOffY, float localOffZ) {
		Vector3f p = relMat.transformPosition(localOffX, localOffY, localOffZ, new Vector3f());
		part.x = -p.x * 16.0f;
		part.y = (1.501f - PELVIS_Y_M - p.y) * 16.0f;
		part.z = p.z * 16.0f;
		// Conjugate 3x3 rotation by S = diag(-1, -1, +1) (proper orthogonal, det = +1) to convert into PlayerModel space.
		Matrix3f r = new Matrix3f(relMat);
		Matrix3f pmRot = new Matrix3f(
			r.m00, r.m01, -r.m02,
			r.m10, r.m11, -r.m12,
			-r.m20, -r.m21, r.m22
		);
		Vector3f euler = new Quaternionf().setFromUnnormalized(pmRot).normalize().getEulerAnglesZYX(new Vector3f());
		part.xRot = Float.isFinite(euler.x) ? euler.x : 0.0f;
		part.yRot = Float.isFinite(euler.y) ? euler.y : 0.0f;
		part.zRot = Float.isFinite(euler.z) ? euler.z : 0.0f;
	}

	private static boolean isEntityDowned(int entityId, int localId, ClientWorldState ws) {
		if (entityId == localId) {
			if (ws.localDetailedMedical().map(d -> d.lifeState() == LifeStateKind.DOWNED).orElse(false)) {
				return true;
			}
		}
		return ws.localMedical(entityId).map(m -> m.lifeState() == LifeStateKind.DOWNED).orElse(false);
	}

	private static Matrix4f applyBone(Matrix4f parent, float px, float py, float pz, BonePose b) {
		return new Matrix4f(parent)
			.translate(px + b.posX(), py + b.posY(), pz + b.posZ())
			.rotateY((float) Math.toRadians(-b.rotYDeg()))
			.rotateX((float) Math.toRadians(-b.rotXDeg()))
			.rotateZ((float) Math.toRadians(b.rotZDeg()));
	}

	private static void emitBox(
		VertexConsumer vc, Matrix4f basePose, Matrix3f baseNorm, Matrix4f boneMat,
		float x0, float x1, float y0, float y1, float z0, float z1,
		int u0, int v0, int bw, int bd, int bh, float tw, float th, int argb, int light
	) {
		Matrix4f wm = new Matrix4f(basePose).mul(boneMat);
		Matrix3f nm = new Matrix3f(baseNorm).mul(new Matrix3f(boneMat));
		FirstPersonArmRenderer.emitFullSkinBox(vc, wm, nm, x0, x1, y0, y1, z0, z1, u0, v0, bw, bd, bh, tw, th, argb, light);
	}

	private static void emitPartialBox(
		VertexConsumer vc, Matrix4f basePose, Matrix3f baseNorm, Matrix4f boneMat,
		float x0, float x1, float y0, float y1, float z0, float z1,
		int u0, int v0, int bw, int bd, int sideVOff, int sliceH, boolean omitTopCap,
		float tw, float th, int argb, int light
	) {
		Matrix4f wm = new Matrix4f(basePose).mul(boneMat);
		Matrix3f nm = new Matrix3f(baseNorm).mul(new Matrix3f(boneMat));
		FirstPersonArmRenderer.emitPartialSkinBox(
			vc, wm, nm, x0, x1, y0, y1, z0, z1, u0, v0, bw, bd, sideVOff, sliceH, omitTopCap, tw, th, argb, light
		);
	}

	private static int computePoseTransitionKey(
		PoseInput in,
		int gearActionKind,
		boolean backpackOpen,
		HeldItemPoseLibrary.Context held
	) {
		int h = 17;
		int stanceBits = (in.holdingFirearm() ? 1 : 0)
			| (in.adsActive() ? 2 : 0)
			| (in.sprinting() ? 4 : 0)
			| (in.tacSprinting() ? 8 : 0)
			| (in.crouching() ? 16 : 0)
			| (in.prone() ? 32 : 0)
			| (in.crawling() ? 64 : 0)
			| (in.rolling() ? 128 : 0)
			| (in.rollProne() ? 256 : 0)
			| (in.airborne() ? 512 : 0)
			| (in.downed() ? 1024 : 0)
			| (backpackOpen ? 2048 : 0)
			| (in.holdingPistol() ? 4096 : 0);
		h = h * 31 + stanceBits;
		h = h * 31 + in.actionKind();
		h = h * 31 + gearActionKind;
		if (held != null) {
			h = h * 31 + held.medicalAnimKind();
			h = h * 31 + held.medicalPhaseTag();
			if (held.medicalAnimItemId() != null) h = h * 31 + held.medicalAnimItemId().hashCode();
			int gFlags = (held.grenadePinPulled() ? 1 : 0)
				| (held.grenadeSpoonPopped() ? 2 : 0)
				| (held.grenadeUnderhand() ? 4 : 0)
				| (held.grenadePinProgress01() >= 0.96f ? 8 : 0)
				| (held.radioTxActive() ? 16 : 0)
				| (held.gogglesLowered() ? 32 : 0);
			h = h * 31 + gFlags;
			if (held.rightItemId() != null) h = h * 31 + held.rightItemId().hashCode();
			if (held.leftItemId() != null) h = h * 31 + held.leftItemId().hashCode();
		}
		return h;
	}

	private static void emitShoulderSocket(
		VertexConsumer vc, Matrix4f basePose, Matrix3f baseNorm, Matrix4f torsoM, Matrix4f armUpperM,
		float torsoHalfW, float torsoHalfD, float torsoTopH,
		float armHalfW, float armHalfD, boolean rightArm,
		int u0, int v0, int bw, int bd, float tw, float th, int argb, int light
	) {
		// 2-bone skinned shoulder bridge: inner ring anchored permanently INSIDE torsoM (zero poke-out on any rotY/rotX/rotZ!),
		// outer ring welded strictly inside armUpperM medial face (zero gap in 1P and 3P, invisible at rest!).
		float side = rightArm ? 1.0f : -1.0f;
		float tx = side * Math.max(1.5f * PX, torsoHalfW - 1.15f * PX);
		float tyHi = Math.min(TORSO_H_M - 0.5f * PX, torsoTopH - 0.25f * PX);
		float tyLo = Math.max(4.5f * PX, tyHi - 3.2f * PX);
		float tz = Math.max(0.6f * PX, torsoHalfD - 0.45f * PX);

		// Build armRing in torsoM orientation translated to armUpperM shoulder pivot so IK arm roll NEVER twists
		// the shoulder socket bridge 90-180 deg into a folded bowtie across the upper chest!
		if (Math.abs(torsoM.determinant()) <= 1e-6f) {
			return;
		}
		Vector3f shoulderWorld = armUpperM.getTranslation(new Vector3f());
		Matrix4f invTorso = new Matrix4f(torsoM).invert();
		Vector3f shoulderInTorso = invTorso.transformPosition(shoulderWorld, new Vector3f());
		if (!shoulderInTorso.isFinite()) {
			return;
		}
		float armOriginX = shoulderInTorso.x;
		float armOriginY = shoulderInTorso.y;
		float armOriginZ = shoulderInTorso.z;
		float axT = armOriginX - side * Math.max(0.5f * PX, armHalfW - SOCKET_INSET_M * 1.6f);
		float ayHiT = Math.min(tyHi, armOriginY + 1.5f * PX);
		float ayLoT = armOriginY - 1.6f * PX;
		float az = Math.max(0.6f * PX, Math.min(armHalfD - SOCKET_INSET_M * 1.6f, torsoHalfD - SOCKET_INSET_M * 1.6f));

		// Ring ordering around medial-to-lateral bridge axis (+X right / -X left) preserves outward quad normals on both sides
		Vector3f[] torsoRing = rightArm
			? new Vector3f[] {new Vector3f(tx, tyHi, -tz), new Vector3f(tx, tyHi, tz), new Vector3f(tx, tyLo, tz), new Vector3f(tx, tyLo, -tz)}
			: new Vector3f[] {new Vector3f(tx, tyHi, tz), new Vector3f(tx, tyHi, -tz), new Vector3f(tx, tyLo, -tz), new Vector3f(tx, tyLo, tz)};
		Vector3f[] armRing = rightArm
			? new Vector3f[] {new Vector3f(axT, ayHiT, armOriginZ - az), new Vector3f(axT, ayHiT, armOriginZ + az), new Vector3f(axT, ayLoT, armOriginZ + az), new Vector3f(axT, ayLoT, armOriginZ - az)}
			: new Vector3f[] {new Vector3f(axT, ayHiT, armOriginZ + az), new Vector3f(axT, ayHiT, armOriginZ - az), new Vector3f(axT, ayLoT, armOriginZ - az), new Vector3f(axT, ayLoT, armOriginZ + az)};
		float uMin = (u0 + bd) / tw;
		float uMax = (u0 + bd + bw) / tw;
		float vMin = (v0 + bd) / th;
		float vMax = (v0 + bd + 2.0f) / th;
		FirstPersonArmRenderer.emitSkinnedSocketBridge(vc, basePose, baseNorm, torsoM, torsoM, torsoRing, armRing, uMin, vMin, uMax, vMax, argb, light);
	}

	private static void emitHipSocket(
		VertexConsumer vc, Matrix4f basePose, Matrix3f baseNorm, Matrix4f pelvisM, Matrix4f legUpperM,
		boolean rightLeg, float torsoHalfD, float legHalfW, float legHalfD,
		int u0, int v0, int bw, int bd, float tw, float th, int argb, int light
	) {
		// 2-bone skinned hip socket: top ring permanently anchored inside pelvisM, bottom ring inside legUpperM top.
		// Impossible to poke through belly/back at 45..90 deg flexion or in 1P!
		float side = rightLeg ? 1.0f : -1.0f;
		float hipCx = side * 2.0f * PX;
		float pxHalf = Math.max(0.6f * PX, legHalfW - 0.35f * PX);
		float pzHalf = Math.max(0.6f * PX, torsoHalfD - 0.45f * PX);
		float pyTop = 1.35f * PX;

		float lx = Math.max(0.6f * PX, legHalfW - SOCKET_INSET_M * 1.6f);
		float lz = Math.max(0.6f * PX, Math.min(legHalfD, torsoHalfD) - SOCKET_INSET_M * 1.6f);
		Vector3f[] pelRing = {
			new Vector3f(hipCx - pxHalf, pyTop, -pzHalf), new Vector3f(hipCx + pxHalf, pyTop, -pzHalf),
			new Vector3f(hipCx + pxHalf, pyTop, pzHalf), new Vector3f(hipCx - pxHalf, pyTop, pzHalf)
		};
		Vector3f[] legRing = {
			new Vector3f(-lx, -0.15f * PX, -lz), new Vector3f(lx, -0.15f * PX, -lz),
			new Vector3f(lx, -0.15f * PX, lz), new Vector3f(-lx, -0.15f * PX, lz)
		};
		float uMin = (u0 + bd) / tw;
		float uMax = (u0 + bd + bw) / tw;
		float vMin = (v0 + bd) / th;
		float vMax = (v0 + bd + 2.0f) / th;
		FirstPersonArmRenderer.emitSkinnedSocketBridge(vc, basePose, baseNorm, pelvisM, legUpperM, pelRing, legRing, uMin, vMin, uMax, vMax, argb, light);
	}

	private static void emitNeckCollarSocket(
		VertexConsumer vc, Matrix4f basePose, Matrix3f baseNorm, Matrix4f torsoM, Matrix4f headM,
		float torsoHalfD, float tw, float th, int argb, int light
	) {
		// 2-bone skinned neck collar (corner radius sqrt(1.45^2+1.15^2) = 1.85 px < 2.0 px): zero chest/back poke-out at +-75 deg yaw!
		float nx = 1.45f * PX;
		float nz = Math.min(1.15f * PX, torsoHalfD - 0.45f * PX);
		Vector3f[] headRing = {
			new Vector3f(-nx, 0.15f * PX, -nz), new Vector3f(nx, 0.15f * PX, -nz),
			new Vector3f(nx, 0.15f * PX, nz), new Vector3f(-nx, 0.15f * PX, nz)
		};
		Vector3f[] torsoRing = {
			new Vector3f(-nx, TORSO_H_M - 0.85f * PX, -nz), new Vector3f(nx, TORSO_H_M - 0.85f * PX, -nz),
			new Vector3f(nx, TORSO_H_M - 0.85f * PX, nz), new Vector3f(-nx, TORSO_H_M - 0.85f * PX, nz)
		};
		FirstPersonArmRenderer.emitSkinnedSocketBridge(vc, basePose, baseNorm, headM, torsoM, headRing, torsoRing, 18.0f / tw, 2.0f / th, 22.0f / tw, 6.0f / th, argb, light);
	}

	private static void emitSeg(
		VertexConsumer vc, Matrix4f basePose, Matrix3f baseNorm, Matrix4f boneMat,
		float x0, float x1, float y0, float y1, float z0, float z1,
		int u0, int v0, int bw, int bd, int sh, boolean lower, float tw, float th, int argb, int light
	) {
		Matrix4f wm = new Matrix4f(basePose).mul(boneMat);
		Matrix3f nm = new Matrix3f(baseNorm).mul(new Matrix3f(boneMat));
		FirstPersonArmRenderer.emitSkinSegmentBox(vc, wm, nm, x0, x1, y0, y1, z0, z1, u0, v0, bw, bd, sh, lower, tw, th, argb, light);
	}
}
