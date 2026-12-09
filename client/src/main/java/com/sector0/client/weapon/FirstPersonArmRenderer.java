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
		float defaultScale = 0.64f - 0.06f * Math.clamp(adsT, 0.0f, 1.0f);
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
		if (skinTex == null || avatarState == null || avatarState.isInvisible) {
			return;
		}
		boolean slim = avatarState.skin != null && avatarState.skin.model() == PlayerModelType.SLIM;
		int boxW = slim ? 3 : 4;
		int boxD = 4;
		float scale = Float.isFinite(armThicknessScale)
			? Math.clamp(armThicknessScale, 0.45f, 1.05f)
			: (0.64f - 0.06f * Math.clamp(adsT, 0.0f, 1.0f));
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

				// Right Upper Arm & Forearm (skin base u=40,v=16; sleeve u=40,v=32)
				emitAlignedLimbSegment(
					vc, basePose, baseNorm, rightShoulderM, rightPose.elbow(), -14.0f,
					halfW, halfD, 40, 16, boxW, boxD, false, packedLight, 0xFFFFFFFF
				);
				emitAlignedLimbSegment(
					vc, basePose, baseNorm, rightPose.elbow(), rightPose.wrist(), rTwist,
					halfW, halfD, 40, 16, boxW, boxD, true, packedLight, 0xFFFFFFFF
				);
				if (showRightSleeve) {
					emitAlignedLimbSegment(
						vc, basePose, baseNorm, rightShoulderM, rightPose.elbow(), -14.0f,
						halfW + sleeveInflate, halfD + sleeveInflate, 40, 32, boxW, boxD, false, packedLight, 0xFFFFFFFF
					);
					emitAlignedLimbSegment(
						vc, basePose, baseNorm, rightPose.elbow(), rightPose.wrist(), rTwist,
						halfW + sleeveInflate, halfD + sleeveInflate, 40, 32, boxW, boxD, true, packedLight, 0xFFFFFFFF
					);
				}

				// Left Upper Arm & Forearm (skin base u=32,v=48; sleeve u=48,v=48)
				emitAlignedLimbSegment(
					vc, basePose, baseNorm, leftShoulderM, leftPose.elbow(), 12.0f,
					halfW, halfD, 32, 48, boxW, boxD, false, packedLight, 0xFFFFFFFF
				);
				emitAlignedLimbSegment(
					vc, basePose, baseNorm, leftPose.elbow(), leftPose.wrist(), lTwist,
					halfW, halfD, 32, 48, boxW, boxD, true, packedLight, 0xFFFFFFFF
				);
				if (showLeftSleeve) {
					emitAlignedLimbSegment(
						vc, basePose, baseNorm, leftShoulderM, leftPose.elbow(), 12.0f,
						halfW + sleeveInflate, halfD + sleeveInflate, 48, 48, boxW, boxD, false, packedLight, 0xFFFFFFFF
					);
					emitAlignedLimbSegment(
						vc, basePose, baseNorm, leftPose.elbow(), leftPose.wrist(), lTwist,
						halfW + sleeveInflate, halfD + sleeveInflate, 48, 48, boxW, boxD, true, packedLight, 0xFFFFFFFF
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
				emitAlignedLimbSegment(
					vc, basePose, baseNorm, shoulderM, armPose.elbow(), upperTwist,
					halfW, halfD, baseU, baseV, boxW, boxD, false, packedLight, 0xFFFFFFFF
				);
				emitAlignedLimbSegment(
					vc, basePose, baseNorm, armPose.elbow(), armPose.wrist(), lowerTwist,
					halfW, halfD, baseU, baseV, boxW, boxD, true, packedLight, 0xFFFFFFFF
				);
				if (showSleeve) {
					emitAlignedLimbSegment(
						vc, basePose, baseNorm, shoulderM, armPose.elbow(), upperTwist,
						halfW + sleeveInflate, halfD + sleeveInflate, sleeveU, sleeveV, boxW, boxD, false, packedLight, 0xFFFFFFFF
					);
					emitAlignedLimbSegment(
						vc, basePose, baseNorm, armPose.elbow(), armPose.wrist(), lowerTwist,
						halfW + sleeveInflate, halfD + sleeveInflate, sleeveU, sleeveV, boxW, boxD, true, packedLight, 0xFFFFFFFF
					);
				}
			}
		);
	}

	private static void emitAlignedLimbSegment(
		VertexConsumer vc,
		Matrix4f basePose,
		Matrix3f baseNorm,
		Vector3f startM,
		Vector3f endM,
		float twistDeg,
		float halfW,
		float halfD,
		int u0,
		int v0,
		int boxW,
		int boxD,
		boolean isLowerSeg,
		int packedLight,
		int tintArgb
	) {
		Vector3f axisDown = new Vector3f(endM).sub(startM);
		float len = axisDown.length();
		if (!Float.isFinite(len) || len < 1e-4f) {
			return;
		}
		// Local box extends from y=0 (proximal joint) down to y=-len (distal joint), matching MC limb UV orientation!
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

		Matrix4f segMat = new Matrix4f(basePose).translate(startM).rotate(rot);
		Matrix3f segNorm = new Matrix3f(baseNorm).rotate(rot);
		// Slight overlap (+0.004 m) at elbow joint prevents micro-crack at extreme 120+ deg flex.
		float padTop = isLowerSeg ? 0.004f : 0.0f;
		float padBot = isLowerSeg ? 0.0f : 0.004f;
		emitSkinSegmentBox(
			vc, segMat, segNorm,
			-halfW, halfW, -(len + padBot), padTop, -halfD, halfD,
			u0, v0, boxW, boxD, 6, isLowerSeg, TEX_SIZE, TEX_SIZE, tintArgb, packedLight
		);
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
