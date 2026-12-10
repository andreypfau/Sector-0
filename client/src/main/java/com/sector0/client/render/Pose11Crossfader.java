package com.sector0.client.render;

import com.sector0.client.render.ArticulatedPlayerPose.BonePose;
import com.sector0.client.render.ArticulatedPlayerPose.Pose11;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Per-entity {@code dt}-independent temporal crossfader for the unified 11-bone {@link Pose11}.
 * Eliminates 1-frame teleports across discrete state flips and unkeyed sub-phase jumps while preserving
 * crisp zero-lag continuous locomotion and wrap-free 360-degree combat/barrel rolls.
 */
public final class Pose11Crossfader {
	public static final float DEFAULT_BLEND_S = 0.14f;
	public static final float STANCE_BLEND_S = 0.17f;

	private static final float MAX_DT_S = 0.08f;
	private static final float RESET_GAP_S = 0.35f;
	private static final float TARGET_JUMP_DETECT_DEG = 30.0f;

	private static final class Channel {
		boolean initialized;
		Pose11 lastOutput;
		Pose11 prevRawTarget;
		Pose11 fromPose;
		long lastNs;
		int prevStateKey;
		float blendElapsedS;
		float blendDurationS;
	}

	private final Map<Long, Channel> channels = new ConcurrentHashMap<>();

	public Pose11 step(
		int entityId,
		boolean firstPerson,
		int stateKey,
		Pose11 target,
		boolean continuousSpin,
		long nowNs
	) {
		return step(entityId, firstPerson, stateKey, target, continuousSpin, DEFAULT_BLEND_S, nowNs);
	}

	public Pose11 step(
		int entityId,
		boolean firstPerson,
		int stateKey,
		Pose11 target,
		boolean continuousSpin,
		float transitionDurationS,
		long nowNs
	) {
		if (target == null) {
			return null;
		}
		long key = (((long) entityId) << 1) | (firstPerson ? 1L : 0L);
		Channel ch = channels.computeIfAbsent(key, k -> new Channel());
		synchronized (ch) {
			if (!ch.initialized) {
				resetChannel(ch, stateKey, target, nowNs);
				return target;
			}
			float rawDtS = (nowNs - ch.lastNs) * 1.0e-9f;
			ch.lastNs = nowNs;
			if (!Float.isFinite(rawDtS) || rawDtS < 0.0f || rawDtS > RESET_GAP_S) {
				resetChannel(ch, stateKey, target, nowNs);
				return target;
			}
			float dtS = Math.clamp(rawDtS, 0.0f, MAX_DT_S);
			// Active 360-deg combat/barrel rolls animate continuously on smoothU — never crossfade pelvis spin across +-180 deg!
			if (continuousSpin || target.proneBarrelRoll()) {
				ch.prevStateKey = stateKey;
				ch.prevRawTarget = target;
				ch.blendDurationS = 0.0f;
				ch.lastOutput = target;
				return target;
			}
			boolean stateChanged = stateKey != ch.prevStateKey;
			boolean jumpDetected = !stateChanged && ch.prevRawTarget != null
				&& maxAngleDeltaDeg(ch.prevRawTarget, target) > TARGET_JUMP_DETECT_DEG;
			ch.prevRawTarget = target;
			if (stateChanged || jumpDetected) {
				Pose11 snapFrom = ch.lastOutput;
				if (snapFrom.proneBarrelRoll() && !target.proneBarrelRoll()) {
					// Canonicalize completed 360-deg barrel roll residual before blending back into prone/upright!
					BonePose p = snapFrom.pelvis();
					float remZ = wrapDeg(p.rotZDeg());
					float cleanZ = Math.abs(remZ) <= 25.0f ? 0.0f : remZ;
					snapFrom = new Pose11(
						new BonePose(p.posX(), p.posY(), p.posZ(), p.rotXDeg(), p.rotYDeg(), cleanZ),
						snapFrom.torso(), snapFrom.head(),
						snapFrom.rightArmUpper(), snapFrom.rightArmLower(),
						snapFrom.leftArmUpper(), snapFrom.leftArmLower(),
						snapFrom.rightLegUpper(), snapFrom.rightLegLower(),
						snapFrom.leftLegUpper(), snapFrom.leftLegLower(),
						Math.abs(cleanZ) > 25.0f
					);
				}
				ch.fromPose = snapFrom;
				ch.prevStateKey = stateKey;
				ch.blendElapsedS = 0.0f;
				ch.blendDurationS = Math.clamp(
					Float.isFinite(transitionDurationS) ? transitionDurationS : DEFAULT_BLEND_S,
					0.06f, 0.28f
				);
			}
			if (ch.blendDurationS > 0.0f) {
				ch.blendElapsedS += dtS;
				float u = Math.clamp(ch.blendElapsedS / ch.blendDurationS, 0.0f, 1.0f);
				float smooth = u * u * (3.0f - 2.0f * u);
				Pose11 out = lerpPose(ch.fromPose, target, smooth);
				ch.lastOutput = out;
				if (u >= 1.0f) {
					ch.blendDurationS = 0.0f;
				}
				return out;
			}
			ch.lastOutput = target;
			return target;
		}
	}

	private static void resetChannel(Channel ch, int stateKey, Pose11 target, long nowNs) {
		ch.initialized = true;
		ch.lastOutput = target;
		ch.prevRawTarget = target;
		ch.fromPose = target;
		ch.lastNs = nowNs;
		ch.prevStateKey = stateKey;
		ch.blendElapsedS = 1.0f;
		ch.blendDurationS = 0.0f;
	}

	public void clear() {
		channels.clear();
	}

	public static float expAlpha(float dtS, float rateHz) {
		if (!Float.isFinite(dtS) || dtS <= 0.0f || !Float.isFinite(rateHz) || rateHz <= 0.0f) {
			return 0.0f;
		}
		return 1.0f - (float) Math.exp(-dtS * rateHz);
	}

	public static float maxAngleDeltaDeg(Pose11 a, Pose11 b) {
		if (a == null || b == null) {
			return 0.0f;
		}
		float m = boneMaxAngleDelta(a.pelvis(), b.pelvis());
		m = Math.max(m, boneMaxAngleDelta(a.torso(), b.torso()));
		m = Math.max(m, boneMaxAngleDelta(a.head(), b.head()));
		m = Math.max(m, boneMaxAngleDelta(a.rightArmUpper(), b.rightArmUpper()));
		m = Math.max(m, boneMaxAngleDelta(a.rightArmLower(), b.rightArmLower()));
		m = Math.max(m, boneMaxAngleDelta(a.leftArmUpper(), b.leftArmUpper()));
		m = Math.max(m, boneMaxAngleDelta(a.leftArmLower(), b.leftArmLower()));
		m = Math.max(m, boneMaxAngleDelta(a.rightLegUpper(), b.rightLegUpper()));
		m = Math.max(m, boneMaxAngleDelta(a.rightLegLower(), b.rightLegLower()));
		m = Math.max(m, boneMaxAngleDelta(a.leftLegUpper(), b.leftLegUpper()));
		m = Math.max(m, boneMaxAngleDelta(a.leftLegLower(), b.leftLegLower()));
		return m;
	}

	public static Pose11 lerpPose(Pose11 a, Pose11 b, float t) {
		float u = Math.clamp(t, 0.0f, 1.0f);
		if (u <= 0.0f) return a;
		if (u >= 1.0f) return b;
		boolean barrelAxis = (a.proneBarrelRoll() && u < 0.5f) || b.proneBarrelRoll();
		return new Pose11(
			lerpBone(a.pelvis(), b.pelvis(), u),
			lerpBone(a.torso(), b.torso(), u),
			lerpBone(a.head(), b.head(), u),
			lerpBone(a.rightArmUpper(), b.rightArmUpper(), u),
			lerpFlexBone(a.rightArmLower(), b.rightArmLower(), u),
			lerpBone(a.leftArmUpper(), b.leftArmUpper(), u),
			lerpFlexBone(a.leftArmLower(), b.leftArmLower(), u),
			lerpBone(a.rightLegUpper(), b.rightLegUpper(), u),
			lerpFlexBone(a.rightLegLower(), b.rightLegLower(), u),
			lerpBone(a.leftLegUpper(), b.leftLegUpper(), u),
			lerpFlexBone(a.leftLegLower(), b.leftLegLower(), u),
			barrelAxis
		);
	}

	private static BonePose lerpBone(BonePose a, BonePose b, float t) {
		return new BonePose(
			a.posX() + (b.posX() - a.posX()) * t,
			a.posY() + (b.posY() - a.posY()) * t,
			a.posZ() + (b.posZ() - a.posZ()) * t,
			lerpAngleDeg(a.rotXDeg(), b.rotXDeg(), t),
			lerpAngleDeg(a.rotYDeg(), b.rotYDeg(), t),
			lerpAngleDeg(a.rotZDeg(), b.rotZDeg(), t)
		);
	}

	private static BonePose lerpFlexBone(BonePose a, BonePose b, float t) {
		float rx = Math.clamp(
			a.rotXDeg() + (b.rotXDeg() - a.rotXDeg()) * t,
			0.0f, ArticulatedPlayerPose.MAX_JOINT_FLEX_DEG
		);
		return new BonePose(
			a.posX() + (b.posX() - a.posX()) * t,
			a.posY() + (b.posY() - a.posY()) * t,
			a.posZ() + (b.posZ() - a.posZ()) * t,
			rx,
			lerpAngleDeg(a.rotYDeg(), b.rotYDeg(), t),
			lerpAngleDeg(a.rotZDeg(), b.rotZDeg(), t)
		);
	}

	private static float lerpAngleDeg(float a, float b, float t) {
		float diff = wrapDeg(b - a);
		return a + diff * t;
	}

	private static float boneMaxAngleDelta(BonePose a, BonePose b) {
		return Math.max(
			Math.abs(wrapDeg(b.rotXDeg() - a.rotXDeg())),
			Math.max(
				Math.abs(wrapDeg(b.rotYDeg() - a.rotYDeg())),
				Math.abs(wrapDeg(b.rotZDeg() - a.rotZDeg()))
			)
		);
	}

	private static float wrapDeg(float deg) {
		if (!Float.isFinite(deg)) {
			return 0.0f;
		}
		float d = deg % 360.0f;
		if (d >= 180.0f) d -= 360.0f;
		if (d < -180.0f) d += 360.0f;
		return d;
	}
}
