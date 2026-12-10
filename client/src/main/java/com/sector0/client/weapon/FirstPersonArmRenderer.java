package com.sector0.client.weapon;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.state.AvatarRenderState;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.player.PlayerModelType;
import org.joml.Matrix3f;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * 2-segment 1P player arm renderer ({@code upper_arm} + {@code forearm}) with exact Minecraft
 * {@code 64x64} Classic (4px) / Slim (3px) skin + 2nd sleeve layer UVs, sealed elbow/wrist end-caps,
 * and analytic 2-bone IK aligning wrists onto pistol grip, handguard, foregrips, or magazines.
 */
public final class FirstPersonArmRenderer {
	private static final float TEX_SIZE = 64.0f;
	private static final float PX_M = 1.0f / 16.0f;
	public static final float DEFAULT_UPPER_LEN_M = 6.0f * PX_M * 0.72f;
	public static final float DEFAULT_LOWER_LEN_M = 6.0f * PX_M * 0.72f;

	private FirstPersonArmRenderer() {
	}

	public record TwoBoneArmPose(Vector3f elbow, Vector3f wrist) {
	}

	/**
	 * Analytic law-of-cosines 2-bone IK solver preserving exact {@code upperLenM} and {@code lowerLenM}
	 * segment lengths with natural elbow bend toward {@code poleHint}.
	 */
	public static TwoBoneArmPose solveTwoBoneArmIk(
		Vector3f shoulder,
		Vector3f targetWrist,
		Vector3f poleHint,
		float upperLenM,
		float lowerLenM
	) {
		Vector3f s = safeVec(shoulder, 0.0f, 0.0f, 0.0f);
		Vector3f t = safeVec(targetWrist, s.x, s.y, s.z - 0.3f);
		float l1 = Float.isFinite(upperLenM) && upperLenM > 1e-3f ? upperLenM : DEFAULT_UPPER_LEN_M;
		float l2 = Float.isFinite(lowerLenM) && lowerLenM > 1e-3f ? lowerLenM : DEFAULT_LOWER_LEN_M;

		Vector3f toTarget = new Vector3f(t).sub(s);
		float rawDist = toTarget.length();
		Vector3f dir = rawDist > 1e-5f ? new Vector3f(toTarget).div(rawDist) : new Vector3f(0.0f, 0.0f, -1.0f);

		float minReach = Math.abs(l1 - l2) + 1e-3f;
		float maxReach = (l1 + l2) - 1e-3f;
		float d = Math.clamp(rawDist, minReach, maxReach);
		Vector3f solvedWrist = new Vector3f(s).fma(d, dir);

		float cosAngle = Math.clamp((l1 * l1 + d * d - l2 * l2) / (2.0f * l1 * d), -1.0f, 1.0f);
		float along = l1 * cosAngle;
		float perp = l1 * (float) Math.sqrt(Math.max(0.0f, 1.0f - cosAngle * cosAngle));

		Vector3f pole = safeVec(poleHint, 0.0f, -1.0f, 0.0f);
		float poleDot = pole.dot(dir);
		Vector3f bendDir = new Vector3f(pole).fma(-poleDot, dir);
		if (bendDir.lengthSquared() < 1e-6f) {
			Vector3f fallback = Math.abs(dir.y) > 0.9f ? new Vector3f(1.0f, 0.0f, 0.0f) : new Vector3f(0.0f, -1.0f, 0.0f);
			bendDir.set(fallback).fma(-fallback.dot(dir), dir);
		}
		if (bendDir.lengthSquared() > 1e-8f) {
			bendDir.normalize();
		} else {
			bendDir.set(0.0f, -1.0f, 0.0f);
		}

		Vector3f elbow = new Vector3f(s).fma(along, dir).fma(perp, bendDir);
		return new TwoBoneArmPose(elbow, solvedWrist);
	}

	/**
	 * Submits both 2-segment 1P player arms ({@code upper_arm} + {@code forearm} + optional 2nd sleeve layer)
	 * in rifle-local view space using the live player skin ({@code Classic} 4px or {@code Slim} 3px).
	 */
	public static void submitFirstPersonTwoSegmentArms(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		Vector3f rightShoulderM,
		Vector3f rightWristM,
		Vector3f leftShoulderM,
		Vector3f leftWristM,
		float adsT,
		boolean hasVerticalGrip
	) {
		submitFirstPersonTwoSegmentArms(
			poseStack, collector, avatarState, skinTex, packedLight,
			rightShoulderM, rightWristM, leftShoulderM, leftWristM,
			adsT, hasVerticalGrip, 0.0f, 0.0f
		);
	}

	public static void submitFirstPersonTwoSegmentArms(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		Vector3f rightShoulderM,
		Vector3f rightWristM,
		Vector3f leftShoulderM,
		Vector3f leftWristM,
		float adsT,
		boolean hasVerticalGrip,
		float rightTwistDeltaDeg,
		float leftTwistDeltaDeg
	) {
		float defaultScale = 0.54f - 0.04f * Math.clamp(adsT, 0.0f, 1.0f);
		submitFirstPersonTwoSegmentArms(
			poseStack, collector, avatarState, skinTex, packedLight,
			rightShoulderM, rightWristM, leftShoulderM, leftWristM,
			adsT, hasVerticalGrip, rightTwistDeltaDeg, leftTwistDeltaDeg, defaultScale
		);
	}

	public static void submitFirstPersonTwoSegmentArms(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		Vector3f rightShoulderM,
		Vector3f rightWristM,
		Vector3f leftShoulderM,
		Vector3f leftWristM,
		float adsT,
		boolean hasVerticalGrip,
		float rightTwistDeltaDeg,
		float leftTwistDeltaDeg,
		float armThicknessScale
	) {
		submitFirstPersonTwoSegmentArms(
			poseStack, collector, avatarState, skinTex, packedLight,
			rightShoulderM, rightWristM, leftShoulderM, leftWristM,
			adsT, hasVerticalGrip, rightTwistDeltaDeg, leftTwistDeltaDeg,
			armThicknessScale, null, null
		);
	}

	public static void submitFirstPersonTwoSegmentArms(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		Vector3f rightShoulderM,
		Vector3f rightWristM,
		Vector3f leftShoulderM,
		Vector3f leftWristM,
		float adsT,
		boolean hasVerticalGrip,
		float rightTwistDeltaDeg,
		float leftTwistDeltaDeg,
		float armThicknessScale,
		Vector3f rightPoleHintM,
		Vector3f leftPoleHintM
	) {
		if (skinTex == null || avatarState == null || avatarState.isInvisible
			|| rightShoulderM == null || rightWristM == null || leftShoulderM == null || leftWristM == null
			|| !rightShoulderM.isFinite() || !rightWristM.isFinite() || !leftShoulderM.isFinite() || !leftWristM.isFinite()) {
			return;
		}
		boolean slim = avatarState.skin != null && avatarState.skin.model() == PlayerModelType.SLIM;
		int boxW = slim ? 3 : 4;
		int boxD = 4;
		float scale = Float.isFinite(armThicknessScale)
			? Math.clamp(armThicknessScale, 0.38f, 1.05f)
			: (0.54f - 0.04f * Math.clamp(adsT, 0.0f, 1.0f));
		float upperLen = 6.0f * PX_M * scale;
		float lowerLen = 6.0f * PX_M * scale;

		// Prefer caller-supplied camera-space downward-outward poles transformed into weapon space
		// so sprint/cant rifle rotations never invert elbows upward into the torso!
		Vector3f rPole = (rightPoleHintM != null && rightPoleHintM.isFinite() && rightPoleHintM.lengthSquared() > 1e-4f)
			? new Vector3f(rightPoleHintM).normalize()
			: new Vector3f(0.45f, -0.82f, 0.25f);
		Vector3f lPole = (leftPoleHintM != null && leftPoleHintM.isFinite() && leftPoleHintM.lengthSquared() > 1e-4f)
			? new Vector3f(leftPoleHintM).normalize()
			: new Vector3f(hasVerticalGrip ? -0.25f : -0.45f, -0.85f, 0.22f);

		float rDist = rightShoulderM.distance(rightWristM);
		float rSegLen = Math.max(upperLen, rDist * 0.54f);
		TwoBoneArmPose rightPose = solveTwoBoneArmIk(rightShoulderM, rightWristM, rPole, rSegLen, rSegLen);

		float lDist = leftShoulderM.distance(leftWristM);
		float lSegLen = Math.max(lowerLen, lDist * 0.54f);
		TwoBoneArmPose leftPose = solveTwoBoneArmIk(leftShoulderM, leftWristM, lPole, lSegLen, lSegLen);

		float halfW = (boxW * 0.5f) * PX_M * scale;
		float halfD = (boxD * 0.5f) * PX_M * scale;
		float sleeveInflate = 0.28f * PX_M * scale;
		boolean showRightSleeve = avatarState.showRightSleeve;
		boolean showLeftSleeve = avatarState.showLeftSleeve;
		float rTwist = -16.0f + (Float.isFinite(rightTwistDeltaDeg) ? Math.clamp(rightTwistDeltaDeg, -45.0f, 45.0f) : 0.0f);
		float lTwist = (hasVerticalGrip ? 8.0f : 22.0f) + (Float.isFinite(leftTwistDeltaDeg) ? Math.clamp(leftTwistDeltaDeg, -45.0f, 45.0f) : 0.0f);

		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(skinTex),
			(pose, vc) -> {
				Matrix4f basePose = pose.pose();
				Matrix3f baseNorm = pose.normal();

				// Right Upper Arm & Forearm — seamless 3-ring skinned elbow (skin base u=40,v=16; sleeve u=40,v=32)
				float rUpperLen = rightShoulderM.distance(rightPose.elbow());
				float rLowerLen = rightPose.elbow().distance(rightPose.wrist());
				Matrix4f rUpperM = buildAlignedSegmentMatrix(rightShoulderM, rightPose.elbow(), -14.0f);
				Matrix4f rLowerM = buildAlignedSegmentMatrix(rightPose.elbow(), rightPose.wrist(), rTwist);
				emitConnectedLimb(
					vc, basePose, baseNorm, rUpperM, rLowerM, rUpperLen,
					-halfW, halfW, 0.0f, -rLowerLen, -halfD, halfD,
					40, 16, boxW, boxD, 6, TEX_SIZE, TEX_SIZE, 0xFFFFFFFF, packedLight
				);
				if (showRightSleeve) {
					emitConnectedLimb(
						vc, basePose, baseNorm, rUpperM, rLowerM, rUpperLen,
						-halfW - sleeveInflate, halfW + sleeveInflate, sleeveInflate, -rLowerLen - sleeveInflate, -halfD - sleeveInflate, halfD + sleeveInflate,
						40, 32, boxW, boxD, 6, TEX_SIZE, TEX_SIZE, 0xFFFFFFFF, packedLight
					);
				}

				// Left Upper Arm & Forearm — seamless 3-ring skinned elbow (skin base u=32,v=48; sleeve u=48,v=48)
				float lUpperLen = leftShoulderM.distance(leftPose.elbow());
				float lLowerLen = leftPose.elbow().distance(leftPose.wrist());
				Matrix4f lUpperM = buildAlignedSegmentMatrix(leftShoulderM, leftPose.elbow(), 12.0f);
				Matrix4f lLowerM = buildAlignedSegmentMatrix(leftPose.elbow(), leftPose.wrist(), lTwist);
				emitConnectedLimb(
					vc, basePose, baseNorm, lUpperM, lLowerM, lUpperLen,
					-halfW, halfW, 0.0f, -lLowerLen, -halfD, halfD,
					32, 48, boxW, boxD, 6, TEX_SIZE, TEX_SIZE, 0xFFFFFFFF, packedLight
				);
				if (showLeftSleeve) {
					emitConnectedLimb(
						vc, basePose, baseNorm, lUpperM, lLowerM, lUpperLen,
						-halfW - sleeveInflate, halfW + sleeveInflate, sleeveInflate, -lLowerLen - sleeveInflate, -halfD - sleeveInflate, halfD + sleeveInflate,
						48, 48, boxW, boxD, 6, TEX_SIZE, TEX_SIZE, 0xFFFFFFFF, packedLight
					);
				}
			}
		);
	}

	/**
	 * Submits a single 2-segment 1P player arm ({@code upper_arm} + {@code forearm} + optional 2nd sleeve layer)
	 * solved via analytic 2-bone elbow IK so ALL Sector-0 held items (medical, provisions, radios, grenades,
	 * UAVs/controllers, standalone weapon props, gear) share the exact same crisp articulated arms as firearms.
	 */
	public static void submitFirstPersonSingleTwoSegmentArm(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		Vector3f shoulderM,
		Vector3f wristM,
		float twistDeg,
		float armScale,
		boolean rightArm
	) {
		float sideSign = rightArm ? 1.0f : -1.0f;
		submitFirstPersonSingleTwoSegmentArm(
			poseStack, collector, avatarState, skinTex, packedLight,
			shoulderM, wristM, new Vector3f(sideSign * 0.48f, -0.84f, 0.22f),
			twistDeg, armScale, 0.535f, rightArm
		);
	}

	public static void submitFirstPersonSingleTwoSegmentArm(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		Vector3f shoulderM,
		Vector3f wristM,
		Vector3f poleHint,
		float twistDeg,
		float armScale,
		float slackMul,
		boolean rightArm
	) {
		if (skinTex == null || avatarState == null || avatarState.isInvisible
			|| shoulderM == null || wristM == null) {
			return;
		}
		boolean slim = avatarState.skin != null && avatarState.skin.model() == PlayerModelType.SLIM;
		int boxW = slim ? 3 : 4;
		int boxD = 4;
		float scale = Float.isFinite(armScale) ? Math.clamp(armScale, 0.40f, 0.78f) : 0.56f;
		float baseSegLen = 6.0f * PX_M * scale;
		float dist = shoulderM.distance(wristM);
		if (!Float.isFinite(dist) || dist < 1e-4f) {
			return;
		}
		float safeSlack = Float.isFinite(slackMul) ? Math.clamp(slackMul, 0.502f, 0.62f) : 0.535f;
		float segLen = Math.max(baseSegLen, dist * safeSlack);
		float sideSign = rightArm ? 1.0f : -1.0f;
		Vector3f pole = poleHint != null ? poleHint : new Vector3f(sideSign * 0.48f, -0.84f, 0.22f);
		TwoBoneArmPose armPose = solveTwoBoneArmIk(shoulderM, wristM, pole, segLen, segLen);

		float halfW = (boxW * 0.5f) * PX_M * scale;
		float halfD = (boxD * 0.5f) * PX_M * scale;
		float sleeveInflate = 0.28f * PX_M * scale;
		boolean showSleeve = rightArm ? avatarState.showRightSleeve : avatarState.showLeftSleeve;
		float upperTwist = rightArm ? -12.0f : 12.0f;
		float lowerTwist = Float.isFinite(twistDeg) ? Math.clamp(twistDeg, -75.0f, 75.0f) : 0.0f;
		int baseU = rightArm ? 40 : 32;
		int baseV = rightArm ? 16 : 48;
		int sleeveU = rightArm ? 40 : 48;
		int sleeveV = rightArm ? 32 : 48;

		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(skinTex),
			(pose, vc) -> {
				Matrix4f basePose = pose.pose();
				Matrix3f baseNorm = pose.normal();
				float uLen = shoulderM.distance(armPose.elbow());
				float lLen = armPose.elbow().distance(armPose.wrist());
				Matrix4f upperM = buildAlignedSegmentMatrix(shoulderM, armPose.elbow(), upperTwist);
				Matrix4f lowerM = buildAlignedSegmentMatrix(armPose.elbow(), armPose.wrist(), lowerTwist);
				emitConnectedLimb(
					vc, basePose, baseNorm, upperM, lowerM, uLen,
					-halfW, halfW, 0.0f, -lLen, -halfD, halfD,
					baseU, baseV, boxW, boxD, 6, TEX_SIZE, TEX_SIZE, 0xFFFFFFFF, packedLight
				);
				if (showSleeve) {
					emitConnectedLimb(
						vc, basePose, baseNorm, upperM, lowerM, uLen,
						-halfW - sleeveInflate, halfW + sleeveInflate, sleeveInflate, -lLen - sleeveInflate, -halfD - sleeveInflate, halfD + sleeveInflate,
						sleeveU, sleeveV, boxW, boxD, 6, TEX_SIZE, TEX_SIZE, 0xFFFFFFFF, packedLight
					);
				}
			}
		);
	}

	private static Matrix4f buildAlignedSegmentMatrix(Vector3f startM, Vector3f endM, float twistDeg) {
		Vector3f axisDown = new Vector3f(endM).sub(startM);
		float len = axisDown.length();
		if (!Float.isFinite(len) || len < 1e-4f) {
			return new Matrix4f().translation(startM);
		}
		Vector3f localUp = new Vector3f(axisDown).div(-len);
		Vector3f ref = Math.abs(localUp.y) > 0.96f ? new Vector3f(0.0f, 0.0f, -1.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f localRight = new Vector3f(ref).cross(localUp);
		if (localRight.lengthSquared() < 1e-6f) {
			localRight.set(1.0f, 0.0f, 0.0f);
		} else {
			localRight.normalize();
		}
		Vector3f localBack = new Vector3f(localRight).cross(localUp).normalize();
		Quaternionf rot = new Quaternionf().setFromNormalized(new Matrix3f(localRight, localUp, localBack));
		rot.rotateY((float) Math.toRadians(twistDeg));
		return new Matrix4f().translation(startM).rotate(rot);
	}

	/**
	 * Continuous 3-ring skinned limb emitter sharing a half-angle bisector ring at the elbow/knee joint
	 * with clamped {@code <= 1.18x} outer-bend volume preservation. Produces pixel-identical vanilla Minecraft
	 * limb geometry and UVs at rest ({@code 0 deg} bend) while eliminating all rigid-box joint cracks in motion.
	 */
	public static void emitConnectedLimb(
		VertexConsumer vc,
		Matrix4f basePose,
		Matrix3f baseNorm,
		Matrix4f upperM,
		Matrix4f lowerM,
		float upperSegLenM,
		float x0, float x1,
		float topY, float botY,
		float z0, float z1,
		int u0, int v0,
		int boxW, int boxD, int segH,
		float texW, float texH,
		int tintArgb,
		int packedLight
	) {
		Quaternionf qU = extractNormalizedRotation(upperM);
		Quaternionf qL = extractNormalizedRotation(lowerM);
		if (qU.dot(qL) < 0.0f) {
			qL.set(-qL.x, -qL.y, -qL.z, -qL.w);
		}
		Quaternionf qMid = new Quaternionf(qU).slerp(qL, 0.5f).normalize();
		Vector3f jointUpper = upperM.transformPosition(0.0f, -upperSegLenM, 0.0f, new Vector3f());
		Vector3f jointLower = lowerM.transformPosition(0.0f, 0.0f, 0.0f, new Vector3f());
		Vector3f jointPos = jointUpper.lerp(jointLower, 0.5f);
		Matrix4f midM = new Matrix4f().translation(jointPos).rotate(qMid);

		Vector3f upperUp = qU.transform(new Vector3f(0.0f, 1.0f, 0.0f));
		Vector3f lowerDown = qL.transform(new Vector3f(0.0f, -1.0f, 0.0f));
		float cosBend = Math.clamp(-upperUp.dot(lowerDown), -1.0f, 1.0f);
		float cosHalf = (float) Math.sqrt(Math.max(0.25f, (1.0f + cosBend) * 0.5f));
		float outerStretch = Math.min(1.16f, 1.0f / cosHalf);
		// Gently tuck the inner crease ring on sharp (> 65 deg) bends so upper/lower inner faces never cross & Z-fight,
		// while remaining strictly 1.000 (pixel-identical vanilla cube) at rest (0 deg bend).
		float bendDeg = (float) Math.toDegrees(Math.acos(cosBend));
		float innerU = Math.clamp((bendDeg - 60.0f) / 65.0f, 0.0f, 1.0f);
		float innerShrink = 1.0f - 0.36f * (innerU * innerU * (3.0f - 2.0f * innerU));
		Vector3f innerLocal = new Quaternionf(qMid).conjugate().transform(new Vector3f(upperUp).add(lowerDown));
		float backOuterW = Math.clamp(-innerLocal.z, 0.0f, 1.0f);
		float frontOuterW = Math.clamp(innerLocal.z, 0.0f, 1.0f);
		float midZ0 = z0 * (frontOuterW > 0.05f
			? (1.0f + (outerStretch - 1.0f) * frontOuterW)
			: (1.0f - (1.0f - innerShrink) * backOuterW));
		float midZ1 = z1 * (backOuterW > 0.05f
			? (1.0f + (outerStretch - 1.0f) * backOuterW)
			: (1.0f - (1.0f - innerShrink) * frontOuterW));

		// Rings ordered [0=FL(x0,z0), 1=FR(x1,z0), 2=BR(x1,z1), 3=BL(x0,z1)] in entity-local space
		Vector3f[] r0 = transformRing(upperM, x0, x1, topY, z0, z1);
		Vector3f[] r1 = transformRing(midM, x0, x1, 0.0f, midZ0, midZ1);
		Vector3f[] r2 = transformRing(lowerM, x0, x1, botY, z0, z1);

		float vTop = (v0 + boxD) / texH;
		float vMid = (v0 + boxD + segH) / texH;
		float vBot = (v0 + boxD + segH * 2) / texH;
		emitRingBand(vc, basePose, baseNorm, r0, r1, u0, boxW, boxD, vTop, vMid, texW, tintArgb, packedLight);
		emitRingBand(vc, basePose, baseNorm, r1, r2, u0, boxW, boxD, vMid, vBot, texW, tintArgb, packedLight);

		// Top cap (+Y on Ring 0) & Bottom cap (-Y on Ring 2)
		emitWorldQuad(
			vc, basePose, baseNorm,
			r0[3], r0[2], r0[1], r0[0],
			(u0 + boxD + boxW) / texW, v0 / texH, (u0 + boxD) / texW, (v0 + boxD) / texH,
			tintArgb, packedLight
		);
		emitWorldQuad(
			vc, basePose, baseNorm,
			r2[0], r2[1], r2[2], r2[3],
			(u0 + boxD + boxW + boxW) / texW, v0 / texH, (u0 + boxD + boxW) / texW, (v0 + boxD) / texH,
			tintArgb, packedLight
		);
	}

	/**
	 * Continuous 3-ring skinned torso/waist emitter welded to {@code pelvisM} at {@code y0},
	 * slerp-blended across the waist ring {@code yMid}, and bound to {@code torsoM} at {@code y1}.
	 * Preserves exact vanilla {@code 8x12x4} silhouette and UVs at rest while eliminating waist/hip cracks.
	 */
	public static void emitConnectedTorso(
		VertexConsumer vc,
		Matrix4f basePose,
		Matrix3f baseNorm,
		Matrix4f pelvisM,
		Matrix4f torsoM,
		float x0, float x1,
		float y0, float yMid, float y1,
		float z0, float z1,
		float topBlendWeight,
		int u0, int v0,
		int boxW, int boxD,
		int sideVOffset, int sliceH,
		boolean omitTopCap,
		float texW, float texH,
		int tintArgb,
		int packedLight
	) {
		float wTop = Math.clamp(topBlendWeight, 0.0f, 1.0f);
		boolean hasMid = yMid > y0 + 1e-4f && yMid < y1 - 1e-4f;
		Matrix4f topM = wTop >= 0.999f ? torsoM : blendRigidMatrix(pelvisM, torsoM, wTop);
		Vector3f[] rBot = transformRing(pelvisM, x0, x1, y0, z0, z1);
		Vector3f[] rTop = transformRing(topM, x0, x1, y1, z0, z1);

		float vTop = (v0 + boxD + sideVOffset) / texH;
		float vBot = (v0 + boxD + sideVOffset + sliceH) / texH;
		if (hasMid) {
			float fracFromTop = Math.clamp((y1 - yMid) / Math.max(1e-4f, y1 - y0), 0.0f, 1.0f);
			// Keep upper ribcage aligned tightly with torsoM (prevents back torso poking out of plate carriers on sprint/twist)
			// while seamlessly skinning the lower belt band onto pelvisM with zero waist crack.
			float wMid = wTop * Math.max(0.68f, 1.0f - fracFromTop);
			Matrix4f midM = blendRigidMatrix(pelvisM, torsoM, wMid);
			Vector3f[] rMid = transformRing(midM, x0, x1, yMid, z0, z1);
			float vMid = vTop + (vBot - vTop) * fracFromTop;
			emitRingBand(vc, basePose, baseNorm, rTop, rMid, u0, boxW, boxD, vTop, vMid, texW, tintArgb, packedLight);
			emitRingBand(vc, basePose, baseNorm, rMid, rBot, u0, boxW, boxD, vMid, vBot, texW, tintArgb, packedLight);
		} else {
			emitRingBand(vc, basePose, baseNorm, rTop, rBot, u0, boxW, boxD, vTop, vBot, texW, tintArgb, packedLight);
		}
		if (!omitTopCap) {
			emitWorldQuad(
				vc, basePose, baseNorm,
				rTop[3], rTop[2], rTop[1], rTop[0],
				(u0 + boxD + boxW) / texW, v0 / texH, (u0 + boxD) / texW, (v0 + boxD) / texH,
				tintArgb, packedLight
			);
		}
		emitWorldQuad(
			vc, basePose, baseNorm,
			rBot[0], rBot[1], rBot[2], rBot[3],
			(u0 + boxD + boxW + boxW) / texW, v0 / texH, (u0 + boxD + boxW) / texW, (v0 + boxD) / texH,
			tintArgb, packedLight
		);
	}

	/**
	 * Emits a 2-bone skinned socket web bridging a ring anchored strictly INSIDE {@code parentM} to a ring
	 * anchored on {@code childM}. Because the parent ring never leaves the parent torso/pelvis volume, it is
	 * geometrically impossible for the socket to poke through chest, back, or top at any rotation angle.
	 */
	public static void emitSkinnedSocketBridge(
		VertexConsumer vc,
		Matrix4f basePose,
		Matrix3f baseNorm,
		Matrix4f parentM,
		Matrix4f childM,
		Vector3f[] parentRing,
		Vector3f[] childRing,
		float uMin, float vMin, float uMax, float vMax,
		int tintArgb,
		int packedLight
	) {
		Vector3f[] a = new Vector3f[4];
		Vector3f[] b = new Vector3f[4];
		for (int i = 0; i < 4; i++) {
			a[i] = parentM.transformPosition(parentRing[i], new Vector3f());
			b[i] = childM.transformPosition(childRing[i], new Vector3f());
		}
		// 4 side walls only (omit internal end-caps to prevent coplanar z-fighting under armorCutoutNoCull)
		emitWorldQuad(vc, basePose, baseNorm, a[0], a[1], b[1], b[0], uMin, vMin, uMax, vMax, tintArgb, packedLight);
		emitWorldQuad(vc, basePose, baseNorm, a[2], a[3], b[3], b[2], uMin, vMin, uMax, vMax, tintArgb, packedLight);
		emitWorldQuad(vc, basePose, baseNorm, a[1], a[2], b[2], b[1], uMin, vMin, uMax, vMax, tintArgb, packedLight);
		emitWorldQuad(vc, basePose, baseNorm, a[3], a[0], b[0], b[3], uMin, vMin, uMax, vMax, tintArgb, packedLight);
	}

	private static Quaternionf extractNormalizedRotation(Matrix4f m) {
		Vector3f cx = new Vector3f(m.m00(), m.m01(), m.m02());
		Vector3f cy = new Vector3f(m.m10(), m.m11(), m.m12());
		Vector3f cz = new Vector3f(m.m20(), m.m21(), m.m22());
		if (cx.lengthSquared() > 1e-8f) cx.normalize(); else cx.set(1.0f, 0.0f, 0.0f);
		if (cy.lengthSquared() > 1e-8f) cy.normalize(); else cy.set(0.0f, 1.0f, 0.0f);
		cz.set(cx).cross(cy);
		if (cz.lengthSquared() > 1e-8f) cz.normalize(); else cz.set(0.0f, 0.0f, 1.0f);
		cx.set(cy).cross(cz).normalize();
		return new Quaternionf().setFromNormalized(new Matrix3f(cx, cy, cz)).normalize();
	}

	private static Matrix4f blendRigidMatrix(Matrix4f mA, Matrix4f mB, float t) {
		Quaternionf qA = extractNormalizedRotation(mA);
		Quaternionf qB = extractNormalizedRotation(mB);
		if (qA.dot(qB) < 0.0f) {
			qB.set(-qB.x, -qB.y, -qB.z, -qB.w);
		}
		Quaternionf q = new Quaternionf(qA).slerp(qB, t).normalize();
		float tx = mA.m30() + (mB.m30() - mA.m30()) * t;
		float ty = mA.m31() + (mB.m31() - mA.m31()) * t;
		float tz = mA.m32() + (mB.m32() - mA.m32()) * t;
		return new Matrix4f().translation(tx, ty, tz).rotate(q);
	}

	private static Vector3f[] transformRing(Matrix4f m, float x0, float x1, float y, float z0, float z1) {
		return new Vector3f[] {
			m.transformPosition(x0, y, z0, new Vector3f()),
			m.transformPosition(x1, y, z0, new Vector3f()),
			m.transformPosition(x1, y, z1, new Vector3f()),
			m.transformPosition(x0, y, z1, new Vector3f())
		};
	}

	private static void emitRingBand(
		VertexConsumer vc,
		Matrix4f basePose,
		Matrix3f baseNorm,
		Vector3f[] upper,
		Vector3f[] lower,
		int u0, int boxW, int boxD,
		float vTop, float vBot,
		float texW,
		int tintArgb,
		int packedLight
	) {
		// Front (-Z): FL -> FR
		emitWorldQuad(
			vc, basePose, baseNorm,
			upper[0], upper[1], lower[1], lower[0],
			(u0 + boxD + boxW) / texW, vTop, (u0 + boxD) / texW, vBot,
			tintArgb, packedLight
		);
		// Back (+Z): BR -> BL
		emitWorldQuad(
			vc, basePose, baseNorm,
			upper[2], upper[3], lower[3], lower[2],
			(u0 + boxD + boxW + boxD + boxW) / texW, vTop, (u0 + boxD + boxW + boxD) / texW, vBot,
			tintArgb, packedLight
		);
		// Right (+X): FR -> BR
		emitWorldQuad(
			vc, basePose, baseNorm,
			upper[1], upper[2], lower[2], lower[1],
			(u0 + boxD) / texW, vTop, u0 / texW, vBot,
			tintArgb, packedLight
		);
		// Left (-X): BL -> FL
		emitWorldQuad(
			vc, basePose, baseNorm,
			upper[3], upper[0], lower[0], lower[3],
			(u0 + boxD + boxW + boxD) / texW, vTop, (u0 + boxD + boxW) / texW, vBot,
			tintArgb, packedLight
		);
	}

	private static void emitWorldQuad(
		VertexConsumer vc,
		Matrix4f basePose,
		Matrix3f baseNorm,
		Vector3f p0, Vector3f p1, Vector3f p2, Vector3f p3,
		float u0, float v0, float u1, float v1,
		int tintArgb,
		int packedLight
	) {
		// Diagonal cross (p2 - p0) x (p3 - p1) yields exact outward normal even on slightly non-planar skinned quads
		float d1x = p2.x - p0.x, d1y = p2.y - p0.y, d1z = p2.z - p0.z;
		float d2x = p3.x - p1.x, d2y = p3.y - p1.y, d2z = p3.z - p1.z;
		Vector3f n = new Vector3f(
			d1y * d2z - d1z * d2y,
			d1z * d2x - d1x * d2z,
			d1x * d2y - d1y * d2x
		);
		baseNorm.transform(n);
		if (n.lengthSquared() > 1e-10f) {
			n.normalize();
		} else {
			n.set(0.0f, 1.0f, 0.0f);
		}
		Vector3f w = new Vector3f();
		basePose.transformPosition(p0, w);
		vc.addVertex(w.x, w.y, w.z, tintArgb, u0, v0, OverlayTexture.NO_OVERLAY, packedLight, n.x, n.y, n.z);
		basePose.transformPosition(p1, w);
		vc.addVertex(w.x, w.y, w.z, tintArgb, u1, v0, OverlayTexture.NO_OVERLAY, packedLight, n.x, n.y, n.z);
		basePose.transformPosition(p2, w);
		vc.addVertex(w.x, w.y, w.z, tintArgb, u1, v1, OverlayTexture.NO_OVERLAY, packedLight, n.x, n.y, n.z);
		basePose.transformPosition(p3, w);
		vc.addVertex(w.x, w.y, w.z, tintArgb, u0, v1, OverlayTexture.NO_OVERLAY, packedLight, n.x, n.y, n.z);
	}

	/**
	 * Reusable Minecraft box emitter for 64x64 player skin / armor / 2-segment limbs with sealed
	 * joint end-cap UVs so bending elbows &amp; knees NEVER show hollow seam gaps.
	 */
	public static void emitSkinSegmentBox(
		VertexConsumer vc,
		Matrix4f worldMat,
		Matrix3f normalMat,
		float x0, float x1,
		float y0, float y1,
		float z0, float z1,
		int u0, int v0,
		int boxW, int boxD, int segH,
		boolean isLowerSeg,
		float texW, float texH,
		int tintArgb,
		int packedLight
	) {
		int sideV = v0 + boxD + (isLowerSeg ? segH : 0);
		int topCapU = isLowerSeg ? (u0 + boxD) : (u0 + boxD);
		int topCapV = isLowerSeg ? (v0 + boxD + segH - Math.min(2, boxD)) : v0;
		int topCapH = isLowerSeg ? Math.min(2, boxD) : boxD;
		int botCapU = isLowerSeg ? (u0 + boxD + boxW) : (u0 + boxD);
		int botCapV = isLowerSeg ? v0 : (v0 + boxD + segH - Math.min(2, boxD));
		int botCapH = isLowerSeg ? boxD : Math.min(2, boxD);

		// Front face (-Z): x1 (+X right) -> u0+d, x0 (-X left) -> u0+d+w (matches vanilla MC pixel-for-pixel)
		emitQuad(
			vc, worldMat, normalMat,
			x0, y1, z0, x1, y1, z0, x1, y0, z0, x0, y0, z0,
			0.0f, 0.0f, -1.0f,
			(u0 + boxD + boxW) / texW, sideV / texH, (u0 + boxD) / texW, (sideV + segH) / texH,
			tintArgb, packedLight
		);
		// Back face (+Z): x0 (-X left) -> u0+d+w+d, x1 (+X right) -> u0+d+w+d+w
		emitQuad(
			vc, worldMat, normalMat,
			x1, y1, z1, x0, y1, z1, x0, y0, z1, x1, y0, z1,
			0.0f, 0.0f, 1.0f,
			(u0 + boxD + boxW + boxD + boxW) / texW, sideV / texH, (u0 + boxD + boxW + boxD) / texW, (sideV + segH) / texH,
			tintArgb, packedLight
		);
		// Right face (+X): z0 (front) -> u0+d, z1 (back) -> u0 (seamless wrap at front-right edge)
		emitQuad(
			vc, worldMat, normalMat,
			x1, y1, z0, x1, y1, z1, x1, y0, z1, x1, y0, z0,
			1.0f, 0.0f, 0.0f,
			(u0 + boxD) / texW, sideV / texH, u0 / texW, (sideV + segH) / texH,
			tintArgb, packedLight
		);
		// Left face (-X): z1 (back) -> u0+d+w+d, z0 (front) -> u0+d+w (seamless wrap at front-left edge)
		emitQuad(
			vc, worldMat, normalMat,
			x0, y1, z1, x0, y1, z0, x0, y0, z0, x0, y0, z1,
			-1.0f, 0.0f, 0.0f,
			(u0 + boxD + boxW + boxD) / texW, sideV / texH, (u0 + boxD + boxW) / texW, (sideV + segH) / texH,
			tintArgb, packedLight
		);
		// Top cap (+Y): x1 (+X right) -> topCapU, x0 (-X left) -> topCapU+boxW
		emitQuad(
			vc, worldMat, normalMat,
			x0, y1, z1, x1, y1, z1, x1, y1, z0, x0, y1, z0,
			0.0f, 1.0f, 0.0f,
			(topCapU + boxW) / texW, topCapV / texH, topCapU / texW, (topCapV + topCapH) / texH,
			tintArgb, packedLight
		);
		// Bottom cap (-Y): x1 (+X right) -> botCapU, x0 (-X left) -> botCapU+boxW
		emitQuad(
			vc, worldMat, normalMat,
			x0, y0, z0, x1, y0, z0, x1, y0, z1, x0, y0, z1,
			0.0f, -1.0f, 0.0f,
			(botCapU + boxW) / texW, botCapV / texH, botCapU / texW, (botCapV + botCapH) / texH,
			tintArgb, packedLight
		);
	}

	/**
	 * Full-height Minecraft box emitter (used for head, torso, and overlays in {@code ArticulatedPlayerRenderer}).
	 */
	public static void emitFullSkinBox(
		VertexConsumer vc,
		Matrix4f worldMat,
		Matrix3f normalMat,
		float x0, float x1,
		float y0, float y1,
		float z0, float z1,
		int u0, int v0,
		int boxW, int boxD, int boxH,
		float texW, float texH,
		int tintArgb,
		int packedLight
	) {
		emitPartialSkinBox(
			vc, worldMat, normalMat,
			x0, x1, y0, y1, z0, z1,
			u0, v0, boxW, boxD, 0, boxH, false,
			texW, texH, tintArgb, packedLight
		);
	}

	/**
	 * Slices a vertical pixel band {@code [sideVOffset .. sideVOffset + sliceH]} of a Minecraft box texture
	 * without vertical squashing (used for leggings belt and top-cap-free 1P lower torso).
	 */
	public static void emitPartialSkinBox(
		VertexConsumer vc,
		Matrix4f worldMat,
		Matrix3f normalMat,
		float x0, float x1,
		float y0, float y1,
		float z0, float z1,
		int u0, int v0,
		int boxW, int boxD,
		int sideVOffset, int sliceH,
		boolean omitTopCap,
		float texW, float texH,
		int tintArgb,
		int packedLight
	) {
		int sideV = v0 + boxD + sideVOffset;
		// Front (-Z)
		emitQuad(
			vc, worldMat, normalMat,
			x0, y1, z0, x1, y1, z0, x1, y0, z0, x0, y0, z0,
			0.0f, 0.0f, -1.0f,
			(u0 + boxD + boxW) / texW, sideV / texH, (u0 + boxD) / texW, (sideV + sliceH) / texH,
			tintArgb, packedLight
		);
		// Back (+Z)
		emitQuad(
			vc, worldMat, normalMat,
			x1, y1, z1, x0, y1, z1, x0, y0, z1, x1, y0, z1,
			0.0f, 0.0f, 1.0f,
			(u0 + boxD + boxW + boxD + boxW) / texW, sideV / texH, (u0 + boxD + boxW + boxD) / texW, (sideV + sliceH) / texH,
			tintArgb, packedLight
		);
		// Right (+X)
		emitQuad(
			vc, worldMat, normalMat,
			x1, y1, z0, x1, y1, z1, x1, y0, z1, x1, y0, z0,
			1.0f, 0.0f, 0.0f,
			(u0 + boxD) / texW, sideV / texH, u0 / texW, (sideV + sliceH) / texH,
			tintArgb, packedLight
		);
		// Left (-X)
		emitQuad(
			vc, worldMat, normalMat,
			x0, y1, z1, x0, y1, z0, x0, y0, z0, x0, y0, z1,
			-1.0f, 0.0f, 0.0f,
			(u0 + boxD + boxW + boxD) / texW, sideV / texH, (u0 + boxD + boxW) / texW, (sideV + sliceH) / texH,
			tintArgb, packedLight
		);
		// Top (+Y)
		if (!omitTopCap) {
			emitQuad(
				vc, worldMat, normalMat,
				x0, y1, z1, x1, y1, z1, x1, y1, z0, x0, y1, z0,
				0.0f, 1.0f, 0.0f,
				(u0 + boxD + boxW) / texW, v0 / texH, (u0 + boxD) / texW, (v0 + boxD) / texH,
				tintArgb, packedLight
			);
		}
		// Bottom (-Y)
		emitQuad(
			vc, worldMat, normalMat,
			x0, y0, z0, x1, y0, z0, x1, y0, z1, x0, y0, z1,
			0.0f, -1.0f, 0.0f,
			(u0 + boxD + boxW + boxW) / texW, v0 / texH, (u0 + boxD + boxW) / texW, (v0 + boxD) / texH,
			tintArgb, packedLight
		);
	}

	private static void emitQuad(
		VertexConsumer vc,
		Matrix4f worldMat,
		Matrix3f normalMat,
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		float x2, float y2, float z2,
		float x3, float y3, float z3,
		float nx, float ny, float nz,
		float u0, float v0, float u1, float v1,
		int tintArgb,
		int packedLight
	) {
		Vector3f n = new Vector3f(nx, ny, nz);
		normalMat.transform(n);
		if (n.lengthSquared() > 1e-8f) {
			n.normalize();
		} else {
			n.set(0.0f, 1.0f, 0.0f);
		}
		Vector3f p = new Vector3f();
		worldMat.transformPosition(p.set(x0, y0, z0));
		vc.addVertex(p.x, p.y, p.z, tintArgb, u0, v0, OverlayTexture.NO_OVERLAY, packedLight, n.x, n.y, n.z);
		worldMat.transformPosition(p.set(x1, y1, z1));
		vc.addVertex(p.x, p.y, p.z, tintArgb, u1, v0, OverlayTexture.NO_OVERLAY, packedLight, n.x, n.y, n.z);
		worldMat.transformPosition(p.set(x2, y2, z2));
		vc.addVertex(p.x, p.y, p.z, tintArgb, u1, v1, OverlayTexture.NO_OVERLAY, packedLight, n.x, n.y, n.z);
		worldMat.transformPosition(p.set(x3, y3, z3));
		vc.addVertex(p.x, p.y, p.z, tintArgb, u0, v1, OverlayTexture.NO_OVERLAY, packedLight, n.x, n.y, n.z);
	}

	private static Vector3f safeVec(Vector3f v, float fx, float fy, float fz) {
		if (v == null || !Float.isFinite(v.x) || !Float.isFinite(v.y) || !Float.isFinite(v.z)) {
			return new Vector3f(fx, fy, fz);
		}
		return new Vector3f(v);
	}
}
