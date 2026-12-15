package com.sector0.client.render;

import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.PlayerBodyAnimSync;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;

/**
 * Pure 11-bone 2-segment anatomical pose solver for 3P articulated player avatars and visible 1P body/legs.
 * Coordinate convention (upright entity frame, meters, {@code +Y = UP}, {@code -Z = FORWARD}, {@code +X = RIGHT}, {@code -X = LEFT}):
 * <ul>
 *   <li>{@code pelvis}: root hip center ({@code Y = 0.75 m} standing).</li>
 *   <li>{@code torso}: child of {@code pelvis}, extends {@code 0 -> +0.75 m} up to neck.</li>
 *   <li>{@code head}: child of {@code torso} at {@code (0, +0.75, 0)}.</li>
 *   <li>{@code rightArmUpper}/{@code leftArmUpper}: child of {@code torso} at shoulders; {@code *ArmLower} flexes forward {@code [0°, 135°]}.</li>
 *   <li>{@code rightLegUpper}/{@code leftLegUpper}: child of {@code pelvis} at hips; {@code *LegLower} flexes backward {@code [0°, 135°]}.</li>
 * </ul>
 */
public final class ArticulatedPlayerPose {
	public static final float MAX_JOINT_FLEX_DEG = 135.0f;
	public static final float DEFAULT_FP_REAR_OFFSET_M = 0.17f;
	public static final float MIN_FP_REAR_OFFSET_M = 0.06f;
	public static final float FP_TORSO_HALF_DEPTH_M = 0.115f;
	public static final float FP_TORSO_HEIGHT_M = 0.5625f;
	private static final float PX_M = 1.0f / 16.0f;

	/**
	 * Anatomical clavicle/scapula translation (meters in {@code torsoM} space, strictly {@code <= 0.8 px} and
	 * exact zero at rest) as an arm raises forward/overhead ({@code -rotX > 25 deg}), reaches across chest,
	 * or abducts ({@code |rotZ| > 10 deg}), keeping shoulder sockets tucked solidly into the ribcage.
	 */
	public static float[] computeClavicleOffsetM(BonePose armUpper, boolean rightSide) {
		if (armUpper == null) {
			return new float[] {0.0f, 0.0f, 0.0f};
		}
		float raise = Math.max(0.0f, -safe(armUpper.rotXDeg()));
		float side = rightSide ? 1.0f : -1.0f;
		float across = Math.max(0.0f, rightSide ? -safe(armUpper.rotYDeg()) : safe(armUpper.rotYDeg()));
		float abduct = Math.max(0.0f, side * safe(armUpper.rotZDeg()));

		float raiseT = smoothRange(raise, 25.0f, 115.0f);
		float overheadT = smoothRange(raise, 85.0f, 145.0f);
		float acrossT = smoothRange(across, 10.0f, 42.0f);
		float abductT = smoothRange(abduct, 10.0f, 45.0f);

		float inwardPx = Math.min(0.75f, 0.42f * raiseT + 0.38f * acrossT + 0.35f * abductT);
		float fwdPx = Math.min(0.55f, 0.38f * raiseT + 0.25f * acrossT);
		float upPx = Math.min(0.45f, 0.45f * overheadT + 0.15f * abductT);
		return new float[] {-side * inwardPx * PX_M, upPx * PX_M, -fwdPx * PX_M};
	}

	/**
	 * Subtle upward hip-socket seat ({@code 0..0.015 m}, exact zero at rest) on deep hip flexion
	 * ({@code -rotX > 30 deg}) so thighs stay firmly nested inside the pelvis floor.
	 */
	public static float computeHipSocketSeatM(BonePose legUpper) {
		if (legUpper == null) {
			return 0.0f;
		}
		float flex = Math.max(0.0f, -safe(legUpper.rotXDeg()));
		return 0.015f * smoothRange(flex, 30.0f, 75.0f);
	}

	private static float smoothRange(float v, float edge0, float edge1) {
		float u = Math.clamp((v - edge0) / Math.max(1e-4f, edge1 - edge0), 0.0f, 1.0f);
		return u * u * (3.0f - 2.0f * u);
	}

	/**
	 * Projects a world-space horizontal vector {@code (worldX, worldZ)} into the player's
	 * body-local frame ({@code [0] = localRight (+X right)}, {@code [1] = localZ (-Z forward, +Z backward)}).
	 */
	public static float[] projectWorldDirToBodyLocal(float worldX, float worldZ, float bodyYawDeg) {
		float wx = safe(worldX);
		float wz = safe(worldZ);
		double yawRad = Math.toRadians(safe(bodyYawDeg));
		double fwdX = -Math.sin(yawRad);
		double fwdZ = Math.cos(yawRad);
		double rightX = -Math.cos(yawRad);
		double rightZ = -Math.sin(yawRad);
		float localRight = (float) (wx * rightX + wz * rightZ);
		float localFwd = (float) (wx * fwdX + wz * fwdZ);
		return new float[] {safe(localRight), safe(-localFwd)};
	}

	/**
	 * Produces a camera-safe 1P body pose that keeps legs, knees, boots, belt, and lower chest
	 * accurately animated while clamping torso forward lean and yaw twist so upper chest / armor
	 * can never intrude into the 1P ADS or downward-look camera near-plane.
	 */
	public static Pose11 sanitizePoseForFirstPerson(Pose11 pose11, boolean crouching) {
		return sanitizePoseForFirstPerson(pose11, crouching, false);
	}

	/**
	 * Produces a camera-safe 1P body pose that keeps legs, knees, boots, belt, and lower chest
	 * accurately animated while clamping torso forward lean and yaw twist so upper chest / armor
	 * can never intrude into the 1P ADS or downward-look camera near-plane. During active parkour,
	 * wider torso/roll kinematics are preserved because 1P rear clearance is held {@code >= 0.16 m}.
	 */
	public static Pose11 sanitizePoseForFirstPerson(Pose11 pose11, boolean crouching, boolean parkour) {
		if (pose11 == null) {
			return solve(null);
		}
		BonePose t = pose11.torso();
		float safeTorRX = parkour
			? Math.clamp(t.rotXDeg(), -10.0f, 22.0f)
			: Math.clamp(t.rotXDeg(), -6.0f, crouching ? 3.5f : 5.0f);
		float safeTorRY = parkour
			? Math.clamp(t.rotYDeg(), -24.0f, 24.0f)
			: Math.clamp(t.rotYDeg(), -6.0f, 6.0f);
		float safeTorRZ = parkour
			? Math.clamp(t.rotZDeg(), -16.0f, 16.0f)
			: Math.clamp(t.rotZDeg(), -5.0f, 5.0f);
		BonePose p = pose11.pelvis();
		float pelDrop = (crouching && !parkour) ? -0.04f : 0.0f;
		return new Pose11(
			new BonePose(p.posX(), p.posY() + pelDrop, p.posZ(), p.rotXDeg(), p.rotYDeg(), p.rotZDeg()),
			new BonePose(t.posX(), t.posY(), t.posZ(), safeTorRX, safeTorRY, safeTorRZ),
			pose11.head(),
			pose11.rightArmUpper(),
			pose11.rightArmLower(),
			pose11.leftArmUpper(),
			pose11.leftArmLower(),
			pose11.rightLegUpper(),
			pose11.rightLegLower(),
			pose11.leftLegUpper(),
			pose11.leftLegLower(),
			pose11.proneBarrelRoll()
		);
	}

	private ArticulatedPlayerPose() {
	}

	public record BonePose(
		float posX,
		float posY,
		float posZ,
		float rotXDeg,
		float rotYDeg,
		float rotZDeg
	) {
		public static final BonePose ZERO = new BonePose(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f);

		public static BonePose rot(float rx, float ry, float rz) {
			return new BonePose(0.0f, 0.0f, 0.0f, safe(rx), safe(ry), safe(rz));
		}

		public static BonePose flex(float flexDeg) {
			return new BonePose(0.0f, 0.0f, 0.0f, Math.clamp(safe(flexDeg), 0.0f, MAX_JOINT_FLEX_DEG), 0.0f, 0.0f);
		}
	}

	public record Pose11(
		BonePose pelvis,
		BonePose torso,
		BonePose head,
		BonePose rightArmUpper,
		BonePose rightArmLower,
		BonePose leftArmUpper,
		BonePose leftArmLower,
		BonePose rightLegUpper,
		BonePose rightLegLower,
		BonePose leftLegUpper,
		BonePose leftLegLower,
		boolean proneBarrelRoll
	) {
		public Pose11(
			BonePose pelvis,
			BonePose torso,
			BonePose head,
			BonePose rightArmUpper,
			BonePose rightArmLower,
			BonePose leftArmUpper,
			BonePose leftArmLower,
			BonePose rightLegUpper,
			BonePose rightLegLower,
			BonePose leftLegUpper,
			BonePose leftLegLower
		) {
			this(
				pelvis, torso, head,
				rightArmUpper, rightArmLower, leftArmUpper, leftArmLower,
				rightLegUpper, rightLegLower, leftLegUpper, leftLegLower,
				false
			);
		}
		/**
		 * Computes approximate rear horizontal leg extent behind pelvis center (meters) in prone pose,
		 * shortening cleanly as knees fold inside a narrow wall niche.
		 */
		public float proneRearFootprintM() {
			float thighLen = 0.375f;
			float shinLen = 0.375f;
			float rKnee = (float) Math.toRadians(Math.clamp(rightLegLower.rotXDeg(), 0.0f, MAX_JOINT_FLEX_DEG));
			float lKnee = (float) Math.toRadians(Math.clamp(leftLegLower.rotXDeg(), 0.0f, MAX_JOINT_FLEX_DEG));
			float rExtent = thighLen + shinLen * (float) Math.cos(rKnee);
			float lExtent = thighLen + shinLen * (float) Math.cos(lKnee);
			return Math.max(rExtent, lExtent);
		}
	}

	public record FirstPersonVisibilityMask(
		boolean renderHead,
		boolean renderTorso,
		boolean renderArms,
		boolean renderLegs
	) {
	}

	public record PoseInput(
		float walkPos,
		float walkSpeed01,
		float headYawRelDeg,
		float headPitchDeg,
		float timeSec,
		boolean holdingFirearm,
		boolean holdingItemRight,
		boolean holdingItemLeft,
		boolean adsActive,
		boolean sprinting,
		boolean tacSprinting,
		boolean crouching,
		boolean prone,
		boolean crawling,
		boolean rolling,
		boolean rollProne,
		boolean airborne,
		boolean downed,
		int limpMode,
		int actionKind,
		float actionProgress01,
		float rollDirX,
		float rollDirZ,
		float rollProgress01,
		float proneTransition01,
		float kneeTuck01,
		float proneTurnShuffle01,
		float fireKick01,
		float landingCompression01,
		boolean holdingPistol
	) {
		public PoseInput(
			float walkPos,
			float walkSpeed01,
			float headYawRelDeg,
			float headPitchDeg,
			float timeSec,
			boolean holdingFirearm,
			boolean holdingItemRight,
			boolean holdingItemLeft,
			boolean adsActive,
			boolean sprinting,
			boolean tacSprinting,
			boolean crouching,
			boolean prone,
			boolean crawling,
			boolean rolling,
			boolean rollProne,
			boolean airborne,
			boolean downed,
			int limpMode,
			int actionKind,
			float actionProgress01,
			float rollDirX,
			float rollDirZ,
			float rollProgress01,
			float proneTransition01,
			float kneeTuck01,
			float proneTurnShuffle01,
			float fireKick01,
			float landingCompression01
		) {
			this(
				walkPos, walkSpeed01, headYawRelDeg, headPitchDeg, timeSec,
				holdingFirearm, holdingItemRight, holdingItemLeft, adsActive,
				sprinting, tacSprinting, crouching, prone, crawling,
				rolling, rollProne, airborne, downed, limpMode,
				actionKind, actionProgress01, rollDirX, rollDirZ, rollProgress01,
				proneTransition01, kneeTuck01, proneTurnShuffle01, fireKick01,
				landingCompression01, false
			);
		}

		public PoseInput(
			float walkPos,
			float walkSpeed01,
			float headYawRelDeg,
			float headPitchDeg,
			float timeSec,
			boolean holdingFirearm,
			boolean holdingItemRight,
			boolean holdingItemLeft,
			boolean adsActive,
			boolean sprinting,
			boolean tacSprinting,
			boolean crouching,
			boolean prone,
			boolean crawling,
			boolean rolling,
			boolean rollProne,
			boolean airborne,
			boolean downed,
			int limpMode,
			int actionKind,
			float actionProgress01,
			float rollDirX,
			float rollDirZ,
			float rollProgress01,
			float proneTransition01,
			float kneeTuck01,
			float proneTurnShuffle01,
			float fireKick01
		) {
			this(
				walkPos, walkSpeed01, headYawRelDeg, headPitchDeg, timeSec,
				holdingFirearm, holdingItemRight, holdingItemLeft, adsActive,
				sprinting, tacSprinting, crouching, prone, crawling,
				rolling, rollProne, airborne, downed, limpMode,
				actionKind, actionProgress01, rollDirX, rollDirZ, rollProgress01,
				proneTransition01, kneeTuck01, proneTurnShuffle01, fireKick01,
				0.0f
			);
		}
		public static PoseInput fromBodyAnimSync(
			PlayerBodyAnimSync sync,
			float walkPos,
			float walkSpeed01,
			float headYawRelDeg,
			float headPitchDeg,
			float timeSec,
			boolean holdingFirearm,
			boolean holdingItemRight,
			boolean holdingItemLeft,
			boolean downed,
			float proneTransition01,
			float kneeTuck01,
			float proneTurnShuffle01,
			float fireKick01
		) {
			return fromBodyAnimSync(
				sync, walkPos, walkSpeed01, headYawRelDeg, headPitchDeg, timeSec,
				holdingFirearm, holdingItemRight, holdingItemLeft, downed,
				proneTransition01, kneeTuck01, proneTurnShuffle01, fireKick01, 180.0f
			);
		}

		public static PoseInput fromBodyAnimSync(
			PlayerBodyAnimSync sync,
			float walkPos,
			float walkSpeed01,
			float headYawRelDeg,
			float headPitchDeg,
			float timeSec,
			boolean holdingFirearm,
			boolean holdingItemRight,
			boolean holdingItemLeft,
			boolean downed,
			float proneTransition01,
			float kneeTuck01,
			float proneTurnShuffle01,
			float fireKick01,
			float bodyYawDeg
		) {
			int f = sync != null ? sync.locomotionFlags() : 0;
			boolean sprinting = (f & Sector0Messages.BODY_FLAG_SPRINTING) != 0;
			boolean tacSprinting = (f & Sector0Messages.BODY_FLAG_TAC_SPRINTING) != 0;
			boolean crouching = (f & Sector0Messages.BODY_FLAG_CROUCHING) != 0;
			boolean prone = (f & Sector0Messages.BODY_FLAG_PRONE) != 0;
			boolean crawling = (f & Sector0Messages.BODY_FLAG_CRAWLING) != 0;
			boolean ads = (f & Sector0Messages.BODY_FLAG_ADS) != 0;
			boolean rolling = (f & Sector0Messages.BODY_FLAG_ROLLING) != 0;
			boolean rollProne = (f & Sector0Messages.BODY_FLAG_ROLL_PRONE) != 0;
			int limp = (f & Sector0Messages.BODY_FLAG_LIMP_MASK) >>> Sector0Messages.BODY_FLAG_LIMP_SHIFT;
			boolean airborne = (f & Sector0Messages.BODY_FLAG_AIRBORNE) != 0;
			int actKind = sync != null ? sync.actionKind() : Sector0Messages.BODY_ACTION_NONE;
			float actProg = sync != null ? Math.clamp(sync.actionProgressQ() / 255.0f, 0.0f, 1.0f) : 0.0f;
			float worldRdx = sync != null ? sync.rollDirXQ() / 127.0f : 0.0f;
			float worldRdz = sync != null ? sync.rollDirZQ() / 127.0f : 0.0f;
			float[] localRoll = projectWorldDirToBodyLocal(worldRdx, worldRdz, bodyYawDeg);
			float rProg = sync != null ? Math.clamp(sync.rollProgressQ() / 255.0f, 0.0f, 1.0f) : 0.0f;
			return new PoseInput(
				walkPos, walkSpeed01, headYawRelDeg, headPitchDeg, timeSec,
				holdingFirearm, holdingItemRight, holdingItemLeft, ads,
				sprinting, tacSprinting, crouching, prone, crawling,
				rolling, rollProne, airborne, downed, limp,
				actKind, actProg, localRoll[0], localRoll[1], rProg,
				proneTransition01, kneeTuck01, proneTurnShuffle01, fireKick01
			);
		}
	}

	/**
	 * Vanilla fallback policy (Spec §4.2): non-combat vanilla states cleanly defer to vanilla {@code PlayerModel}.
	 */
	public static boolean shouldUseArticulatedRenderer(
		boolean swimming,
		boolean fallFlying,
		boolean passenger,
		boolean sleeping,
		boolean climbing
	) {
		return !(swimming || fallFlying || passenger || sleeping || climbing);
	}

	/**
	 * Legacy 1P visibility mask helper (preserved for callers/tests).
	 */
	public static FirstPersonVisibilityMask resolveFirstPersonMask(boolean holdingActive1PItem) {
		return new FirstPersonVisibilityMask(false, true, !holdingActive1PItem, true);
	}

	/**
	 * Unified 1P = 3P visibility mask:
	 * <ul>
	 *   <li>Head is always hidden in 1P (camera sits inside head socket).</li>
	 *   <li>Real articulated arms stay VISIBLE across empty hands, gear actions, parkour, and all 66 non-firearm items;
	 *       hidden only when rifle shoulder-IK or an unrelated vanilla Minecraft item draws the hands.</li>
	 *   <li>Torso hides briefly at the inverted mid-roll peak so combat rolls never clip chest geometry across the lens.</li>
	 * </ul>
	 */
	public static FirstPersonVisibilityMask resolveUnifiedFirstPersonMask(
		boolean rifleShoulderIkActive,
		boolean vanillaHeldFallback,
		boolean hideTorsoDuringRollPeak
	) {
		boolean showArms = !rifleShoulderIkActive && !vanillaHeldFallback;
		// Hide BOTH torso and legs when the camera cuts through the chest at inverted roll peak
		// (prevents disembodied legs floating underneath an invisible torso!).
		return new FirstPersonVisibilityMask(false, !hideTorsoDuringRollPeak, showArms, !hideTorsoDuringRollPeak);
	}

	/**
	 * Adds subtle outward arm abduction clearance when wearing bulky 3D plate carriers ({@code 6B45}/{@code JPC})
	 * during unarmed standing/walking/sprinting so sleeves never clip into vest pouches.
	 */
	public static Pose11 applyVestAbductionClearance(Pose11 pose, boolean wearingVest, boolean holdingFirearm, boolean prone, boolean rolling) {
		if (pose == null || !wearingVest || holdingFirearm || prone || rolling) {
			return pose;
		}
		BonePose ru = pose.rightArmUpper();
		BonePose lu = pose.leftArmUpper();
		float rZ = Math.max(ru.rotZDeg(), 0.0f) + 3.2f;
		float lZ = Math.min(lu.rotZDeg(), 0.0f) - 3.2f;
		return new Pose11(
			pose.pelvis(), pose.torso(), pose.head(),
			new BonePose(ru.posX(), ru.posY(), ru.posZ(), ru.rotXDeg(), ru.rotYDeg(), rZ),
			pose.rightArmLower(),
			new BonePose(lu.posX(), lu.posY(), lu.posZ(), lu.rotXDeg(), lu.rotYDeg(), lZ),
			pose.leftArmLower(),
			pose.rightLegUpper(), pose.rightLegLower(),
			pose.leftLegUpper(), pose.leftLegLower()
		);
	}

	/**
	 * Models the real human cervical neck-pivot forward eye arc when nodding down ({@code +10..+82 deg})
	 * so looking down views cleanly from upper chest (nipple line) over vest/legs, never inside the neck stump.
	 */
	public static float computeFirstPersonLookDownRearShiftM(float headPitchDeg) {
		float p = safe(headPitchDeg);
		if (p <= 10.0f) {
			return 0.0f;
		}
		float u = Math.clamp((p - 10.0f) / 72.0f, 0.0f, 1.0f);
		float smooth = u * u * (3.0f - 2.0f * u);
		return 0.11f * smooth;
	}

	/**
	 * Compensates torso forward lean and bulky plate-carrier chest depth so the 1P camera stays cleanly outside
	 * the worn 6B45/JPC vest even during full sprint or crouch.
	 */
	public static float computeFirstPersonTorsoClearanceRearShiftM(
		float torRXDeg,
		boolean wearingVest,
		boolean sprinting
	) {
		float leanRad = (float) Math.toRadians(Math.max(0.0f, safe(torRXDeg)));
		float leanComp = (float) Math.sin(leanRad) * 0.62f;
		float vestComp = wearingVest ? (sprinting ? 0.115f : 0.085f) : (sprinting ? 0.035f : 0.0f);
		return leanComp + vestComp;
	}

	/**
	 * Horizontal rearward shift (meters) applied in 1P prone so shoulders sit cleanly under the chin
	 * while torso &amp; legs extend behind the camera (zero torso slab in front of face).
	 */
	public static float computeFirstPersonProneRearShiftM(float proneT) {
		float t = Math.clamp(safe(proneT), 0.0f, 1.0f);
		return 0.64f * t;
	}

	/**
	 * Returns {@code true} during the inverted peak of a 360-degree combat roll so chest/vest quads
	 * never slice across the first-person near plane while legs and ground stay readable.
	 */
	public static boolean computeFirstPersonRollHideTorso(float rollProgress01) {
		float p = Math.clamp(safe(rollProgress01), 0.0f, 1.0f);
		return Math.sin(p * Math.PI) > 0.35;
	}

	/**
	 * Resolves the 1P body rear offset behind camera ({@code 0.11 m} in open air so worn chest armor sits
	 * visibly in front of the downward sightline), shrinking down to {@code 0.04 m} against solid back walls.
	 */
	public static float resolveFirstPersonRearOffsetM(
		double eyeX,
		double eyeY,
		double eyeZ,
		float bodyYawDeg,
		SolidBlockQuery world
	) {
		if (world == null || !Double.isFinite(eyeX) || !Double.isFinite(eyeY) || !Double.isFinite(eyeZ)
			|| !Float.isFinite(bodyYawDeg)) {
			return DEFAULT_FP_REAR_OFFSET_M;
		}
		// Minecraft yaw: forward = (-sin, +cos), back = (+sin, -cos).
		double yawRad = Math.toRadians(bodyYawDeg);
		double backX = Math.sin(yawRad);
		double backZ = -Math.cos(yawRad);
		double chestY = eyeY - 0.50;
		double pelvisY = eyeY - 0.92;
		double minClearM = 0.60;
		for (double d = 0.08; d <= 0.48; d += 0.04) {
			double px = eyeX + backX * d;
			double pz = eyeZ + backZ * d;
			int bx = (int) Math.floor(px);
			int bz = (int) Math.floor(pz);
			if (world.isSolid(bx, (int) Math.floor(chestY), bz)
				|| world.isSolid(bx, (int) Math.floor(pelvisY), bz)) {
				minClearM = Math.min(minClearM, d);
				break;
			}
		}
		if (minClearM >= 0.36) {
			return DEFAULT_FP_REAR_OFFSET_M;
		}
		// Keep torso back (rearOffset + FP_TORSO_HALF_DEPTH_M) strictly clear of back wall!
		float maxAllowed = (float) (minClearM - FP_TORSO_HALF_DEPTH_M - 0.02);
		return Math.clamp(maxAllowed, MIN_FP_REAR_OFFSET_M, DEFAULT_FP_REAR_OFFSET_M);
	}

	/**
	 * Solves the full 11-bone 2-segment pose across all locomotion, combat, stance, action, roll, and prone states.
	 */
	public static Pose11 solve(PoseInput in) {
		if (in == null) {
			return new Pose11(
				BonePose.ZERO, BonePose.ZERO, BonePose.ZERO,
				BonePose.ZERO, BonePose.ZERO, BonePose.ZERO, BonePose.ZERO,
				BonePose.ZERO, BonePose.ZERO, BonePose.ZERO, BonePose.ZERO
			);
		}
		float t = safe(in.timeSec());
		float speed = Math.clamp(safe(in.walkSpeed01()), 0.0f, 1.5f);
		float phase = safe(in.walkPos()) * 0.6662f;
		float sinW = (float) Math.sin(phase);
		float cosW = (float) Math.cos(phase);
		float headYaw = Math.clamp(safe(in.headYawRelDeg()), -75.0f, 75.0f);
		float headPitch = Math.clamp(safe(in.headPitchDeg()), -75.0f, 75.0f);
		float breath = (float) Math.sin(t * 2.2f);

		// Pelvis & torso defaults (Idle breathing)
		float pelX = 0.0f;
		float pelY = 0.0f;
		float pelZ = 0.0f;
		float pelRX = 0.0f;
		float pelRY = 0.0f;
		float pelRZ = 0.0f;

		float torRX = breath * 1.1f;
		float torRY = 0.0f;
		float torRZ = 0.0f;

		float headRX = headPitch;
		float headRY = headYaw;
		float headRZ = 0.0f;

		// Arms: upper (rotX negative = reach forward, positive = swing back; right rotZ > 0 / left rotZ < 0 = OUTWARD abduction!)
		float rArmUX = -4.0f + breath * 1.2f;
		float rArmUY = 0.0f;
		float rArmUZ = 6.5f;
		float rElbow = 14.0f;

		float lArmUX = -4.0f + breath * 1.2f;
		float lArmUY = 0.0f;
		float lArmUZ = -6.5f;
		float lElbow = 14.0f;

		// Legs: upper (rotX negative = swing leg forward, positive = swing leg back) + lower knee flex [0..135]
		float rLegUX = 0.0f;
		float rLegUY = 0.0f;
		float rLegUZ = 1.5f;
		float rKnee = 4.0f;

		float lLegUX = 0.0f;
		float lLegUY = 0.0f;
		float lLegUZ = -1.5f;
		float lKnee = 4.0f;

		// 1) Downed state
		if (in.downed()) {
			float drag = (float) Math.sin(t * 3.5f) * Math.min(1.0f, speed);
			return new Pose11(
				new BonePose(0.0f, -0.58f, 0.0f, 84.0f, 0.0f, drag * 4.0f),
				BonePose.rot(4.0f, 0.0f, drag * 5.0f),
				BonePose.rot(-24.0f, 12.0f, 14.0f),
				BonePose.rot(-132.0f + drag * 12.0f, -8.0f, -26.0f),
				BonePose.flex(54.0f),
				BonePose.rot(-126.0f - drag * 12.0f, 8.0f, 28.0f),
				BonePose.flex(58.0f),
				BonePose.rot(6.0f, 0.0f, 12.0f),
				BonePose.flex(26.0f),
				BonePose.rot(4.0f, 0.0f, -10.0f),
				BonePose.flex(32.0f)
			);
		}

		// 2) Combat Roll (body-local rollDirX = +right/-left, rollDirZ = -forward/+backward)
		if (in.rolling()) {
			float u = Math.clamp(safe(in.rollProgress01()), 0.0f, 1.0f);
			float smoothU = u * u * (3.0f - 2.0f * u);
			float arch = (float) Math.sin(u * Math.PI);
			boolean lateral = in.rollProne() || Math.abs(in.rollDirX()) > Math.abs(in.rollDirZ()) * 1.25f;
			float sideSign = in.rollDirX() < -0.05f ? -1.0f : 1.0f;
			float fwdSign = in.rollDirZ() > 0.05f ? -1.0f : 1.0f;
			if (in.rollProne()) {
				return new Pose11(
					new BonePose(0.0f, -0.565f + 0.055f * arch, 0.0f, 88.0f, 0.0f, 360.0f * smoothU * sideSign),
					BonePose.rot(3.0f, 0.0f, 0.0f),
					BonePose.rot(-54.0f, 0.0f, 0.0f),
					BonePose.rot(-76.0f, -18.0f, 10.0f),
					BonePose.flex(108.0f),
					BonePose.rot(-76.0f, 18.0f, -10.0f),
					BonePose.flex(108.0f),
					BonePose.rot(4.0f, -22.0f, 6.0f),
					BonePose.flex(16.0f),
					BonePose.rot(4.0f, 22.0f, -6.0f),
					BonePose.flex(16.0f),
					true
				);
			}
			float kneeFlex = lateral ? (98.0f * arch + 18.0f) : (115.0f * arch + 12.0f);
			float rollX = lateral ? (16.0f * arch) : (360.0f * smoothU * fwdSign);
			float rollZ = lateral ? (360.0f * smoothU * sideSign) : (18.0f * arch * sideSign);
			return new Pose11(
				new BonePose(0.0f, -0.28f * arch, 0.0f, rollX, 0.0f, rollZ),
				BonePose.rot(28.0f * arch, -12.0f * arch * sideSign, 0.0f),
				BonePose.rot(26.0f * arch, 10.0f * arch * sideSign, 0.0f),
				BonePose.rot(-64.0f, -24.0f, -12.0f),
				BonePose.flex(112.0f),
				BonePose.rot(-68.0f, 28.0f, 12.0f),
				BonePose.flex(114.0f),
				BonePose.rot(-62.0f * arch, 0.0f, 6.0f),
				BonePose.flex(kneeFlex),
				BonePose.rot(-58.0f * arch, 0.0f, -6.0f),
				BonePose.flex(kneeFlex)
			);
		}

		// 3) Prone / Crawl + stand/crouch <-> prone transition choreography + narrow-niche knee tuck
		float proneT = in.prone() ? Math.clamp(safe(in.proneTransition01()), 0.0f, 1.0f) : 0.0f;
		if (in.prone() && proneT <= 0.001f) {
			proneT = 1.0f;
		}
		if (proneT > 0.01f) {
			float kneeTuck = Math.clamp(safe(in.kneeTuck01()), 0.0f, 1.0f);
			float crawlAmp = in.crawling() ? 1.0f : Math.clamp(speed * 1.4f, 0.0f, 1.0f);
			float crawlPhase = phase * 1.25f + t * (in.crawling() ? 4.8f : 0.0f);
			float cSin = (float) Math.sin(crawlPhase) * crawlAmp;
			float cCos = (float) Math.cos(crawlPhase) * crawlAmp;
			float shuffle = (float) Math.sin(t * 7.0f) * Math.clamp(safe(in.proneTurnShuffle01()), 0.0f, 1.0f);

			// Mid-transition kneeling/elbows drop (proneT in 0.05..0.90) + flush ground contact (pelvis Y = 0.175 m)
			// + full-body commando crawl wave across pelvis, spine, shoulders, head, arms, AND legs!
			float kneelPeak = (float) Math.sin(proneT * Math.PI);
			float pX = cSin * (in.holdingFirearm() ? 0.028f : 0.036f);
			float pY = -0.562f * proneT - 0.03f * kneelPeak + Math.abs(cSin) * 0.020f;
			float pRX = 87.2f * proneT + cCos * (in.holdingFirearm() ? 1.4f : 2.0f);
			float pRZ = cSin * (in.holdingFirearm() ? 8.2f : 9.8f);

			// Arms held clear of ground block: realistic military prone shooting (elbows planted low & forward) or low-crawl!
			float kick = Math.clamp(safe(in.fireKick01()), 0.0f, 1.0f);
			float aimPitchBias = Math.clamp(headPitch, -24.0f, 22.0f) * 0.48f;
			float rAU;
			float lAU;
			float rElb;
			float lElb;
			float rUY;
			float lUY;
			float rUZ = 10.0f + kneelPeak * 8.0f;
			float lUZ = -10.0f - kneelPeak * 8.0f;
			if (in.holdingFirearm()
				&& (in.actionKind() == Sector0Messages.BODY_ACTION_RELOAD_TAC
					|| in.actionKind() == Sector0Messages.BODY_ACTION_RELOAD_DRY
					|| (in.actionKind() >= Sector0Messages.BODY_ACTION_RELOAD_START
						&& in.actionKind() <= Sector0Messages.BODY_ACTION_RELOAD_CANCEL)
					|| in.actionKind() == Sector0Messages.BODY_ACTION_MAG_CHECK)) {
				// Prone reload: cannot reach under belly, so left hand detaches mag -> reaches to LEFT SIDE HIP POCKET
				// to stow old mag & pull fresh mag -> seats fresh mag back into magwell!
				float ap = Math.clamp(safe(in.actionProgress01()), 0.0f, 1.0f);
				boolean dry = in.actionKind() == Sector0Messages.BODY_ACTION_RELOAD_DRY
					|| in.actionKind() == Sector0Messages.BODY_ACTION_RELOAD_EMPTY_START;
				float magOutEnd = dry ? 0.32f : 0.44f;
				float magInEnd = dry ? 0.62f : 0.80f;
				rAU = -114.0f;
				rUY = -14.0f;
				rElb = 76.0f;
				if (ap < magOutEnd) {
					float u = ap / magOutEnd;
					float s = u * u * (3.0f - 2.0f * u);
					// Magwell -> sweep out & back to left hip/side pocket
					lAU = -132.0f + 92.0f * s;
					lUY = 18.0f - 56.0f * s;
					lUZ = -10.0f - 20.0f * s;
					lElb = 58.0f + 16.0f * s;
				} else if (ap < magInEnd) {
					float u = (ap - magOutEnd) / (magInEnd - magOutEnd);
					float s = u * u * (3.0f - 2.0f * u);
					// Pull fresh mag from left hip/side pocket -> forward into magwell
					lAU = -40.0f - 94.0f * s;
					lUY = -38.0f + 58.0f * s;
					lUZ = -30.0f + 20.0f * s;
					lElb = 74.0f - 18.0f * s;
				} else if (dry) {
					float u = (float) Math.sin(((ap - magInEnd) / Math.max(0.05f, 1.0f - magInEnd)) * Math.PI);
					lAU = -138.0f - 8.0f * u;
					lUY = 24.0f + 8.0f * u;
					lElb = 56.0f + 24.0f * u;
				} else {
					float u = (ap - magInEnd) / Math.max(0.05f, 1.0f - magInEnd);
					float s = u * u * (3.0f - 2.0f * u);
					lAU = -134.0f - 4.0f * s;
					lUY = 20.0f - 2.0f * s;
					lElb = 56.0f - 14.0f * s;
				}
			} else if (in.holdingFirearm() && !in.crawling()) {
				// Grounded military prone shooting posture: elbows tucked low near ground, forearms reaching forward into stock & handguard!
				rAU = (in.adsActive() ? -122.0f : -116.0f) + aimPitchBias - kick * 5.0f;
				lAU = (in.adsActive() ? -144.0f : -138.0f) + aimPitchBias - kick * 3.5f;
				rElb = (in.adsActive() ? 86.0f : 74.0f) + kick * 6.0f;
				lElb = (in.adsActive() ? 50.0f : 42.0f) + kick * 3.0f;
				rUY = -16.0f;
				lUY = 18.0f;
			} else if (in.holdingFirearm()) {
				// Active armed commando low-crawl: alternating shoulder-elbow pull synced with opposite frog-leg push!
				rAU = -124.0f - cSin * 20.0f;
				lAU = -132.0f + cSin * 22.0f;
				rElb = 78.0f + Math.max(0.0f, cCos) * 20.0f;
				lElb = 64.0f + Math.max(0.0f, -cCos) * 24.0f;
				rUY = -14.0f - cSin * 10.0f;
				lUY = 18.0f - cSin * 12.0f;
			} else {
				// Active unarmed commando low-crawl: full alternating arm reach & elbow pull across grass!
				rAU = -118.0f - cSin * 32.0f;
				lAU = -118.0f + cSin * 32.0f;
				rElb = 76.0f + Math.max(0.0f, cCos) * 34.0f;
				lElb = 76.0f + Math.max(0.0f, -cCos) * 34.0f;
				rUY = 8.0f - cSin * 14.0f;
				lUY = -8.0f - cSin * 14.0f;
				int proneAct = in.actionKind();
				if (proneAct == Sector0Messages.BODY_ACTION_PUNCH_AIR_R
					|| proneAct == Sector0Messages.BODY_ACTION_PUNCH_AIR_L
					|| proneAct == Sector0Messages.BODY_ACTION_PUNCH_HIT
					|| proneAct == Sector0Messages.BODY_ACTION_MINE_BLOCK) {
					float ap = Math.clamp(safe(in.actionProgress01()), 0.0f, 1.0f);
					float strike = (float) Math.sin(ap * Math.PI);
					boolean leftP = proneAct == Sector0Messages.BODY_ACTION_PUNCH_AIR_L;
					if (leftP) {
						lAU = -132.0f - 28.0f * strike;
						lElb = Math.max(16.0f, 76.0f - 54.0f * strike);
						lUY = 16.0f * strike;
					} else {
						rAU = -132.0f - 28.0f * strike;
						rElb = Math.max(16.0f, 76.0f - 54.0f * strike);
						rUY = -16.0f * strike;
					}
				}
			}

			// Authentic commando frog-leg low crawl: true external hip rotation (right +82 deg, left -82 deg)
			// keeps alternating thighs, knees, and boots gliding FLAT ON THE GRASS (Y ~ 0.12..0.21 m) —
			// NEVER kicking boots up into the sky and NEVER sinking underground!
			float pushR = Math.max(0.0f, -cSin);
			float pushL = Math.max(0.0f, cSin);
			float baseKnee = 8.0f + kneelPeak * 70.0f + kneeTuck * 86.0f;
			float rCrawlKnee = pushR * 64.0f + Math.max(0.0f, shuffle) * 18.0f;
			float lCrawlKnee = pushL * 64.0f + Math.max(0.0f, -shuffle) * 18.0f;
			float rLegHip = -4.0f - pushR * 36.0f - kneeTuck * 32.0f;
			float lLegHip = -4.0f - pushL * 36.0f - kneeTuck * 32.0f;
			float rLegRotY = 89.0f;
			float lLegRotY = -89.0f;
			float rLegSplay = 1.5f;
			float lLegSplay = -1.5f;

			// Authentic prone torso & head posture (in prone pelvis space: rotZ = horizontal snake yaw, rotY = shoulder roll!):
			// Negative rotZ blades right shoulder back & advances left shoulder forward for clean handguard reach!
			float proneTorRX = (in.holdingFirearm() && !in.crawling())
				? ((in.adsActive() ? -6.5f : -3.5f) * proneT + kneelPeak * 14.0f - kick * 2.0f)
				: (-2.5f * proneT + Math.abs(cSin) * 3.2f + kneelPeak * 14.0f - kick * 2.0f);
			float proneTorYaw = (in.holdingFirearm() && !in.crawling())
				? (in.adsActive() ? 10.0f : 7.0f)
				: (in.holdingFirearm() ? (cSin * 12.0f) : (cSin * 14.0f));
			float proneTorRoll = (in.holdingFirearm() && !in.crawling())
				? (in.adsActive() ? -18.0f : -14.0f)
				: (in.holdingFirearm() ? (-13.0f - cSin * 9.5f) : (-cSin * 12.0f));
			float proneHeadRoll = (in.holdingFirearm() && !in.crawling())
				? (in.adsActive() ? 10.0f : 8.0f)
				: (-headYaw * 0.22f - cSin * 6.5f);
			float proneHeadYaw = (in.holdingFirearm() && !in.crawling())
				? (headYaw * 0.62f - (in.adsActive() ? 8.0f : 5.0f))
				: (headYaw * 0.65f - (in.holdingFirearm() ? (cSin * 9.0f) : (cSin * 11.0f)));
			float proneHeadPitch = (in.holdingFirearm() && !in.crawling() && in.adsActive())
				? (-58.0f * proneT + Math.clamp(headPitch, -20.0f, 18.0f))
				: (-64.0f * proneT + cCos * 3.2f + Math.clamp(headPitch, -24.0f, 24.0f));
			return new Pose11(
				new BonePose(pX, pY, 0.0f, pRX, 0.0f, pRZ),
				BonePose.rot(proneTorRX, proneTorYaw, proneTorRoll),
				BonePose.rot(proneHeadPitch, proneHeadYaw, proneHeadRoll),
				BonePose.rot(rAU, rUY, rUZ),
				BonePose.flex(rElb + kneelPeak * 14.0f),
				BonePose.rot(lAU, lUY, lUZ),
				BonePose.flex(lElb + kneelPeak * 14.0f),
				BonePose.rot(rLegHip, rLegRotY, rLegSplay),
				BonePose.flex(Math.min(MAX_JOINT_FLEX_DEG, baseKnee + rCrawlKnee)),
				BonePose.rot(lLegHip, lLegRotY, lLegSplay),
				BonePose.flex(Math.min(MAX_JOINT_FLEX_DEG, baseKnee + lCrawlKnee))
			);
		}

		// 4) Upright locomotion (Walk / Sprint / TacSprint / Crouch / Airborne / Limp)
		if (in.airborne()) {
			// Dynamic athletic jump/airborne pose (never a frozen statue!): continuous launch/apex/brace cycle
			float airWave = (float) Math.sin(t * 7.2f + phase * 0.45f);
			float airCos = (float) Math.cos(t * 7.2f + phase * 0.45f);
			float fwdBias = Math.min(1.0f, speed * 1.15f);
			pelY = 0.05f + 0.025f * airCos;
			pelRZ = airWave * 2.8f;
			torRX = 10.0f + 5.0f * fwdBias + 3.5f * airWave;
			rLegUX = -32.0f - 12.0f * fwdBias + 14.0f * airWave;
			rKnee = 64.0f + 18.0f * Math.max(0.0f, -airWave);
			lLegUX = 10.0f - 14.0f * airWave;
			lKnee = 42.0f + 18.0f * Math.max(0.0f, airWave);
			if (!in.holdingFirearm()) {
				rArmUX = -14.0f - 8.0f * airWave;
				rArmUY = -10.0f;
				rArmUZ = 6.0f + 2.0f * airCos;
				rElbow = 26.0f + 10.0f * Math.max(0.0f, airWave);
				lArmUX = -12.0f + 8.0f * airWave;
				lArmUY = 10.0f;
				lArmUZ = -6.0f - 2.0f * airCos;
				lElbow = 26.0f + 10.0f * Math.max(0.0f, -airWave);
			}
		} else if (speed > 0.04f) {
			float sprintFactor = in.tacSprinting() ? 1.35f : (in.sprinting() ? 1.18f : 1.0f);
			float strideAmt = Math.clamp(speed * sprintFactor, 0.0f, 1.45f);
			float thighSwing = 38.0f * strideAmt;
			rLegUX = -sinW * thighSwing;
			lLegUX = sinW * thighSwing;
			// Authentic knee cycle: high bend on rear recovery lift, softer cushion on front foot strike
			rKnee = 8.0f + Math.max(0.0f, cosW) * 58.0f * Math.min(1.15f, strideAmt) + Math.max(0.0f, -sinW) * 16.0f;
			lKnee = 8.0f + Math.max(0.0f, -cosW) * 58.0f * Math.min(1.15f, strideAmt) + Math.max(0.0f, sinW) * 16.0f;

			pelY = -Math.abs(sinW) * 0.032f * Math.min(1.2f, strideAmt);
			pelRZ = sinW * 3.4f * Math.min(1.2f, strideAmt);
			// Positive torRY twists left shoulder forward (-Z) when left arm & right leg swing forward (sinW > 0).
			torRY = sinW * 6.5f * Math.min(1.2f, strideAmt);

			if (in.tacSprinting()) {
				torRX = 25.0f;
			} else if (in.sprinting()) {
				torRX = 21.5f;
			} else {
				torRX = 6.5f * Math.min(1.0f, speed);
			}

			if (!in.holdingFirearm()) {
				float moveBlend = Math.clamp((speed - 0.04f) / 0.26f, 0.0f, 1.0f);
				float yawScale = moveBlend * Math.min(1.15f, 0.75f + 0.35f * strideAmt);
				rArmUX = sinW * 34.0f * strideAmt;
				lArmUX = -sinW * 34.0f * strideAmt;
				// Upper arms clear ribs/vest gently while shoulders rotate inward on forward swing so forearms angle toward midline.
				float runSplay = 6.5f - 0.7f * moveBlend;
				rArmUZ = runSplay;
				lArmUZ = -runSplay;
				rArmUY = (-6.0f + 10.0f * sinW) * yawScale;
				lArmUY = (6.0f + 10.0f * sinW) * yawScale;
				rElbow = 20.0f + Math.max(0.0f, -sinW) * 44.0f * Math.min(1.1f, strideAmt);
				lElbow = 20.0f + Math.max(0.0f, sinW) * 44.0f * Math.min(1.1f, strideAmt);
			}
		}

		// Crouch posture (~66 deg knee flexion & exact floor-flush pelvis height: 0.375*(cos34 + cos32) = 0.629 m -> pelY = -0.12 m)
		if (in.crouching()) {
			pelY -= 0.12f;
			torRX = Math.max(torRX, 22.0f);
			rLegUX -= 34.0f;
			lLegUX -= 34.0f;
			rKnee = Math.max(rKnee, 66.0f);
			lKnee = Math.max(lKnee, 66.0f);
		}

		// Weighted landing shock-absorption animation (unified 1P + 3P): pelvis drop, knee flexion, torso dip & arm balance
		float landC = !in.airborne() ? Math.clamp(safe(in.landingCompression01()), 0.0f, 1.0f) : 0.0f;
		if (landC > 0.005f) {
			float crouchRoom = in.crouching() ? 0.55f : 1.0f;
			pelY -= 0.23f * landC * crouchRoom;
			torRX += 17.0f * landC * crouchRoom;
			rLegUX -= 28.0f * landC * crouchRoom;
			lLegUX -= 26.0f * landC * crouchRoom;
			rKnee = Math.min(MAX_JOINT_FLEX_DEG, rKnee + 48.0f * landC * crouchRoom);
			lKnee = Math.min(MAX_JOINT_FLEX_DEG, lKnee + 46.0f * landC * crouchRoom);
			if (!in.holdingFirearm()) {
				rArmUX -= 14.0f * landC;
				lArmUX -= 14.0f * landC;
				rArmUZ += 10.5f * landC;
				lArmUZ -= 10.5f * landC;
				rElbow = Math.min(MAX_JOINT_FLEX_DEG, rElbow + 24.0f * landC);
				lElbow = Math.min(MAX_JOINT_FLEX_DEG, lElbow + 24.0f * landC);
			}
		}

		// Asymmetric Limp overlay (1=Left, 2=Right, 3=Both)
		if (in.limpMode() > 0 && speed > 0.04f) {
			float limpWave = Math.max(0.0f, sinW);
			if (in.limpMode() == 1 || in.limpMode() == 3) {
				pelY -= 0.055f * limpWave;
				pelRZ -= 7.5f * limpWave;
				lKnee = Math.max(lKnee, 36.0f);
				lLegUX *= 0.62f;
			}
			if (in.limpMode() == 2 || in.limpMode() == 3) {
				pelY -= 0.055f * Math.max(0.0f, -sinW);
				pelRZ += 7.5f * Math.max(0.0f, -sinW);
				rKnee = Math.max(rKnee, 36.0f);
				rLegUX *= 0.62f;
			}
		}

		// 5) Firearm upper-body grip, ADS shoulder cant, Sprint/TacSprint carry & discrete 3P actions!
		// Coordinate sign reminder: +rotY turns right (right shoulder back), -rotY turns left (inward for right arm), +rotY turns right (inward for left arm).
		if (in.holdingFirearm()) {
			float kick = Math.clamp(safe(in.fireKick01()), 0.0f, 1.0f);
			boolean pistolStance = in.holdingPistol();
			if (in.adsActive() && !in.sprinting() && !in.tacSprinting()) {
				if (pistolStance) {
					// Squared two-handed Isosceles handgun stance: level head (0 cant), extended forward reach!
					torRX += 3.0f;
					torRY += 4.0f;
					headRY += -3.5f;
					rArmUX = -88.0f + headPitch * 0.85f - kick * 9.5f;
					rArmUY = -10.0f;
					rArmUZ = -2.0f;
					rElbow = 8.0f + kick * 8.0f;
					lArmUX = -88.0f + headPitch * 0.85f - kick * 9.0f;
					lArmUY = 12.0f;
					lArmUZ = 2.0f;
					lElbow = 8.0f + kick * 8.0f;
				} else {
					// Authentic ~28 deg bladed rifleman ADS stance: pulls right shoulder back for flush buttstock pocket
					// and brings left shoulder forward so left hand reaches handguard cleanly without stretching/floating!
					torRX += 5.0f;
					torRY += 28.0f;
					headRY += -26.0f;
					headRZ += -10.5f;
					rArmUX = -28.0f + headPitch * 0.72f - kick * 6.5f;
					rArmUY = -38.0f;
					rArmUZ = -2.0f;
					rElbow = 92.0f + kick * 8.0f;
					lArmUX = -72.0f + headPitch * 0.72f - kick * 5.0f;
					lArmUY = 24.0f;
					lArmUZ = 2.0f;
					lElbow = 24.0f;
				}
			} else if (in.sprinting() || in.tacSprinting()) {
				// Always low-ready athletic carry across chest — bladed torso keeps left hand firmly on handguard!
				float sway = sinW * 5.0f;
				torRY += pistolStance ? 8.0f : 16.0f;
				headRY += pistolStance ? -7.0f : -14.0f;
				rArmUX = -18.0f + sway;
				rArmUY = -34.0f;
				rArmUZ = 2.0f;
				rElbow = 78.0f;
				lArmUX = -46.0f + sway;
				lArmUY = 36.0f;
				lArmUZ = -2.0f;
				lElbow = 52.0f;
			} else if (pistolStance) {
				// Squared combat-ready two-handed extended handgun stance (outstretched arms, no rifleman twist)
				torRY += 4.0f;
				headRY += -3.5f;
				rArmUX = -72.0f + headPitch * 0.65f - kick * 10.0f;
				rArmUY = -12.0f;
				rArmUZ = -2.0f;
				rElbow = 20.0f + kick * 10.0f;
				lArmUX = -72.0f + headPitch * 0.65f - kick * 9.0f;
				lArmUY = 14.0f;
				lArmUZ = 2.0f;
				lElbow = 20.0f + kick * 10.0f;
			} else {
				// Bladed combat-ready hipfire stance (+22 deg torso): seats buttstock cleanly on front of right shoulder
				// while advancing left shoulder forward so left hand ALWAYS grips the handguard solidly!
				torRY += 22.0f;
				headRY += -20.0f;
				rArmUX = -20.0f + headPitch * 0.55f - kick * 8.0f;
				rArmUY = -22.0f;
				rArmUZ = -2.0f;
				rElbow = 82.0f + kick * 10.0f;
				lArmUX = -58.0f + headPitch * 0.55f - kick * 6.0f;
				lArmUY = 32.0f;
				lArmUZ = 2.0f;
				lElbow = 26.0f;
			}
			torRX -= kick * 4.5f;

			// Discrete 3P synchronized actions (0x39 action_kind)
			float ap = Math.clamp(safe(in.actionProgress01()), 0.0f, 1.0f);
			float arch = (float) Math.sin(ap * Math.PI);
			switch (in.actionKind()) {
				case Sector0Messages.BODY_ACTION_HOLSTER -> {
					rArmUX = -58.0f + 52.0f * ap;
					rArmUY = -26.0f * (1.0f - ap);
					rArmUZ = -14.0f * ap;
					rElbow = 54.0f - 28.0f * ap;
					lArmUX = -58.0f + 46.0f * ap;
					lArmUY = 34.0f * (1.0f - ap);
					lElbow = 50.0f - 28.0f * ap;
				}
				case Sector0Messages.BODY_ACTION_DRAW -> {
					float inv = 1.0f - ap;
					rArmUX += 48.0f * inv;
					rElbow -= 22.0f * inv;
					lArmUX += 42.0f * inv;
				}
				case Sector0Messages.BODY_ACTION_DRAW_FIRST -> {
					if (ap < 0.45f) {
						float u = 1.0f - (ap / 0.45f);
						rArmUX += 52.0f * u;
						lArmUX += 42.0f * u;
					} else {
						float rack = (float) Math.sin(((ap - 0.45f) / 0.55f) * Math.PI);
						torRZ -= 8.0f * rack;
						lArmUX = -76.0f;
						lArmUY = 42.0f;
						lElbow = 88.0f + 16.0f * rack;
					}
				}
				case Sector0Messages.BODY_ACTION_RELOAD_TAC,
					Sector0Messages.BODY_ACTION_RELOAD_DRY,
					Sector0Messages.BODY_ACTION_RELOAD_START,
					Sector0Messages.BODY_ACTION_RELOAD_EMPTY_START,
					Sector0Messages.BODY_ACTION_RELOAD_LOOP,
					Sector0Messages.BODY_ACTION_RELOAD_END,
					Sector0Messages.BODY_ACTION_RELOAD_CANCEL -> {
					boolean dry = in.actionKind() == Sector0Messages.BODY_ACTION_RELOAD_DRY
						|| in.actionKind() == Sector0Messages.BODY_ACTION_RELOAD_EMPTY_START;
					torRZ -= 9.0f * arch;
					rArmUX = -62.0f;
					rArmUY = -24.0f;
					rElbow = 64.0f;
					if (ap < 0.36f) {
						// Left hand detaches spent mag -> stows down onto front-left waist/belt pouch on body!
						float u = ap / 0.36f;
						float s = u * u * (3.0f - 2.0f * u);
						lArmUX = -54.0f + 36.0f * s;
						lArmUY = 36.0f - 10.0f * s;
						lArmUZ = -4.0f * s;
						lElbow = 72.0f + 42.0f * s;
					} else if (ap < 0.72f) {
						// Pull fresh mag from front-left waist/belt pouch -> seat smoothly up into magwell!
						float u = (ap - 0.36f) / 0.36f;
						float s = u * u * (3.0f - 2.0f * u);
						lArmUX = -18.0f - 44.0f * s;
						lArmUY = 26.0f + 12.0f * s;
						lArmUZ = -4.0f * (1.0f - s);
						lElbow = 114.0f - 36.0f * s;
					} else if (dry) {
						// Charging handle rack / bolt-catch slap
						float u = (float) Math.sin(((ap - 0.72f) / 0.28f) * Math.PI);
						lArmUX = -76.0f;
						lArmUY = 42.0f;
						lElbow = 84.0f + 20.0f * u;
					} else {
						// Return smoothly to forward handguard
						float u = (ap - 0.72f) / 0.28f;
						lArmUX = -62.0f + 4.0f * u;
						lArmUY = 38.0f - 6.0f * u;
						lElbow = 78.0f - 50.0f * u;
					}
				}
				case Sector0Messages.BODY_ACTION_MAG_CHECK, Sector0Messages.BODY_ACTION_INSPECT -> {
					torRZ -= 10.0f * arch;
					rArmUX = -70.0f;
					rArmUY = -28.0f - 8.0f * arch;
					rElbow = 72.0f;
					lArmUX = -66.0f;
					lArmUY = 38.0f;
					lElbow = 82.0f + 12.0f * arch;
				}
				case Sector0Messages.BODY_ACTION_CUSTOMIZE -> {
					// Tilt rifle naturally across chest while inspecting & swapping modular attachments
					torRY += 8.0f;
					torRZ -= 8.0f * Math.max(0.45f, arch);
					headRX = Math.min(75.0f, headRX + 14.0f);
					rArmUX = -54.0f;
					rArmUY = -30.0f;
					rElbow = 84.0f;
					lArmUX = -60.0f + 8.0f * arch;
					lArmUY = 38.0f;
					lElbow = 88.0f + 12.0f * arch;
				}
				case Sector0Messages.BODY_ACTION_MELEE_BASH -> {
					// Anticipation windup -> explosive diagonal forward thrust -> recover
					float wind = ap < 0.28f ? (ap / 0.28f) : 0.0f;
					float thrust = (ap >= 0.28f && ap < 0.58f) ? (float) Math.sin(((ap - 0.28f) / 0.30f) * Math.PI) : 0.0f;
					torRY += 24.0f * wind - 36.0f * thrust;
					torRX += 12.0f * thrust;
					rArmUX = -64.0f + 22.0f * wind - 26.0f * thrust;
					rArmUY = -24.0f;
					rElbow = 74.0f + 26.0f * wind - 44.0f * thrust;
					lArmUX = -62.0f + 18.0f * wind - 28.0f * thrust;
					lArmUY = 36.0f;
					lElbow = 78.0f + 22.0f * wind - 44.0f * thrust;
				}
				case Sector0Messages.BODY_ACTION_FIRE_MODE, Sector0Messages.BODY_ACTION_TAC_TOGGLE -> {
					lElbow += 16.0f * arch;
					torRZ -= 4.0f * arch;
				}
				default -> {}
			}
		} else {
			if (in.holdingItemRight()) {
				rArmUX = Math.min(rArmUX, -16.0f);
				rArmUY = -14.0f;
				rElbow = Math.max(rElbow, 58.0f);
			}
			if (in.holdingItemLeft()) {
				lArmUX = Math.min(lArmUX, -16.0f);
				lArmUY = 14.0f;
				lElbow = Math.max(lElbow, 58.0f);
			}
		}

		// 3-move unified 1P=3P Parkour animations (1B close mantle, 1B standalone vault, 2B wall climb)
		// Sign reminder: armUX = -45 deg reaches forward-DOWN onto waist-high block top; elbow = +18..28 deg bends slightly
		// forward (NEVER sum |armUX| + elbow > 130 deg during 1B mantle/vault or forearms stick up over the head!).
		int pkAct = in.actionKind();
		if (pkAct == Sector0Messages.BODY_ACTION_MANTLE_1B
			|| pkAct == Sector0Messages.BODY_ACTION_VAULT_1B
			|| pkAct == Sector0Messages.BODY_ACTION_CLIMB_2B) {
			float p = Math.clamp(safe(in.actionProgress01()), 0.0f, 1.0f);
			float arch = (float) Math.sin(p * Math.PI);
			if (pkAct == Sector0Messages.BODY_ACTION_MANTLE_1B) {
				// Phase 1 (0..0.45): plant both palms DOWN ONTO the 1-block top edge;
				// Phase 2 (0.45..1.0): press downward off the block while right knee hikes onto top!
				float plant = Math.clamp(p / 0.40f, 0.0f, 1.0f);
				float push = Math.clamp((p - 0.38f) / 0.62f, 0.0f, 1.0f);
				float pushSmooth = push * push * (3.0f - 2.0f * push);
				torRX = 22.0f * arch;
				headRX = Math.clamp(headPitch * 0.45f + 12.0f * arch, -45.0f, 55.0f);
				float armPlant = -54.0f * plant * (1.0f - pushSmooth * 0.72f) - 10.0f * (1.0f - pushSmooth);
				float elbPlant = 16.0f + 14.0f * (float) Math.sin(p * Math.PI) * (1.0f - pushSmooth * 0.45f);
				rArmUX = armPlant;
				rArmUY = -10.0f;
				rArmUZ = 8.0f * arch;
				rElbow = elbPlant;
				lArmUX = armPlant - 4.0f * (1.0f - pushSmooth);
				lArmUY = 10.0f;
				lArmUZ = -8.0f * arch;
				lElbow = elbPlant;
				rLegUX = -68.0f * arch;
				rKnee = 96.0f * arch;
				lLegUX = 18.0f * arch;
				lKnee = 34.0f * arch;
			} else if (pkAct == Sector0Messages.BODY_ACTION_VAULT_1B) {
				// True lateral Speed Vault: pelvis drops & tilts LEFT (+rotZ) directly over planted left palm
				// (keeping left shoulder <= 0.74 m from block top -> zero IK detachment!) while legs scissor
				// horizontally to the RIGHT (+X) and free right arm sweeps outward for athletic counterbalance!
				float vaultBell = (float) Math.pow(Math.sin(p * Math.PI), 0.85);
				float push = Math.clamp((p - 0.32f) / 0.68f, 0.0f, 1.0f);
				float pushSmooth = push * push * (3.0f - 2.0f * push);
				pelX = 0.20f * vaultBell;
				pelY = -0.24f * vaultBell;
				pelRX = 24.0f * vaultBell;
				pelRY = -22.0f * vaultBell;
				pelRZ = 46.0f * vaultBell;
				torRX = 12.0f * vaultBell;
				torRY = 20.0f * vaultBell;
				torRZ = 8.0f * vaultBell;
				headRX = Math.clamp(headPitch * 0.35f + 6.0f * vaultBell, -45.0f, 48.0f);
				headRY = -8.0f * vaultBell;
				headRZ = -36.0f * vaultBell;
				lArmUX = -48.0f * (1.0f - 0.58f * pushSmooth) - 8.0f;
				lArmUY = 6.0f;
				lArmUZ = -16.0f * vaultBell;
				lElbow = 16.0f + 12.0f * vaultBell;
				rArmUX = -20.0f * (1.0f - pushSmooth) + 26.0f * pushSmooth;
				rArmUY = -12.0f;
				rArmUZ = 36.0f * vaultBell;
				rElbow = 38.0f + 10.0f * vaultBell;
				rLegUX = -48.0f * vaultBell;
				rLegUZ = 26.0f * vaultBell;
				rKnee = 58.0f * vaultBell;
				lLegUX = -22.0f * vaultBell;
				lLegUZ = 18.0f * vaultBell;
				lKnee = 94.0f * vaultBell;
			} else {
				// CLIMB_2B (weighty 0.92 s 3-phase pull-up over 2-block wall, >= 0.38 m outside face):
				// Phase 1 (0..0.28): reach overhead & hook fingers onto top rim while knees press toward wall;
				// Phase 2 (0.28..0.66): heavy pull-up drawing elbows down & OUTWARD (+-22 deg) past ribs;
				// Phase 3 (0.66..1.00): plant palms ONTO top & hike lead right knee (-78 / 108 deg) onto ledge!
				float grab = Math.clamp(p / 0.28f, 0.0f, 1.0f);
				float heave = Math.clamp((p - 0.26f) / 0.40f, 0.0f, 1.0f);
				float heaveSmooth = heave * heave * (3.0f - 2.0f * heave);
				float press = Math.clamp((p - 0.64f) / 0.36f, 0.0f, 1.0f);
				float pressSmooth = press * press * (3.0f - 2.0f * press);
				float hookPeak = (float) Math.sin(pressSmooth * Math.PI);

				pelRX = 10.0f * (float) Math.sin(heaveSmooth * Math.PI);
				torRX = 8.0f * grab + 20.0f * (float) Math.sin(heaveSmooth * Math.PI) + 16.0f * (1.0f - pressSmooth) * heaveSmooth;
				headRX = -22.0f * (1.0f - heaveSmooth) + 14.0f * heaveSmooth * (1.0f - pressSmooth);

				float armPitch;
				float elb;
				if (p < 0.28f) {
					armPitch = -84.0f - 48.0f * grab;
					elb = 20.0f + 16.0f * grab;
				} else if (p < 0.66f) {
					armPitch = -132.0f + 86.0f * heaveSmooth;
					elb = 36.0f + 42.0f * (float) Math.sin(heaveSmooth * Math.PI) - 10.0f * heaveSmooth;
				} else {
					armPitch = -46.0f + 32.0f * pressSmooth;
					elb = 26.0f - 12.0f * pressSmooth;
				}
				float pullFlare = 22.0f * (float) Math.sin(heaveSmooth * Math.PI);
				rArmUX = armPitch;
				rArmUY = -8.0f;
				rArmUZ = 8.0f * (1.0f - pressSmooth) + pullFlare;
				rElbow = Math.clamp(elb, 12.0f, 82.0f);
				lArmUX = armPitch - 4.0f * (1.0f - heaveSmooth);
				lArmUY = 8.0f;
				lArmUZ = -8.0f * (1.0f - pressSmooth) - pullFlare;
				lElbow = Math.clamp(elb, 12.0f, 82.0f);

				float kick = (float) Math.sin(p * Math.PI * 2.2f);
				rLegUX = -36.0f * (1.0f - pressSmooth) - 78.0f * hookPeak + 12.0f * kick * (1.0f - pressSmooth);
				rKnee = Math.clamp(64.0f * (1.0f - pressSmooth) + 108.0f * hookPeak + 14.0f * Math.max(0.0f, kick), 0.0f, 120.0f);
				lLegUX = -32.0f * (1.0f - pressSmooth) + 22.0f * hookPeak - 12.0f * kick * (1.0f - pressSmooth);
				lKnee = Math.clamp(58.0f * (1.0f - pressSmooth) + 28.0f * hookPeak + 14.0f * Math.max(0.0f, -kick), 0.0f, 115.0f);
			}
		} else if (!in.holdingFirearm()
			&& (pkAct == Sector0Messages.BODY_ACTION_PUNCH_AIR_R
				|| pkAct == Sector0Messages.BODY_ACTION_PUNCH_AIR_L
				|| pkAct == Sector0Messages.BODY_ACTION_PUNCH_HIT
				|| pkAct == Sector0Messages.BODY_ACTION_MINE_BLOCK)) {
			// Unified 1P=3P unarmed combat & block-mining animations:
			// crisp alternating air jab/cross, heavy hit-stop NPC/player impact strike, and rhythmic block-breaking chop!
			float p = Math.clamp(safe(in.actionProgress01()), 0.0f, 1.0f);
			float aimP = Math.clamp(headPitch, -55.0f, 65.0f);
			if (pkAct == Sector0Messages.BODY_ACTION_PUNCH_AIR_R || pkAct == Sector0Messages.BODY_ACTION_PUNCH_AIR_L) {
				boolean leftPunch = pkAct == Sector0Messages.BODY_ACTION_PUNCH_AIR_L;
				float side = leftPunch ? -1.0f : 1.0f;
				float wind = p < 0.18f ? (p / 0.18f) : Math.max(0.0f, 1.0f - (p - 0.18f) / 0.14f);
				float drive;
				if (p < 0.16f) {
					drive = 0.0f;
				} else if (p < 0.42f) {
					float u = (p - 0.16f) / 0.26f;
					drive = (float) Math.sin(u * Math.PI * 0.5f);
				} else {
					float u = (p - 0.42f) / 0.58f;
					float smooth = u * u * (3.0f - 2.0f * u);
					drive = 1.0f - smooth;
				}
				torRY += side * (10.0f * wind - 20.0f * drive);
				torRX += 5.0f * drive;
				float punchUX = -36.0f * wind + (-96.0f + aimP * 0.72f) * drive;
				float punchUY = side * (-19.0f * drive);
				float punchUZ = side * (-10.0f * wind + 6.0f * drive);
				float punchElb = 92.0f * wind + 14.0f * drive + 24.0f * (1.0f - Math.max(wind, drive));
				// Opposite guard hand stays raised cleanly near chest/chin
				float guardUX = -48.0f * Math.max(wind, drive);
				float guardUY = -side * 16.0f * Math.max(wind, drive);
				float guardElb = 84.0f * Math.max(wind, drive) + 18.0f;
				if (leftPunch) {
					lArmUX = punchUX;
					lArmUY = punchUY;
					lArmUZ = punchUZ;
					lElbow = punchElb;
					rArmUX = Math.min(rArmUX, guardUX);
					rArmUY = guardUY;
					rElbow = Math.max(rElbow, guardElb);
				} else {
					rArmUX = punchUX;
					rArmUY = punchUY;
					rArmUZ = punchUZ;
					rElbow = punchElb;
					lArmUX = Math.min(lArmUX, guardUX);
					lArmUY = guardUY;
					lElbow = Math.max(lElbow, guardElb);
				}
			} else if (pkAct == Sector0Messages.BODY_ACTION_PUNCH_HIT) {
				// Heavy living-target punch: deep windup -> driving cross impact -> distinct hit-stop & knuckle recoil!
				float wind = p < 0.18f ? (p / 0.18f) : Math.max(0.0f, 1.0f - (p - 0.18f) / 0.12f);
				float impactDrive;
				float recoilBounce = 0.0f;
				if (p < 0.16f) {
					impactDrive = 0.0f;
				} else if (p < 0.34f) {
					float u = (p - 0.16f) / 0.18f;
					impactDrive = (float) Math.sin(u * Math.PI * 0.5f);
				} else if (p < 0.54f) {
					// Physical contact arrest + sharp knuckle shock rebound!
					float u = (p - 0.34f) / 0.20f;
					impactDrive = 1.0f - 0.18f * u;
					recoilBounce = (float) Math.sin(u * Math.PI);
				} else {
					float u = (p - 0.54f) / 0.46f;
					float smooth = u * u * (3.0f - 2.0f * u);
					impactDrive = 0.82f * (1.0f - smooth);
				}
				torRY += 16.0f * wind - 24.0f * impactDrive;
				torRX += 10.0f * impactDrive - 3.5f * recoilBounce;
				torRZ += -7.0f * impactDrive;
				rArmUX = -28.0f * wind + (-94.0f + aimP * 0.76f) * impactDrive + 18.0f * recoilBounce;
				rArmUY = -24.0f * impactDrive;
				rArmUZ = -18.0f * wind - 12.0f * recoilBounce;
				rElbow = Math.clamp(104.0f * wind + 24.0f * impactDrive + 42.0f * recoilBounce + 16.0f, 14.0f, 126.0f);
				lArmUX = -54.0f * Math.max(wind, impactDrive);
				lArmUY = 20.0f * Math.max(wind, impactDrive);
				lElbow = Math.max(lElbow, 92.0f * Math.max(wind, impactDrive));
			} else {
				// BODY_ACTION_MINE_BLOCK: rhythmic downward/forward block-breaking strike loop kept cleanly inside 1P viewport
				float lift = p < 0.30f ? (float) Math.sin((p / 0.30f) * Math.PI * 0.5f) : Math.max(0.0f, 1.0f - (p - 0.30f) / 0.22f);
				float chop;
				if (p < 0.28f) {
					chop = 0.0f;
				} else if (p < 0.62f) {
					float u = (p - 0.28f) / 0.34f;
					chop = (float) Math.sin(u * Math.PI);
				} else {
					chop = 0.0f;
				}
				float rest = Math.max(0.0f, 1.0f - Math.max(lift, chop));
				torRX += -4.0f * lift + 8.5f * chop;
				torRY += 10.0f * lift - 10.0f * chop;
				rArmUX = (-104.0f + aimP * 0.65f) * lift
					+ (-76.0f + aimP * 0.72f) * chop
					+ (-64.0f + aimP * 0.45f) * rest;
				rArmUY = -18.0f * lift - 26.0f * chop - 16.0f * rest;
				rArmUZ = -8.0f * lift + 4.0f * chop;
				rElbow = Math.clamp(64.0f * lift + 40.0f * chop + 52.0f * rest, 24.0f, 104.0f);
				lArmUX = Math.min(lArmUX, -28.0f * Math.max(lift, chop));
				lArmUY = 12.0f * Math.max(lift, chop);
				lElbow = Math.max(lElbow, 52.0f * Math.max(lift, chop));
			}
		}

		return new Pose11(
			new BonePose(safe(pelX), safe(pelY), safe(pelZ), safe(pelRX), safe(pelRY), safe(pelRZ)),
			BonePose.rot(torRX, torRY, torRZ),
			BonePose.rot(headRX, headRY, headRZ),
			BonePose.rot(rArmUX, rArmUY, rArmUZ),
			BonePose.flex(rElbow),
			BonePose.rot(lArmUX, lArmUY, lArmUZ),
			BonePose.flex(lElbow),
			BonePose.rot(rLegUX, rLegUY, rLegUZ),
			BonePose.flex(rKnee),
			BonePose.rot(lLegUX, lLegUY, lLegUZ),
			BonePose.flex(lKnee)
		);
	}

	private static float safe(float v) {
		return Float.isFinite(v) ? v : 0.0f;
	}
}
