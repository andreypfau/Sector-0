package com.sector0.client.vfx;

import com.sector0.client.input.VehicleCollisionHelper.WorldObb;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcEntry;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.RagdollNpcClientState;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.state.VehicleClientEntity;
import java.util.ArrayList;
import java.util.Collection;
import java.util.HashSet;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.OptionalDouble;
import java.util.Set;
import java.util.function.IntPredicate;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Manages smooth interpolated rendering, unconditionally stable 7-node Position-Based Dynamics
 * (PBD) 6-part articulated humanoid ragdolls, tank-shove leaning, 4-stage procedural get-up
 * recovery, track crushing with head explosion, hollow torn-open torso cavities, severed
 * tumbling limbs with blood drag trails, crimson gibs, and growing blood pools.
 */
public final class RagdollNpcManager {
	public static final int BIT_HEAD = 1 << BodyZone.HEAD.wireTag();
	public static final int BIT_THORAX = 1 << BodyZone.THORAX.wireTag();
	public static final int BIT_STOMACH = 1 << BodyZone.STOMACH.wireTag();
	public static final int BIT_LEFT_ARM = 1 << BodyZone.LEFT_ARM.wireTag();
	public static final int BIT_RIGHT_ARM = 1 << BodyZone.RIGHT_ARM.wireTag();
	public static final int BIT_LEFT_LEG = 1 << BodyZone.LEFT_LEG.wireTag();
	public static final int BIT_RIGHT_LEG = 1 << BodyZone.RIGHT_LEG.wireTag();
	public static final int BIT_OBLITERATED = 0x80;
	public static final int MASK_TORSO_CAVITY = BIT_THORAX | BIT_STOMACH;

	public static final float MAX_LEAN_RAD = 0.85f;
	public static final float CRUSH_SCALE_THICK = 0.24f;
	public static final float CRUSH_SCALE_WIDE = 1.32f;

	private static final float GRAVITY_MPS2 = 9.81f;
	private static final float MAX_NODE_SPEED_MPS = 12.0f;
	private static final float MAX_GIB_SPEED_MPS = 24.0f;
	private static final float TELEPORT_SNAP_DIST_M = 6.0f;
	private static final float UNDER_TANK_CLEARANCE_Y = 0.34f;
	private static final float BLOOD_GROUND_EPS = 0.022f;
	private static final int PBD_SUBSTEPS = 4;
	private static final int PBD_CONSTRAINT_ITERS = 6;
	private static final int PBD_SEPARATION_ITERS = 2;
	private static final double FLOOR_PROBE_HEADROOM_M = 0.18;
	private static final float SLEEP_HYSTERESIS_S = 0.35f;

	private static final int[][] NPC_BONE_PAIRS = {
		{0, 1}, {1, 2}, {1, 3}, {1, 4}, {0, 5}, {0, 6}
	};
	private static final double[] NPC_BONE_MID_CLEARANCE = {
		0.17, 0.17, 0.12, 0.12, 0.13, 0.13
	};
	// Horizontal wall padding matching multi-box torso (0.48 m wide) & helmet (0.48 m wide) so boxes never visually clip into brick walls!
	private static final double[] NPC_WALL_CLEARANCE_XZ = {
		0.24, 0.28, 0.26, 0.15, 0.15, 0.15, 0.15
	};

	// Soldier proportions (total standing height ~1.90 m, feet planted cleanly at y = pos.y).
	private static final float LEG_LEN = 0.72f;
	private static final float TORSO_LEN = 0.72f;
	private static final float ARM_LEN = 0.68f;
	private static final float HEAD_SIZE = 0.46f;
	private static final float HIP_HALF_X = 0.125f;
	private static final float SHOULDER_HALF_X = 0.35f;
	private static final float HIP_Y = LEG_LEN;                  // 0.72 m
	private static final float TORSO_CENTER_Y = HIP_Y + 0.36f;   // 1.08 m
	private static final float SHOULDER_Y = HIP_Y + TORSO_LEN;   // 1.44 m
	private static final float HEAD_CENTER_Y = SHOULDER_Y + 0.23f; // 1.67 m

	// PBD skeleton node indices.
	private static final int N_PELVIS = 0;
	private static final int N_CHEST = 1;
	private static final int N_HEAD = 2;
	private static final int N_LHAND = 3;
	private static final int N_RHAND = 4;
	private static final int N_LFOOT = 5;
	private static final int N_RFOOT = 6;
	private static final int NODE_COUNT = 7;

	private static final float[] NODE_CLEARANCE = {
		0.14f, // PELVIS
		0.15f, // CHEST
		0.23f, // HEAD
		0.11f, // LHAND
		0.11f, // RHAND
		0.12f, // LFOOT
		0.12f  // RFOOT
	};

	// Soldier tactical palette (olive drab uniform, tan/khaki chest rig, black boots/gloves, gore crimson).
	private static final int COL_SKIN = 0xFFD4AC8B;
	private static final int COL_HELMET = 0xFF4B593B;
	private static final int COL_HELMET_DARK = 0xFF3E4A31;
	private static final int COL_VISOR = 0xFF1F2428;
	private static final int COL_UNIFORM = 0xFF4A583B;
	private static final int COL_SLEEVE = 0xFF536142;
	private static final int COL_SHOULDER = 0xFF5D6A4A;
	private static final int COL_PANTS = 0xFF3E4533;
	private static final int COL_VEST = 0xFF7B6E52;
	private static final int COL_BELT = 0xFF343A2C;
	private static final int COL_GLOVE = 0xFF282B2A;
	private static final int COL_BOOT = 0xFF222424;
	private static final int COL_KNEEPAD = 0xFF2D312B;
	private static final int COL_TORN_FLANK = 0xFF4C221E;
	private static final int COL_MEAT_DARK = 0xFF68070B;
	private static final int COL_MEAT_RAW = 0xFF8C0D13;
	private static final int COL_RIB_BONE = 0xFFD8B8AC;
	private static final int[] GIB_PALETTE = { 0xFF8C0D12, 0xFFB0141A, 0xFF6B080B, 0xFF5A0609 };

	public enum SoldierLimb {
		HEAD(0, 0.46f, 0.46f, 0.46f, BIT_HEAD),
		TORSO(1, 0.48f, 0.72f, 0.26f, MASK_TORSO_CAVITY),
		LEFT_ARM(2, 0.22f, 0.68f, 0.22f, BIT_LEFT_ARM),
		RIGHT_ARM(3, 0.22f, 0.68f, 0.22f, BIT_RIGHT_ARM),
		LEFT_LEG(4, 0.23f, 0.72f, 0.23f, BIT_LEFT_LEG),
		RIGHT_LEG(5, 0.23f, 0.72f, 0.23f, BIT_RIGHT_LEG);

		public final int index;
		public final float sizeX;
		public final float sizeY;
		public final float sizeZ;
		public final int zoneBitMask;

		SoldierLimb(int index, float sizeX, float sizeY, float sizeZ, int zoneBitMask) {
			this.index = index;
			this.sizeX = sizeX;
			this.sizeY = sizeY;
			this.sizeZ = sizeZ;
			this.zoneBitMask = zoneBitMask;
		}
	}

	/**
	 * Local-space box sub-part defining multi-box soldier detail or hollow torn-torso walls.
	 */
	public record LocalDetailBox(float cx, float cy, float cz, float sx, float sy, float sz, int colorArgb) {
	}

	/**
	 * World-space oriented box submitted directly to {@link Sector0VfxRenderer}.
	 */
	public record RenderBox(
		double x,
		double y,
		double z,
		Quaternionf rotation,
		float sizeX,
		float sizeY,
		float sizeZ,
		int colorArgb,
		boolean livingWarm,
		float deadAgeS
	) {
	}

	private static final List<LocalDetailBox> HEAD_BOXES = List.of(
		new LocalDetailBox(0.0f, -0.01f, 0.0f, 0.44f, 0.44f, 0.44f, COL_SKIN),
		new LocalDetailBox(0.0f, 0.13f, -0.01f, 0.48f, 0.21f, 0.48f, COL_HELMET),
		new LocalDetailBox(0.0f, 0.01f, -0.11f, 0.48f, 0.17f, 0.27f, COL_HELMET_DARK),
		new LocalDetailBox(0.0f, 0.03f, 0.205f, 0.41f, 0.11f, 0.06f, COL_VISOR)
	);

	private static final List<LocalDetailBox> INTACT_TORSO_BOXES = List.of(
		new LocalDetailBox(0.0f, 0.0f, 0.0f, 0.48f, 0.72f, 0.26f, COL_UNIFORM),
		new LocalDetailBox(0.0f, 0.05f, 0.0f, 0.42f, 0.46f, 0.30f, COL_VEST),
		new LocalDetailBox(0.0f, -0.27f, 0.0f, 0.50f, 0.12f, 0.29f, COL_BELT)
	);

	private static final List<LocalDetailBox> NECK_STUMP_BOXES = List.of(
		new LocalDetailBox(0.0f, 0.38f, 0.0f, 0.19f, 0.09f, 0.19f, COL_MEAT_DARK),
		new LocalDetailBox(0.0f, 0.40f, 0.0f, 0.07f, 0.10f, 0.07f, COL_RIB_BONE)
	);

	private static final List<LocalDetailBox> LEFT_SHOULDER_STUMP_BOXES = List.of(
		new LocalDetailBox(0.255f, 0.24f, 0.0f, 0.07f, 0.17f, 0.17f, COL_MEAT_DARK),
		new LocalDetailBox(0.28f, 0.24f, 0.0f, 0.05f, 0.06f, 0.06f, COL_RIB_BONE)
	);

	private static final List<LocalDetailBox> RIGHT_SHOULDER_STUMP_BOXES = List.of(
		new LocalDetailBox(-0.255f, 0.24f, 0.0f, 0.07f, 0.17f, 0.17f, COL_MEAT_DARK),
		new LocalDetailBox(-0.28f, 0.24f, 0.0f, 0.05f, 0.06f, 0.06f, COL_RIB_BONE)
	);

	private static final List<LocalDetailBox> LEFT_HIP_STUMP_BOXES = List.of(
		new LocalDetailBox(0.125f, -0.375f, 0.0f, 0.17f, 0.07f, 0.17f, COL_MEAT_DARK),
		new LocalDetailBox(0.125f, -0.398f, 0.0f, 0.06f, 0.055f, 0.06f, COL_RIB_BONE)
	);

	private static final List<LocalDetailBox> RIGHT_HIP_STUMP_BOXES = List.of(
		new LocalDetailBox(-0.125f, -0.375f, 0.0f, 0.17f, 0.07f, 0.17f, COL_MEAT_DARK),
		new LocalDetailBox(-0.125f, -0.398f, 0.0f, 0.06f, 0.055f, 0.06f, COL_RIB_BONE)
	);

	/**
	 * Hollow shattered torso built from 4 jagged perimeter walls, raw inner crimson cavity edges,
	 * and broken rib fragments framing a gaping ~0.30 x 0.42 m open central hole straight through Z.
	 */
	private static final List<LocalDetailBox> TORN_TORSO_BOXES = List.of(
		// Upper collarbone / shoulders bridge (Y in [+0.21, +0.36])
		new LocalDetailBox(0.0f, 0.285f, 0.0f, 0.48f, 0.15f, 0.26f, COL_UNIFORM),
		new LocalDetailBox(0.0f, 0.215f, 0.0f, 0.32f, 0.040f, 0.265f, COL_MEAT_DARK),
		new LocalDetailBox(-0.175f, 0.295f, 0.135f, 0.12f, 0.11f, 0.03f, COL_VEST),
		new LocalDetailBox(0.175f, 0.295f, 0.135f, 0.12f, 0.11f, 0.03f, COL_VEST),
		// Lower bloody pelvis / waist bridge (Y in [-0.36, -0.21])
		new LocalDetailBox(0.0f, -0.285f, 0.0f, 0.48f, 0.15f, 0.26f, COL_PANTS),
		new LocalDetailBox(0.0f, -0.31f, 0.0f, 0.50f, 0.09f, 0.28f, COL_BELT),
		new LocalDetailBox(0.0f, -0.215f, 0.0f, 0.32f, 0.040f, 0.265f, COL_MEAT_DARK),
		// Left torn rib / flank strip (X in [-0.24, -0.15], Y in [-0.21, +0.21])
		new LocalDetailBox(-0.195f, 0.0f, 0.0f, 0.09f, 0.42f, 0.26f, COL_TORN_FLANK),
		new LocalDetailBox(-0.155f, 0.0f, 0.0f, 0.030f, 0.42f, 0.245f, COL_MEAT_RAW),
		// Right torn rib / flank strip (X in [+0.15, +0.24], Y in [-0.21, +0.21])
		new LocalDetailBox(0.195f, 0.0f, 0.0f, 0.09f, 0.42f, 0.26f, COL_TORN_FLANK),
		new LocalDetailBox(0.155f, 0.0f, 0.0f, 0.030f, 0.42f, 0.245f, COL_MEAT_RAW),
		// Jagged broken rib tips framing the gaping central opening (central [-0.10, +0.10] x [-0.19, +0.19] is 100% open!)
		new LocalDetailBox(-0.125f, 0.11f, -0.02f, 0.045f, 0.026f, 0.048f, COL_RIB_BONE),
		new LocalDetailBox(-0.122f, 0.01f, 0.01f, 0.042f, 0.024f, 0.046f, COL_RIB_BONE),
		new LocalDetailBox(-0.128f, -0.09f, -0.01f, 0.046f, 0.026f, 0.046f, COL_RIB_BONE),
		new LocalDetailBox(0.125f, 0.10f, -0.01f, 0.045f, 0.026f, 0.048f, COL_RIB_BONE),
		new LocalDetailBox(0.122f, -0.01f, 0.02f, 0.042f, 0.024f, 0.046f, COL_RIB_BONE),
		new LocalDetailBox(0.128f, -0.10f, -0.02f, 0.046f, 0.026f, 0.046f, COL_RIB_BONE)
	);

	private static final List<LocalDetailBox> ARM_BOXES = List.of(
		new LocalDetailBox(0.0f, 0.27f, 0.0f, 0.24f, 0.14f, 0.24f, COL_SHOULDER),
		new LocalDetailBox(0.0f, 0.02f, 0.0f, 0.22f, 0.46f, 0.22f, COL_SLEEVE),
		new LocalDetailBox(0.0f, -0.25f, 0.0f, 0.21f, 0.18f, 0.21f, COL_GLOVE)
	);

	private static final List<LocalDetailBox> LEG_BOXES = List.of(
		new LocalDetailBox(0.0f, 0.10f, 0.0f, 0.23f, 0.52f, 0.23f, COL_PANTS),
		new LocalDetailBox(0.0f, 0.02f, 0.11f, 0.24f, 0.12f, 0.05f, COL_KNEEPAD),
		new LocalDetailBox(0.0f, -0.26f, 0.02f, 0.24f, 0.20f, 0.27f, COL_BOOT)
	);

	private static final int MAX_BLOOD_MARKS_PER_NPC = 24;
	private static final int COL_BLOOD_SOAK = 0xFF5A090D;
	private static final int COL_BLOOD_CORE = 0xFF8E0F15;
	private static final int COL_BLOOD_HOLE = 0xFF280305;
	private static final int COL_BLOOD_DRIP = 0xFF6B0A0F;

	/**
	 * Armor-coverage hook for future wearable NPC body armor. Returns {@code true} when the struck
	 * local region on an NPC limb is covered by intact armor, suppressing body blood stains there.
	 */
	@FunctionalInterface
	public interface NpcArmorPredicate {
		boolean isArmored(int npcId, SoldierLimb limb, float localY, float localZ);
	}

	public static boolean isNpcRegionArmored(int npcId, SoldierLimb limb, float localY, float localZ) {
		return false;
	}

	/**
	 * Persistent limb-local blood trace stamped onto an unarmored NPC body part upon flesh bullet impact.
	 */
	public record LimbBloodMark(SoldierLimb limb, List<LocalDetailBox> boxes) {
	}

	public static List<LocalDetailBox> tornTorsoLocalBoxes() {
		return TORN_TORSO_BOXES;
	}

	private static final class PbdNode {
		double x, y, z;
		float vx, vy, vz;
		final float clearance;

		PbdNode(float clearance) {
			this.clearance = clearance;
		}

		void set(double x, double y, double z, float vx, float vy, float vz) {
			this.x = x;
			this.y = y;
			this.z = z;
			this.vx = vx;
			this.vy = vy;
			this.vz = vz;
		}
	}

	public static final class LimbPose {
		double prevX, prevY, prevZ;
		double x, y, z;
		final Quaternionf prevRot = new Quaternionf();
		final Quaternionf rot = new Quaternionf();
		float prevScaleX = 1.0f, prevScaleY = 1.0f, prevScaleZ = 1.0f;
		float scaleX = 1.0f, scaleY = 1.0f, scaleZ = 1.0f;
		boolean visible = true;
		boolean posed;

		void snapPrev() {
			prevX = x;
			prevY = y;
			prevZ = z;
			prevRot.set(rot);
			prevScaleX = scaleX;
			prevScaleY = scaleY;
			prevScaleZ = scaleZ;
		}

		void copyFrom(LimbPose other) {
			this.x = other.x;
			this.y = other.y;
			this.z = other.z;
			this.rot.set(other.rot);
			this.scaleX = other.scaleX;
			this.scaleY = other.scaleY;
			this.scaleZ = other.scaleZ;
			this.visible = other.visible;
			this.posed = other.posed;
		}

		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public Quaternionf rotation() { return new Quaternionf(rot); }
		public float scaleX() { return scaleX; }
		public float scaleY() { return scaleY; }
		public float scaleZ() { return scaleZ; }
		public boolean visible() { return visible; }
	}

	public static final class DetachedLimb {
		final SoldierLimb limb;
		double prevX, prevY, prevZ;
		double x, y, z;
		float vx, vy, vz;
		float ax, ay, az;
		final Quaternionf prevRot = new Quaternionf();
		final Quaternionf rot = new Quaternionf();
		final float clearance;
		boolean resting;
		float dragTrailDistM;

		DetachedLimb(
			SoldierLimb limb,
			double x, double y, double z,
			float vx, float vy, float vz,
			float ax, float ay, float az,
			Quaternionf initialRot
		) {
			this.limb = limb;
			this.x = x;
			this.y = y;
			this.z = z;
			this.prevX = x;
			this.prevY = y;
			this.prevZ = z;
			this.vx = clampGibSpeed(vx);
			this.vy = clampGibSpeed(vy);
			this.vz = clampGibSpeed(vz);
			this.ax = finiteOrZero(ax);
			this.ay = finiteOrZero(ay);
			this.az = finiteOrZero(az);
			this.rot.set(initialRot).normalize();
			this.prevRot.set(this.rot);
			this.clearance = Math.min(limb.sizeX, Math.min(limb.sizeY, limb.sizeZ)) * 0.5f;
		}

		public SoldierLimb limb() { return limb; }
		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public float vx() { return vx; }
		public float vy() { return vy; }
		public float vz() { return vz; }
		public Quaternionf rotation() { return new Quaternionf(rot); }
		public boolean resting() { return resting; }
	}

	public static final class GibParticle {
		double prevX, prevY, prevZ;
		double x, y, z;
		float vx, vy, vz;
		float ax, ay, az;
		final Quaternionf prevRot = new Quaternionf();
		final Quaternionf rot = new Quaternionf();
		final float sizeM;
		final int colorArgb;
		boolean resting;
		boolean landedBloodStamped;

		GibParticle(
			double x, double y, double z,
			float vx, float vy, float vz,
			float ax, float ay, float az,
			float sizeM,
			int colorArgb
		) {
			this.x = x;
			this.y = y;
			this.z = z;
			this.prevX = x;
			this.prevY = y;
			this.prevZ = z;
			this.vx = clampGibSpeed(vx);
			this.vy = clampGibSpeed(vy);
			this.vz = clampGibSpeed(vz);
			this.ax = finiteOrZero(ax);
			this.ay = finiteOrZero(ay);
			this.az = finiteOrZero(az);
			this.sizeM = sizeM;
			this.colorArgb = colorArgb;
		}

		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public float sizeM() { return sizeM; }
		public int colorArgb() { return colorArgb; }
		public boolean resting() { return resting; }
	}

	public static final class TrackedNpc {
		private final int npcId;
		private final PbdNode[] nodes = new PbdNode[NODE_COUNT];
		private final LimbPose[] limbs = new LimbPose[SoldierLimb.values().length];
		private final LimbPose[] getUpStart = new LimbPose[SoldierLimb.values().length];
		private final List<DetachedLimb> detachedLimbs = new ArrayList<>();
		private final List<GibParticle> gibs = new ArrayList<>();
		private final List<LimbBloodMark> bloodMarks = new ArrayList<>();

		private RagdollNpcEntry latestEntry;
		private NpcPosture prevPosture;
		private int lastEventSeq = -1;
		private boolean pbdInitialized;
		private boolean getUpSnapshotValid;
		private double smoothX, smoothY, smoothZ;
		private float smoothYaw;
		private float smoothLeanProgress;
		private float crushBlend;
		private float tornTumbleAgeS;
		private double tornVelX, tornVelY, tornVelZ;
		private float tornImpulseLen;
		private boolean tornLandingSmearSpawned;
		private float ageS;
		private float deadAgeS;
		private boolean restingBloodPoolSpawned;
		private float lowEnergyTimerS;
		private boolean pbdSleeping;
		private int crushedZonesProcessedMask;
		private int tornZonesProcessedMask;
		private int deathVariant;
		private float flinchAgeS = 99.0f;
		private float flinchDurationS = 0.38f;
		private float flinchStrength01;
		private SoldierLimb flinchLimb = SoldierLimb.TORSO;
		private float flinchLocalDirX;
		private float flinchLocalDirZ;
		private long flinchStartMs;
		private long armorHitSuppressUntilMs;
		private double prevSmoothX, prevSmoothY, prevSmoothZ;
		private float prevSmoothYaw;
		private float walkCycleRad;
		private float walkPosAccum;
		private float reloadElapsedS;
		private float smoothMove01;
		private float smoothCrouch01;
		private float smoothAim01;
		private float smoothRecoil01;

		TrackedNpc(RagdollNpcEntry initial) {
			this.npcId = initial.npcId();
			this.latestEntry = initial;
			this.prevPosture = initial.posture();
			for (int i = 0; i < NODE_COUNT; i++) {
				nodes[i] = new PbdNode(NODE_CLEARANCE[i]);
			}
			for (int i = 0; i < limbs.length; i++) {
				limbs[i] = new LimbPose();
				getUpStart[i] = new LimbPose();
			}
			double[] p = initial.pos();
			this.smoothX = finiteDouble(p[0]);
			this.smoothY = finiteDouble(p[1]);
			this.smoothZ = finiteDouble(p[2]);
			this.prevSmoothX = this.smoothX;
			this.prevSmoothY = this.smoothY;
			this.prevSmoothZ = this.smoothZ;
			this.smoothYaw = finiteOrZero(initial.yawRad());
			this.prevSmoothYaw = this.smoothYaw;
		}

		public int npcId() { return npcId; }
		public NpcPosture posture() { return latestEntry.posture(); }
		public int destroyedZonesMask() { return latestEntry.destroyedZonesMask(); }
		public boolean isObliterated() {
			return (latestEntry.destroyedZonesMask() & BIT_OBLITERATED) != 0;
		}
		public boolean hasTornTorsoCavity() {
			return latestEntry.posture() == NpcPosture.DEAD_TORN_OPEN
				&& !isObliterated()
				&& (latestEntry.destroyedZonesMask() & MASK_TORSO_CAVITY) != 0;
		}
		public int deathVariant() { return deathVariant; }
		public boolean isFlinching() {
			return flinchAgeS < flinchDurationS && flinchStrength01 > 0.01f;
		}
		public float flinchEnvelope01() {
			return computeHitFlinchEnvelope(flinchAgeS, flinchDurationS) * flinchStrength01;
		}
		public boolean isHeadDestroyed() {
			return (latestEntry.destroyedZonesMask() & BIT_HEAD) != 0;
		}
		public LimbPose limb(SoldierLimb limb) { return limbs[limb.index]; }
		public List<DetachedLimb> detachedLimbs() { return List.copyOf(detachedLimbs); }
		public List<GibParticle> gibs() { return List.copyOf(gibs); }
		public List<LimbBloodMark> bloodMarks() { return List.copyOf(bloodMarks); }
		public float deadAgeS() { return deadAgeS; }
		public boolean isLiving() {
			return switch (latestEntry.posture()) {
				case STANDING, LEANING, KNOCKED_DOWN, GETTING_UP -> true;
				case DEAD_INTACT, DEAD_CRUSHED, DEAD_TORN_OPEN -> false;
			};
		}
	}

	private final Map<Integer, TrackedNpc> npcs = new LinkedHashMap<>();
	private int rngCounter;

	public boolean isEmpty() {
		return npcs.isEmpty();
	}

	public int activeCount() {
		return npcs.size();
	}

	public Optional<TrackedNpc> npc(int npcId) {
		return Optional.ofNullable(npcs.get(npcId));
	}

	public Collection<TrackedNpc> activeNpcs() {
		return List.copyOf(npcs.values());
	}

	public void clear() {
		npcs.clear();
	}

	/**
	 * Stamps persistent 3D blood traces directly onto the struck unarmored limb(s) of the nearest
	 * tracked {@link TrackedNpc} when a flesh bullet impact ({@code materialClass == 8}) arrives.
	 *
	 * @return {@code true} if an NPC claimed the flesh impact
	 */
	public boolean recordFleshBulletImpact(
		double hitX,
		double hitY,
		double hitZ,
		float nx,
		float ny,
		float nz,
		double[] exitPos
	) {
		return recordFleshBulletImpact(
			hitX, hitY, hitZ, nx, ny, nz, exitPos, RagdollNpcManager::isNpcRegionArmored
		);
	}

	/**
	 * Smooth fast-attack / exponential-decay hit-flinch envelope ({@code [0, 1]}): peaks quickly at ~60 ms
	 * and relaxes organically to exact 0 at {@code durationS} with zero 1-frame snap.
	 */
	public static float computeHitFlinchEnvelope(float ageS, float durationS) {
		if (!Float.isFinite(ageS) || !Float.isFinite(durationS) || durationS <= 1e-4f || ageS < 0.0f || ageS >= durationS) {
			return 0.0f;
		}
		float attackS = Math.min(0.060f, durationS * 0.25f);
		if (ageS < attackS) {
			float u = ageS / Math.max(1e-4f, attackS);
			return u * u * (3.0f - 2.0f * u);
		}
		float rem = Math.clamp((ageS - attackS) / Math.max(1e-4f, durationS - attackS), 0.0f, 1.0f);
		float tail = 1.0f - rem;
		return tail * tail * (float) Math.exp(-2.4 * rem);
	}

	/**
	 * Marks the nearest living NPC to an authoritative armor impact ({@code ArmorImpactEvent}) so vest/helmet
	 * hits produce sound/sparks ONLY and never trigger a bare-body flinch animation.
	 */
	public void recordArmorImpactNear(double hitX, double hitY, double hitZ, long nowMs) {
		if (!Double.isFinite(hitX) || !Double.isFinite(hitY) || !Double.isFinite(hitZ)) {
			return;
		}
		TrackedNpc best = null;
		double bestDistSq = 0.85 * 0.85;
		for (TrackedNpc npc : npcs.values()) {
			if (!npc.isLiving() || npc.isObliterated()) {
				continue;
			}
			double dy = hitY - npc.smoothY;
			if (dy < -0.30 || dy > 2.20) {
				continue;
			}
			double dx = hitX - npc.smoothX;
			double dz = hitZ - npc.smoothZ;
			double dSq = dx * dx + dz * dz;
			if (dSq < bestDistSq) {
				bestDistSq = dSq;
				best = npc;
			}
		}
		if (best != null) {
			best.armorHitSuppressUntilMs = nowMs + 140L;
			if (nowMs - best.flinchStartMs < 70L) {
				best.flinchAgeS = 99.0f;
				best.flinchStrength01 = 0.0f;
			}
		}
	}

	public boolean recordFleshBulletImpact(
		double hitX,
		double hitY,
		double hitZ,
		float nx,
		float ny,
		float nz,
		double[] exitPos,
		NpcArmorPredicate armorCheck
	) {
		return recordFleshBulletImpact(hitX, hitY, hitZ, nx, ny, nz, exitPos, armorCheck, System.currentTimeMillis());
	}

	public boolean recordFleshBulletImpact(
		double hitX,
		double hitY,
		double hitZ,
		float nx,
		float ny,
		float nz,
		double[] exitPos,
		NpcArmorPredicate armorCheck,
		long nowMs
	) {
		if (!Double.isFinite(hitX) || !Double.isFinite(hitY) || !Double.isFinite(hitZ)) {
			return false;
		}
		NpcArmorPredicate predicate = armorCheck != null ? armorCheck : RagdollNpcManager::isNpcRegionArmored;
		float safeNx = finiteOrZero(nx);
		float safeNy = finiteOrZero(ny);
		float safeNz = finiteOrZero(nz);
		float nLen = (float) Math.sqrt(safeNx * safeNx + safeNy * safeNy + safeNz * safeNz);
		if (nLen > 1e-4f) {
			safeNx /= nLen;
			safeNy /= nLen;
			safeNz /= nLen;
		} else {
			safeNx = 0.0f;
			safeNy = 0.0f;
			safeNz = 1.0f;
		}

		TrackedNpc bestNpc = null;
		SoldierLimb bestLimb = null;
		double bestDist = 0.55;
		Vector3f bestLocal = new Vector3f();
		Vector3f bestLocalNormal = new Vector3f();
		Quaternionf invRot = new Quaternionf();
		Vector3f tmpLocal = new Vector3f();
		Vector3f tmpNorm = new Vector3f();

		for (TrackedNpc npc : npcs.values()) {
			if (npc.isObliterated()) {
				continue;
			}
			for (SoldierLimb limb : SoldierLimb.values()) {
				LimbPose lp = npc.limbs[limb.index];
				if (!lp.visible || !lp.posed) {
					continue;
				}
				double dx = hitX - lp.x;
				double dy = hitY - lp.y;
				double dz = hitZ - lp.z;
				if (dx * dx + dy * dy + dz * dz > 1.8 * 1.8) {
					continue;
				}
				invRot.set(lp.rot).conjugate().normalize();
				invRot.transform(tmpLocal.set((float) dx, (float) dy, (float) dz));
				float sx = Math.max(0.15f, lp.scaleX);
				float sy = Math.max(0.15f, lp.scaleY);
				float sz = Math.max(0.15f, lp.scaleZ);
				tmpLocal.x /= sx;
				tmpLocal.y /= sy;
				tmpLocal.z /= sz;

				float hx = limb.sizeX * 0.5f;
				float hy = limb.sizeY * 0.5f;
				float hz = limb.sizeZ * 0.5f;
				float ox = Math.max(0.0f, Math.abs(tmpLocal.x) - hx);
				float oy = Math.max(0.0f, Math.abs(tmpLocal.y) - hy);
				float oz = Math.max(0.0f, Math.abs(tmpLocal.z) - hz);
				double dist = Math.sqrt(ox * ox + oy * oy + oz * oz);
				if (dist < bestDist) {
					bestDist = dist;
					bestNpc = npc;
					bestLimb = limb;
					bestLocal.set(tmpLocal);
					invRot.transform(tmpNorm.set(safeNx, safeNy, safeNz));
					bestLocalNormal.set(tmpNorm);
				}
			}
		}

		if (bestNpc == null || bestLimb == null) {
			return false;
		}

		stampLimbBloodMark(bestNpc, bestLimb, bestLocal, bestLocalNormal, false, predicate);

		// Trigger anatomical hit-flinch animation ONLY on living NPCs struck on unarmored bare flesh
		// (vest/helmet impacts are suppressed by armorCheck and recordArmorImpactNear).
		if (bestNpc.isLiving()
			&& !predicate.isArmored(bestNpc.npcId, bestLimb, bestLocal.y, bestLocal.z)
			&& nowMs >= bestNpc.armorHitSuppressUntilMs) {
			float inX = -safeNx;
			float inZ = -safeNz;
			float sinY = (float) Math.sin(bestNpc.smoothYaw);
			float cosY = (float) Math.cos(bestNpc.smoothYaw);
			float localX = inX * cosY - inZ * sinY;
			float localZ = inX * sinY + inZ * cosY;
			float lLen = (float) Math.hypot(localX, localZ);
			if (lLen > 1e-4f) {
				localX /= lLen;
				localZ /= lLen;
			} else {
				localX = 0.0f;
				localZ = -1.0f;
			}
			bestNpc.flinchAgeS = 0.0f;
			bestNpc.flinchDurationS = 0.38f;
			bestNpc.flinchStrength01 = 1.0f;
			bestNpc.flinchLimb = bestLimb;
			bestNpc.flinchLocalDirX = localX;
			bestNpc.flinchLocalDirZ = localZ;
			bestNpc.flinchStartMs = nowMs;
		}

		if (exitPos != null && exitPos.length >= 3
			&& Double.isFinite(exitPos[0]) && Double.isFinite(exitPos[1]) && Double.isFinite(exitPos[2])) {
			LimbPose lp = bestNpc.limbs[bestLimb.index];
			invRot.set(lp.rot).conjugate().normalize();
			Vector3f exitLocal = invRot.transform(new Vector3f(
				(float) (exitPos[0] - lp.x),
				(float) (exitPos[1] - lp.y),
				(float) (exitPos[2] - lp.z)
			));
			exitLocal.x /= Math.max(0.15f, lp.scaleX);
			exitLocal.y /= Math.max(0.15f, lp.scaleY);
			exitLocal.z /= Math.max(0.15f, lp.scaleZ);
			Vector3f exitNorm = new Vector3f(-bestLocalNormal.x, -bestLocalNormal.y, -bestLocalNormal.z);
			stampLimbBloodMark(bestNpc, bestLimb, exitLocal, exitNorm, true, predicate);
		}
		if (bestNpc.pbdInitialized) {
			float imp = (exitPos != null && exitPos.length >= 3) ? 2.5f : 1.85f;
			float tx = -safeNx * imp;
			float ty = -safeNy * imp;
			float tz = -safeNz * imp;
			if (Math.hypot(tx, tz) < 0.55f) {
				int h = Float.floatToIntBits((float) (hitX * 31.0 + hitZ * 47.0)) ^ bestNpc.npcId;
				double ang = (h & 255) * (Math.PI * 2.0 / 256.0);
				tx += (float) Math.cos(ang) * (imp * 0.55f);
				tz += (float) Math.sin(ang) * (imp * 0.55f);
			}
			ty = Math.clamp(ty, -imp, 0.35f);
			applyLimbTwitchImpulse(bestNpc, bestLimb, tx, ty, tz);
		}
		return true;
	}

	private static void applyLimbTwitchImpulse(
		TrackedNpc npc,
		SoldierLimb limb,
		float ix,
		float iy,
		float iz
	) {
		npc.pbdSleeping = false;
		npc.lowEnergyTimerS = 0.0f;
		switch (limb) {
			case HEAD -> {
				addNodeVel(npc.nodes[N_HEAD], ix, iy * 0.75f, iz);
				addNodeVel(npc.nodes[N_CHEST], ix * 0.40f, iy * 0.30f, iz * 0.40f);
			}
			case TORSO -> {
				addNodeVel(npc.nodes[N_CHEST], ix * 0.85f, iy * 0.65f, iz * 0.85f);
				addNodeVel(npc.nodes[N_PELVIS], ix * 0.70f, iy * 0.50f, iz * 0.70f);
			}
			case LEFT_ARM -> {
				addNodeVel(npc.nodes[N_LHAND], ix, iy * 0.75f, iz);
				addNodeVel(npc.nodes[N_CHEST], ix * 0.35f, iy * 0.25f, iz * 0.35f);
			}
			case RIGHT_ARM -> {
				addNodeVel(npc.nodes[N_RHAND], ix, iy * 0.75f, iz);
				addNodeVel(npc.nodes[N_CHEST], ix * 0.35f, iy * 0.25f, iz * 0.35f);
			}
			case LEFT_LEG -> {
				addNodeVel(npc.nodes[N_LFOOT], ix, iy * 0.75f, iz);
				addNodeVel(npc.nodes[N_PELVIS], ix * 0.35f, iy * 0.25f, iz * 0.35f);
			}
			case RIGHT_LEG -> {
				addNodeVel(npc.nodes[N_RFOOT], ix, iy * 0.75f, iz);
				addNodeVel(npc.nodes[N_PELVIS], ix * 0.35f, iy * 0.25f, iz * 0.35f);
			}
		}
	}

	private static void addNodeVel(PbdNode node, float dvx, float dvy, float dvz) {
		node.vx = clampSpeed(node.vx + finiteOrZero(dvx));
		node.vy = clampSpeed(node.vy + finiteOrZero(dvy));
		node.vz = clampSpeed(node.vz + finiteOrZero(dvz));
	}

	private static void stampLimbBloodMark(
		TrackedNpc npc,
		SoldierLimb limb,
		Vector3f localPos,
		Vector3f localNorm,
		boolean isExit,
		NpcArmorPredicate armorCheck
	) {
		float hy = limb.sizeY * 0.5f;
		float clampedY = Math.clamp(localPos.y, -(hy - 0.055f), hy - 0.055f);
		float hx = surfaceHalfX(limb, clampedY);
		float clampedX = Math.clamp(localPos.x, -(hx - 0.045f), hx - 0.045f);
		float hz = surfaceHalfZ(limb, clampedX, clampedY, localNorm.z);
		float clampedZ = Math.clamp(localPos.z, -(hz - 0.045f), hz - 0.045f);

		float ax = Math.abs(localNorm.x);
		float ay = Math.abs(localNorm.y);
		float az = Math.abs(localNorm.z);
		int faceAxis;
		float sign;
		if (az >= ax && az >= ay) {
			faceAxis = 2;
			sign = localNorm.z >= 0.0f ? 1.0f : -1.0f;
		} else if (ax >= ay) {
			faceAxis = 0;
			sign = localNorm.x >= 0.0f ? 1.0f : -1.0f;
		} else {
			faceAxis = 1;
			sign = localNorm.y >= 0.0f ? 1.0f : -1.0f;
		}

		float testZ = faceAxis == 2 ? sign * hz : clampedZ;
		if (armorCheck.isArmored(npc.npcId, limb, clampedY, testZ)) {
			return;
		}

		// Deterministic spatial hash for organic asymmetric blood splatter & staggered gravity drips.
		int hSeed = Float.floatToIntBits(clampedX * 37.0f + clampedY * 91.0f + testZ * 53.0f) ^ (isExit ? 0x5A3C91 : 0x1F2E4B);
		float jx = (((hSeed & 0xFF) / 255.0f) - 0.5f) * 0.036f;
		float jy = ((((hSeed >>> 8) & 0xFF) / 255.0f) - 0.5f) * 0.032f;
		float j2 = ((((hSeed >>> 16) & 0xFF) / 255.0f) - 0.5f) * 0.044f;

		float baseW = isExit ? 0.145f : 0.108f;
		float baseH = isExit ? 0.155f : 0.118f;
		float maxSpanX = Math.max(0.075f, hx * 1.55f);
		float maxSpanY = Math.max(0.085f, hy * 1.35f);
		float maxSpanZ = Math.max(0.075f, hz * 1.55f);

		List<LocalDetailBox> boxes = new ArrayList<>(6);
		if (faceAxis == 2) {
			float w = Math.min(baseW, maxSpanX);
			float h = Math.min(baseH, maxSpanY);
			float faceZ = sign * hz;
			// Asymmetric soaked crimson base + ragged secondary lobe + arterial core + tiny bullet puncture + tapered drips
			boxes.add(new LocalDetailBox(clampedX + jx * 0.5f, clampedY + jy * 0.4f, faceZ + sign * 0.004f, w, h * 0.88f, 0.007f, COL_BLOOD_SOAK));
			boxes.add(new LocalDetailBox(Math.clamp(clampedX - jx * 1.4f, -(hx - 0.03f), hx - 0.03f), Math.clamp(clampedY - h * 0.18f + jy, -(hy - 0.04f), hy - 0.04f), faceZ + sign * 0.005f, w * 0.68f, h * 0.66f, 0.007f, COL_BLOOD_DRIP));
			boxes.add(new LocalDetailBox(clampedX + jx * 0.25f, clampedY + jy * 0.2f, faceZ + sign * 0.007f, w * 0.54f, h * 0.50f, 0.007f, COL_BLOOD_CORE));
			boxes.add(new LocalDetailBox(clampedX, clampedY, faceZ + sign * 0.010f, Math.min(0.028f, w * 0.24f), Math.min(0.028f, h * 0.24f), 0.007f, COL_BLOOD_HOLE));
			float drip1Y = Math.max(-(hy - 0.04f), clampedY - h * 0.56f);
			float drip2Y = Math.max(-(hy - 0.03f), clampedY - h * 0.88f);
			boxes.add(new LocalDetailBox(Math.clamp(clampedX + j2 * 0.5f, -(hx - 0.02f), hx - 0.02f), drip1Y, faceZ + sign * 0.004f, Math.min(0.026f, w * 0.24f), Math.min(0.075f, h * 0.58f), 0.006f, COL_BLOOD_DRIP));
			boxes.add(new LocalDetailBox(Math.clamp(clampedX + j2 * 0.7f, -(hx - 0.02f), hx - 0.02f), drip2Y, faceZ + sign * 0.003f, Math.min(0.015f, w * 0.14f), Math.min(0.055f, h * 0.42f), 0.005f, COL_BLOOD_SOAK));
		} else if (faceAxis == 0) {
			float w = Math.min(baseW, maxSpanZ);
			float h = Math.min(baseH, maxSpanY);
			float faceX = sign * hx;
			boxes.add(new LocalDetailBox(faceX + sign * 0.004f, clampedY + jy * 0.4f, clampedZ + jx * 0.5f, 0.007f, h * 0.88f, w, COL_BLOOD_SOAK));
			boxes.add(new LocalDetailBox(faceX + sign * 0.005f, Math.clamp(clampedY - h * 0.18f + jy, -(hy - 0.04f), hy - 0.04f), Math.clamp(clampedZ - jx * 1.4f, -(hz - 0.03f), hz - 0.03f), 0.007f, h * 0.66f, w * 0.68f, COL_BLOOD_DRIP));
			boxes.add(new LocalDetailBox(faceX + sign * 0.007f, clampedY + jy * 0.2f, clampedZ + jx * 0.25f, 0.007f, h * 0.50f, w * 0.54f, COL_BLOOD_CORE));
			boxes.add(new LocalDetailBox(faceX + sign * 0.010f, clampedY, clampedZ, 0.007f, Math.min(0.028f, h * 0.24f), Math.min(0.028f, w * 0.24f), COL_BLOOD_HOLE));
			float drip1Y = Math.max(-(hy - 0.04f), clampedY - h * 0.56f);
			boxes.add(new LocalDetailBox(faceX + sign * 0.004f, drip1Y, Math.clamp(clampedZ + j2 * 0.5f, -(hz - 0.02f), hz - 0.02f), 0.006f, Math.min(0.075f, h * 0.58f), Math.min(0.024f, w * 0.22f), COL_BLOOD_DRIP));
		} else {
			float w = Math.min(baseW, maxSpanX);
			float d = Math.min(baseW, maxSpanZ);
			float faceY = sign * hy;
			boxes.add(new LocalDetailBox(clampedX + jx * 0.4f, faceY + sign * 0.004f, clampedZ + jy * 0.4f, w, 0.007f, d * 0.88f, COL_BLOOD_SOAK));
			boxes.add(new LocalDetailBox(clampedX, faceY + sign * 0.007f, clampedZ, w * 0.54f, 0.007f, d * 0.50f, COL_BLOOD_CORE));
			boxes.add(new LocalDetailBox(clampedX, faceY + sign * 0.010f, clampedZ, Math.min(0.028f, w * 0.24f), 0.007f, Math.min(0.028f, d * 0.24f), COL_BLOOD_HOLE));
		}

		if (npc.bloodMarks.size() >= MAX_BLOOD_MARKS_PER_NPC) {
			npc.bloodMarks.remove(0);
		}
		npc.bloodMarks.add(new LimbBloodMark(limb, List.copyOf(boxes)));
	}

	private static float surfaceHalfX(SoldierLimb limb, float localY) {
		return switch (limb) {
			case HEAD -> localY > 0.02f ? 0.242f : 0.222f;
			case TORSO -> localY < -0.20f ? 0.252f : 0.242f;
			case LEFT_ARM, RIGHT_ARM -> localY > 0.20f ? 0.122f : 0.112f;
			case LEFT_LEG, RIGHT_LEG -> localY < -0.16f ? 0.122f : 0.117f;
		};
	}

	private static float surfaceHalfZ(SoldierLimb limb, float localX, float localY, float normZ) {
		return switch (limb) {
			case HEAD -> localY > 0.02f ? 0.242f : 0.222f;
			case TORSO -> {
				if (localY >= -0.18f && localY <= 0.28f && Math.abs(localX) <= 0.21f) {
					yield 0.152f;
				}
				yield localY < -0.20f ? 0.147f : 0.132f;
			}
			case LEFT_ARM, RIGHT_ARM -> localY > 0.20f ? 0.122f : 0.112f;
			case LEFT_LEG, RIGHT_LEG -> (localY >= -0.04f && localY <= 0.08f && normZ > 0.0f) ? 0.137f : 0.117f;
		};
	}

	public void tick(
		float dt,
		ClientWorldState worldState,
		SolidBlockQuery world,
		MuzzleBlastPool vfxPool
	) {
		Objects.requireNonNull(worldState, "worldState");
		Objects.requireNonNull(world, "world");
		if (!Float.isFinite(dt) || dt <= 0.0f) {
			return;
		}
		float clampedDt = Math.min(dt, 0.1f);
		Collection<RagdollNpcClientState> synced = worldState.ragdollNpcs();
		Collection<VehicleClientEntity> vehicles = worldState.vehicles();

		Set<Integer> seenIds = new HashSet<>(synced.size() * 2);
		for (RagdollNpcClientState state : synced) {
			RagdollNpcEntry entry = state.currEntry();
			seenIds.add(entry.npcId());
			TrackedNpc npc = npcs.get(entry.npcId());
			boolean newlyCreated = false;
			if (npc == null) {
				npc = new TrackedNpc(entry);
				npcs.put(entry.npcId(), npc);
				newlyCreated = true;
			}
			stepNpc(npc, entry, newlyCreated, clampedDt, vehicles, world, vfxPool);
		}

		Iterator<Integer> it = npcs.keySet().iterator();
		while (it.hasNext()) {
			if (!seenIds.contains(it.next())) {
				it.remove();
			}
		}
	}

	private void stepNpc(
		TrackedNpc npc,
		RagdollNpcEntry entry,
		boolean newlyCreated,
		float dt,
		Collection<VehicleClientEntity> vehicles,
		SolidBlockQuery world,
		MuzzleBlastPool vfxPool
	) {
		for (LimbPose lp : npc.limbs) {
			lp.snapPrev();
		}

		double[] targetPos = entry.pos();
		double tx = finiteDouble(targetPos[0]);
		double ty = finiteDouble(targetPos[1]);
		double tz = finiteDouble(targetPos[2]);
		float targetYaw = finiteOrZero(entry.yawRad());

		double prevX = npc.smoothX;
		double prevZ = npc.smoothZ;
		double jumpDist = Math.hypot(tx - npc.smoothX, tz - npc.smoothZ);
		if (newlyCreated || jumpDist > TELEPORT_SNAP_DIST_M || Math.abs(ty - npc.smoothY) > TELEPORT_SNAP_DIST_M) {
			npc.smoothX = tx;
			npc.smoothY = ty;
			npc.smoothZ = tz;
			npc.prevSmoothX = tx;
			npc.prevSmoothY = ty;
			npc.prevSmoothZ = tz;
			npc.smoothYaw = targetYaw;
			npc.prevSmoothYaw = targetYaw;
			npc.pbdInitialized = false;
		} else {
			npc.prevSmoothX = prevX;
			npc.prevSmoothY = npc.smoothY;
			npc.prevSmoothZ = prevZ;
			npc.prevSmoothYaw = npc.smoothYaw;
			float posAlpha = InterpolationMath.expSmoothingAlpha(18.0f, dt);
			npc.smoothX = InterpolationMath.lerp(npc.smoothX, tx, posAlpha);
			npc.smoothY = InterpolationMath.lerp(npc.smoothY, ty, posAlpha);
			npc.smoothZ = InterpolationMath.lerp(npc.smoothZ, tz, posAlpha);
			npc.smoothYaw = InterpolationMath.lerpAngleRad(npc.smoothYaw, targetYaw, posAlpha);
		}

		double groundY = sampleGroundY(world, npc.smoothX, npc.smoothY, npc.smoothZ, ty);
		NpcPosture prevPosture = npc.prevPosture;
		NpcPosture posture = entry.posture();
		boolean postureChanged = !newlyCreated && prevPosture != posture;
		boolean newEvent = (entry.eventSeq() != npc.lastEventSeq)
			&& (npc.lastEventSeq >= 0 || posture == NpcPosture.DEAD_CRUSHED || posture == NpcPosture.DEAD_TORN_OPEN);

		npc.latestEntry = entry;
		npc.ageS += dt;
		if (npc.isLiving()) {
			npc.deadAgeS = 0.0f;
			npc.crushBlend = 0.0f;
			npc.restingBloodPoolSpawned = false;
			npc.crushedZonesProcessedMask = 0;
			npc.tornZonesProcessedMask = 0;
			npc.tornImpulseLen = 0.0f;
			npc.tornLandingSmearSpawned = false;
		} else {
			if (newlyCreated || prevPosture != posture) {
				npc.deathVariant = Math.floorMod(npc.npcId * 31 + entry.eventSeq() * 17, 4);
			}
			npc.deadAgeS += dt;
		}

		// Handle posture transitions cleanly before solving current frame.
		boolean usePbdTorn = posture == NpcPosture.DEAD_TORN_OPEN && shouldUsePbdForTornOpen(entry);
		if (posture == NpcPosture.KNOCKED_DOWN || posture == NpcPosture.DEAD_INTACT || usePbdTorn) {
			if (!npc.pbdInitialized
				|| (postureChanged && prevPosture != NpcPosture.KNOCKED_DOWN && prevPosture != NpcPosture.DEAD_INTACT)) {
				initPbdFromCurrentPose(npc, entry, groundY, world);
			}
		} else {
			if (posture == NpcPosture.GETTING_UP && (postureChanged || !npc.getUpSnapshotValid)) {
				captureGetUpStartPose(npc, groundY);
			}
			if (posture == NpcPosture.STANDING || posture == NpcPosture.LEANING) {
				npc.pbdInitialized = false;
				npc.getUpSnapshotValid = false;
			}
		}

		// Fire one-shot gore, detached limbs, blood pools, splatters, blood mist, and bloody tracks on eventSeq transitions.
		if (newEvent || (postureChanged && (posture == NpcPosture.DEAD_CRUSHED || posture == NpcPosture.DEAD_TORN_OPEN))) {
			if (posture == NpcPosture.DEAD_CRUSHED) {
				onCrushEvent(npc, entry, groundY, vehicles, vfxPool);
			} else if (posture == NpcPosture.DEAD_TORN_OPEN) {
				boolean wasAlreadyDead = !newlyCreated && (prevPosture == NpcPosture.DEAD_INTACT
					|| prevPosture == NpcPosture.DEAD_CRUSHED
					|| prevPosture == NpcPosture.DEAD_TORN_OPEN);
				onTornOpenEvent(npc, entry, groundY, vfxPool, wasAlreadyDead);
			} else if (posture == NpcPosture.DEAD_INTACT && npc.pbdInitialized && !postureChanged) {
				float[] imp = entry.impulse();
				float ix = finiteOrZero(imp[0]);
				float iy = finiteOrZero(imp[1]);
				float iz = finiteOrZero(imp[2]);
				if (ix * ix + iy * iy + iz * iz > 1e-4f) {
					for (int i = 0; i < NODE_COUNT; i++) {
						float scale = (i == N_HEAD || i == N_CHEST) ? 0.65f : 0.45f;
						float jitter = (((npc.npcId + entry.eventSeq() * 19 + i * 37) & 15) / 15.0f - 0.5f) * 0.45f;
						addNodeVel(npc.nodes[i], ix * scale + jitter, iy * scale, iz * scale - jitter * 0.8f);
					}
				}
			}
		}
		npc.lastEventSeq = entry.eventSeq();
		npc.prevPosture = posture;

		boolean underTank = isUnderAnyVehicle(npc.smoothX, npc.smoothZ, vehicles);

		switch (posture) {
			case STANDING -> solveStandingPose(npc, groundY, dt);
			case LEANING -> solveLeaningPose(npc, entry, groundY, dt);
			case KNOCKED_DOWN, DEAD_INTACT -> solvePbdRagdoll(npc, entry, groundY, underTank, dt, world);
			case GETTING_UP -> solveGettingUpPose(npc, entry, groundY);
			case DEAD_CRUSHED -> solveCrushedPose(npc, entry, groundY, dt);
			case DEAD_TORN_OPEN -> {
				if (usePbdTorn) {
					solvePbdRagdoll(npc, entry, groundY, underTank, dt, world);
				} else {
					solveTornOpenPose(npc, entry, groundY, dt, world, vfxPool);
				}
			}
		}

		// Spawn a growing crimson pool directly under a settled knocked-back blown-open or shot-down corpse.
		if ((posture == NpcPosture.DEAD_TORN_OPEN || posture == NpcPosture.DEAD_INTACT)
			&& !npc.isObliterated()
			&& !npc.restingBloodPoolSpawned && vfxPool != null) {
			float[] vel = entry.vel();
			double horizSpd = Math.hypot(finiteOrZero(vel[0]), finiteOrZero(vel[2]));
			double smoothLag = Math.hypot(tx - npc.smoothX, tz - npc.smoothZ);
			if ((horizSpd < 0.35 && smoothLag < 0.25 && npc.deadAgeS >= 0.35f) || npc.deadAgeS >= 1.25f) {
				LimbPose torso = npc.limbs[SoldierLimb.TORSO.index];
				double restGy = sampleGroundY(world, torso.x, torso.y, torso.z, groundY);
				boolean intactDead = posture == NpcPosture.DEAD_INTACT;
				float startR = intactDead ? 0.26f : 0.45f;
				float maxR = intactDead ? 0.92f : 1.45f;
				float alpha = intactDead ? 0.84f : 0.94f;
				vfxPool.spawnBloodPool(
					torso.x, restGy + BLOOD_GROUND_EPS + 0.002, torso.z,
					npc.smoothYaw, startR, maxR, 2.4f, alpha
				);
				npc.restingBloodPoolSpawned = true;
			}
		}

		applyDestroyedLimbVisibility(npc, posture, entry.destroyedZonesMask());
		stepDetachedLimbs(npc, dt, world, vfxPool);
		stepGibs(npc, dt, world, vfxPool);

		if (newlyCreated) {
			for (LimbPose lp : npc.limbs) {
				lp.snapPrev();
			}
		}
	}

	private static boolean shouldUsePbdForTornOpen(RagdollNpcEntry entry) {
		int mask = entry.destroyedZonesMask();
		if ((mask & BIT_OBLITERATED) != 0) {
			return false;
		}
		boolean hasCavity = (mask & MASK_TORSO_CAVITY) != 0;
		float[] imp = entry.impulse();
		float ix = finiteOrZero(imp[0]);
		float iy = finiteOrZero(imp[1]);
		float iz = finiteOrZero(imp[2]);
		float impLen = (float) Math.sqrt(ix * ix + iy * iy + iz * iz);
		return !(hasCavity && impLen > 6.0f);
	}

	private void solveStandingPose(TrackedNpc npc, double groundY, float dt) {
		npc.smoothLeanProgress = 0.0f;
		if (npc.flinchAgeS < npc.flinchDurationS) {
			npc.flinchAgeS += dt;
		}
		float flinchEnv = computeHitFlinchEnvelope(npc.flinchAgeS, npc.flinchDurationS) * npc.flinchStrength01;
		float yaw = npc.smoothYaw;
		float breath = (float) Math.sin(npc.ageS * 2.3f + npc.npcId * 1.1f) * 0.014f;
		Quaternionf baseRot = new Quaternionf().rotationY(yaw);

		RagdollNpcEntry entry = npc.latestEntry;
		int weaponVis = entry != null ? entry.weaponVisualId() : 0;
		int aiFlags = entry != null ? entry.aiFlags() : 0;
		boolean hasWeapon = weaponVis > 0;
		boolean isPistol = weaponVis == com.sector0.client.protocol.Sector0Messages.NPC_WEAPON_VISUAL_GLOCK17
			|| weaponVis == com.sector0.client.protocol.Sector0Messages.NPC_WEAPON_VISUAL_DEAGLE;
		boolean wantCrouch = (aiFlags & com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_CROUCHING) != 0;
		boolean wantAim = hasWeapon && (aiFlags & com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_AIMING) != 0;
		boolean wantFire = hasWeapon && (aiFlags & com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_FIRING) != 0;
		boolean wantSprint = (aiFlags & com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_SPRINTING) != 0;
		boolean wantReload = hasWeapon && (aiFlags & com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_RELOADING) != 0;
		if (wantReload) {
			npc.reloadElapsedS = Math.min(2.35f, npc.reloadElapsedS + dt);
		} else {
			npc.reloadElapsedS = 0.0f;
		}

		float[] vel = entry != null ? entry.vel() : new float[3];
		float netSpd = (float) Math.hypot(finiteOrZero(vel[0]), finiteOrZero(vel[2]));
		float smoothSpd = dt > 1e-4f
			? (float) (Math.hypot(npc.smoothX - npc.prevSmoothX, npc.smoothZ - npc.prevSmoothZ) / dt)
			: 0.0f;
		float horizSpd = Math.max(netSpd, smoothSpd);
		float targetMove01 = Math.clamp(horizSpd / 2.6f, 0.0f, 1.35f);

		float smoothAlpha = InterpolationMath.expSmoothingAlpha(12.0f, dt);
		float recoilAlpha = InterpolationMath.expSmoothingAlpha(wantFire ? 28.0f : 14.0f, dt);
		npc.smoothMove01 = InterpolationMath.lerp(npc.smoothMove01, targetMove01, smoothAlpha);
		npc.smoothCrouch01 = InterpolationMath.lerp(npc.smoothCrouch01, wantCrouch ? 1.0f : 0.0f, smoothAlpha);
		npc.smoothAim01 = InterpolationMath.lerp(npc.smoothAim01, wantAim ? 1.0f : 0.0f, smoothAlpha);
		npc.smoothRecoil01 = InterpolationMath.lerp(npc.smoothRecoil01, wantFire ? 1.0f : 0.0f, recoilAlpha);
		if (npc.smoothMove01 > 0.04f) {
			float cadence = (wantSprint ? 11.5f : 7.8f) * Math.clamp(npc.smoothMove01, 0.35f, 1.35f);
			npc.walkCycleRad = (npc.walkCycleRad + cadence * dt) % ((float) (Math.PI * 2.0));
			npc.walkPosAccum = (npc.walkPosAccum + Math.max(0.4f, horizSpd) * dt * 2.15f) % 10000.0f;
		}

		float crouch = npc.smoothCrouch01;
		float aim = npc.smoothAim01;
		float recoil = npc.smoothRecoil01;
		float strideSin = (float) Math.sin(npc.walkCycleRad);
		float strideCos = (float) Math.cos(npc.walkCycleRad);
		float moveAmp = Math.clamp(npc.smoothMove01, 0.0f, 1.25f) * (1.0f - 0.35f * crouch);

		float walkBobY = Math.abs(strideSin) * 0.045f * moveAmp;
		float crouchDropY = -0.25f * crouch;

		float torPitch = 0.24f * crouch + (wantSprint ? 0.14f : 0.04f) * moveAmp - 0.06f * recoil;
		float torYaw = hasWeapon ? (-0.22f * aim) : 0.0f;
		float torRoll = 0.0f;
		float headPitch = -0.14f * crouch - 0.05f * recoil;
		float headYaw = (1.0f - aim) * ((float) Math.sin(npc.ageS * 0.9f + npc.npcId) * 0.06f) + 0.14f * aim;
		float headRoll = 0.0f;

		float lArmPitch, lArmYaw = 0.0f, lArmRoll;
		float rArmPitch, rArmYaw = 0.0f, rArmRoll;
		if (hasWeapon) {
			if (isPistol) {
				// Low-ready -> two-handed extended pistol stance.
				rArmPitch = InterpolationMath.lerp(-0.55f, -1.42f, aim) - 0.16f * recoil;
				rArmYaw = InterpolationMath.lerp(0.10f, 0.18f, aim);
				rArmRoll = 0.06f;
				lArmPitch = InterpolationMath.lerp(-0.48f, -1.38f, aim) - 0.14f * recoil;
				lArmYaw = InterpolationMath.lerp(-0.18f, -0.34f, aim);
				lArmRoll = -0.06f;
			} else {
				// Low-ready tactical rifle carry -> crisp shouldered two-handed aim stance.
				rArmPitch = InterpolationMath.lerp(-0.62f, -1.36f, aim) - 0.13f * recoil;
				rArmYaw = InterpolationMath.lerp(0.18f, 0.12f, aim);
				rArmRoll = InterpolationMath.lerp(0.14f, 0.05f, aim);
				lArmPitch = InterpolationMath.lerp(-0.78f, -1.26f, aim) - 0.11f * recoil;
				lArmYaw = InterpolationMath.lerp(-0.52f, -0.44f, aim);
				lArmRoll = InterpolationMath.lerp(-0.18f, -0.10f, aim);
			}
		} else {
			lArmPitch = 0.04f - strideSin * 0.55f * moveAmp;
			rArmPitch = -0.04f + strideSin * 0.55f * moveAmp;
			lArmRoll = -0.07f;
			rArmRoll = 0.07f;
		}
		float lLegPitch = strideSin * 0.62f * moveAmp + 0.34f * crouch;
		float rLegPitch = -strideSin * 0.62f * moveAmp - 0.22f * crouch;
		float dropY = crouchDropY + walkBobY;
		if (flinchEnv > 1e-4f) {
			float dx = npc.flinchLocalDirX;
			float dz = npc.flinchLocalDirZ;
			switch (npc.flinchLimb) {
				case HEAD -> {
					headPitch += dz * 0.52f * flinchEnv;
					headRoll -= dx * 0.44f * flinchEnv;
					torPitch += dz * 0.16f * flinchEnv;
					lArmPitch -= 0.22f * flinchEnv;
					rArmPitch -= 0.22f * flinchEnv;
				}
				case LEFT_ARM -> {
					torYaw += 0.36f * flinchEnv;
					torRoll -= 0.16f * flinchEnv;
					lArmPitch -= 0.62f * flinchEnv;
					lArmRoll -= 0.48f * flinchEnv;
					headYaw -= 0.24f * flinchEnv;
				}
				case RIGHT_ARM -> {
					torYaw -= 0.36f * flinchEnv;
					torRoll += 0.16f * flinchEnv;
					rArmPitch -= 0.62f * flinchEnv;
					rArmRoll += 0.48f * flinchEnv;
					headYaw += 0.24f * flinchEnv;
				}
				case LEFT_LEG -> {
					dropY -= 0.085f * flinchEnv;
					torPitch += 0.26f * flinchEnv;
					lLegPitch += 0.44f * flinchEnv;
					lArmRoll -= 0.28f * flinchEnv;
					rArmRoll += 0.24f * flinchEnv;
				}
				case RIGHT_LEG -> {
					dropY -= 0.085f * flinchEnv;
					torPitch += 0.26f * flinchEnv;
					rLegPitch += 0.44f * flinchEnv;
					lArmRoll -= 0.24f * flinchEnv;
					rArmRoll += 0.28f * flinchEnv;
				}
				default -> { // TORSO
					dropY -= 0.035f * flinchEnv;
					torPitch += dz * 0.36f * flinchEnv;
					torRoll -= dx * 0.22f * flinchEnv;
					torYaw += dx * 0.28f * flinchEnv;
					headPitch -= dz * 0.20f * flinchEnv;
					lArmPitch -= 0.34f * flinchEnv;
					rArmPitch -= 0.34f * flinchEnv;
					lArmRoll -= 0.28f * flinchEnv;
					rArmRoll += 0.28f * flinchEnv;
				}
			}
		}

		float torsoCenterZ = 0.07f * crouch;
		float shoulderY = SHOULDER_Y + breath + dropY - 0.03f * crouch;
		float shoulderZ = torsoCenterZ + (float) Math.sin(torPitch) * (TORSO_LEN * 0.42f);

		setLimbLocal(npc, SoldierLimb.TORSO, npc.smoothX, groundY, npc.smoothZ, baseRot,
			0.0f, TORSO_CENTER_Y + breath + dropY, torsoCenterZ, torPitch, torYaw, torRoll);
		setLimbLocal(npc, SoldierLimb.HEAD, npc.smoothX, groundY, npc.smoothZ, baseRot,
			0.0f, HEAD_CENTER_Y + breath * 1.15f + dropY - 0.02f * crouch, shoulderZ, headPitch, headYaw, headRoll);

		// Pivot arms cleanly around shoulder sockets so shoulders never detach when raising a rifle.
		Quaternionf lArmLocal = new Quaternionf().rotationYXZ(lArmYaw + torYaw * 0.5f, lArmPitch, lArmRoll);
		Vector3f lArmOff = lArmLocal.transform(new Vector3f(0.0f, -ARM_LEN * 0.5f, 0.0f));
		setLimbLocal(npc, SoldierLimb.LEFT_ARM, npc.smoothX, groundY, npc.smoothZ, baseRot,
			SHOULDER_HALF_X + lArmOff.x, shoulderY + lArmOff.y, shoulderZ + lArmOff.z,
			lArmPitch, lArmYaw + torYaw * 0.5f, lArmRoll);

		Quaternionf rArmLocal = new Quaternionf().rotationYXZ(rArmYaw + torYaw * 0.5f, rArmPitch, rArmRoll);
		Vector3f rArmOff = rArmLocal.transform(new Vector3f(0.0f, -ARM_LEN * 0.5f, 0.0f));
		setLimbLocal(npc, SoldierLimb.RIGHT_ARM, npc.smoothX, groundY, npc.smoothZ, baseRot,
			-SHOULDER_HALF_X + rArmOff.x, shoulderY + rArmOff.y, shoulderZ + rArmOff.z,
			rArmPitch, rArmYaw + torYaw * 0.5f, rArmRoll);

		// Pivot legs cleanly around hip sockets so stride and crouch keep feet grounded with zero hip gap.
		float hipY = HIP_Y + dropY * 0.72f;
		float hipZ = -0.05f * crouch;
		Quaternionf lLegLocal = new Quaternionf().rotationYXZ(0.0f, lLegPitch, 0.0f);
		Vector3f lLegOff = lLegLocal.transform(new Vector3f(0.0f, -LEG_LEN * 0.5f, 0.0f));
		float lLegGroundFix = Math.max(0.0f, (LEG_LEN * 0.5f) - (hipY + lLegOff.y));
		setLimbLocal(npc, SoldierLimb.LEFT_LEG, npc.smoothX, groundY, npc.smoothZ, baseRot,
			HIP_HALF_X + lLegOff.x, hipY + lLegOff.y + lLegGroundFix, hipZ + lLegOff.z + strideCos * 0.02f * moveAmp,
			lLegPitch, 0.0f, 0.0f);

		Quaternionf rLegLocal = new Quaternionf().rotationYXZ(0.0f, rLegPitch, 0.0f);
		Vector3f rLegOff = rLegLocal.transform(new Vector3f(0.0f, -LEG_LEN * 0.5f, 0.0f));
		float rLegGroundFix = Math.max(0.0f, (LEG_LEN * 0.5f) - (hipY + rLegOff.y));
		setLimbLocal(npc, SoldierLimb.RIGHT_LEG, npc.smoothX, groundY, npc.smoothZ, baseRot,
			-HIP_HALF_X + rLegOff.x, hipY + rLegOff.y + rLegGroundFix, hipZ + rLegOff.z - strideCos * 0.02f * moveAmp,
			rLegPitch, 0.0f, 0.0f);
	}

	private void solveLeaningPose(TrackedNpc npc, RagdollNpcEntry entry, double groundY, float dt) {
		float targetProg = Math.clamp(finiteOrZero(entry.animProgress()), 0.0f, 1.0f);
		float alpha = InterpolationMath.expSmoothingAlpha(16.0f, dt);
		npc.smoothLeanProgress = InterpolationMath.lerp(npc.smoothLeanProgress, targetProg, alpha);
		float p = npc.smoothLeanProgress;

		float leanDir = finiteOrZero(entry.leanDirRad());
		float leanAngle = p * MAX_LEAN_RAD;
		// Matches server lean_dir_vec(angle) = (sin(angle), 0, cos(angle)).
		float lx = (float) Math.sin(leanDir);
		float lz = (float) Math.cos(leanDir);

		// Tipping world +Y toward (lx, 0, lz) pivots cleanly from the ankles around axis (lz, 0, -lx).
		Quaternionf leanTilt = new Quaternionf().fromAxisAngleRad(lz, 0.0f, -lx, leanAngle);
		Quaternionf yawQ = new Quaternionf().rotationY(npc.smoothYaw);
		Quaternionf upperWorldRot = new Quaternionf(leanTilt).mul(yawQ).normalize();

		// Pivot upper body from feet on the ground so torso & head lean away from the pushing tank hull.
		Vector3f torsoPivot = upperWorldRot.transform(new Vector3f(0.0f, TORSO_CENTER_Y, 0.0f));
		setLimbWorld(npc, SoldierLimb.TORSO,
			npc.smoothX + torsoPivot.x, Math.max(groundY + 0.28, groundY + torsoPivot.y), npc.smoothZ + torsoPivot.z,
			upperWorldRot);

		Quaternionf headExtra = new Quaternionf().rotationX(0.18f * p);
		Quaternionf headRot = new Quaternionf(upperWorldRot).mul(headExtra).normalize();
		Vector3f headPivot = upperWorldRot.transform(new Vector3f(0.0f, HEAD_CENTER_Y, 0.0f));
		setLimbWorld(npc, SoldierLimb.HEAD,
			npc.smoothX + headPivot.x, Math.max(groundY + 0.35, groundY + headPivot.y), npc.smoothZ + headPivot.z,
			headRot);

		// Instinctive bracing arms flailing backward/outward against the oncoming tank.
		Vector3f lShoulder = upperWorldRot.transform(new Vector3f(SHOULDER_HALF_X, SHOULDER_Y, 0.0f));
		Quaternionf lArmRot = new Quaternionf(upperWorldRot).rotateX(0.78f * p).rotateZ(-0.58f * p).normalize();
		Vector3f lArmOff = lArmRot.transform(new Vector3f(0.0f, -ARM_LEN * 0.5f, 0.0f));
		setLimbWorld(npc, SoldierLimb.LEFT_ARM,
			npc.smoothX + lShoulder.x + lArmOff.x,
			Math.max(groundY + 0.14, groundY + lShoulder.y + lArmOff.y),
			npc.smoothZ + lShoulder.z + lArmOff.z,
			lArmRot);

		Vector3f rShoulder = upperWorldRot.transform(new Vector3f(-SHOULDER_HALF_X, SHOULDER_Y, 0.0f));
		Quaternionf rArmRot = new Quaternionf(upperWorldRot).rotateX(0.62f * p).rotateZ(0.66f * p).normalize();
		Vector3f rArmOff = rArmRot.transform(new Vector3f(0.0f, -ARM_LEN * 0.5f, 0.0f));
		setLimbWorld(npc, SoldierLimb.RIGHT_ARM,
			npc.smoothX + rShoulder.x + rArmOff.x,
			Math.max(groundY + 0.14, groundY + rShoulder.y + rArmOff.y),
			npc.smoothZ + rShoulder.z + rArmOff.z,
			rArmRot);

		// Asymmetric stumbling stride: one foot plants rearward to brace, the other steps along leanDir.
		Vector3f hipCenter = upperWorldRot.transform(new Vector3f(0.0f, HIP_Y, 0.0f));
		Vector3f leftVec = yawQ.transform(new Vector3f(1.0f, 0.0f, 0.0f));
		double lHipX = npc.smoothX + hipCenter.x + leftVec.x * HIP_HALF_X;
		double lHipY = Math.max(groundY + 0.25, groundY + hipCenter.y);
		double lHipZ = npc.smoothZ + hipCenter.z + leftVec.z * HIP_HALF_X;
		double lFootX = npc.smoothX + leftVec.x * (HIP_HALF_X + 0.06f * p) - lx * (0.20f * p);
		double lFootZ = npc.smoothZ + leftVec.z * (HIP_HALF_X + 0.06f * p) - lz * (0.20f * p);
		placeLimbBetween(npc, SoldierLimb.LEFT_LEG, lHipX, lHipY, lHipZ, lFootX, groundY + 0.04, lFootZ, leftVec);

		double rHipX = npc.smoothX + hipCenter.x - leftVec.x * HIP_HALF_X;
		double rHipY = Math.max(groundY + 0.25, groundY + hipCenter.y);
		double rHipZ = npc.smoothZ + hipCenter.z - leftVec.z * HIP_HALF_X;
		double rFootX = npc.smoothX - leftVec.x * (HIP_HALF_X + 0.08f * p) + lx * (0.34f * p);
		double rFootZ = npc.smoothZ - leftVec.z * (HIP_HALF_X + 0.08f * p) + lz * (0.34f * p);
		placeLimbBetween(npc, SoldierLimb.RIGHT_LEG, rHipX, rHipY, rHipZ, rFootX, groundY + 0.05, rFootZ, leftVec);
	}

	private void initPbdFromCurrentPose(TrackedNpc npc, RagdollNpcEntry entry, double groundY, SolidBlockQuery world) {
		float yaw = npc.smoothYaw;
		float leanDir = finiteOrZero(entry.leanDirRad());
		float lx = (float) Math.sin(leanDir);
		float lz = (float) Math.cos(leanDir);

		float[] vel = entry.vel();
		float[] imp = entry.impulse();
		float vx = clampSpeed(finiteOrZero(vel[0]) + finiteOrZero(imp[0]) * 0.45f);
		float vy = clampSpeed(finiteOrZero(vel[1]) + finiteOrZero(imp[1]) * 0.35f);
		float vz = clampSpeed(finiteOrZero(vel[2]) + finiteOrZero(imp[2]) * 0.45f);

		double bx = npc.smoothX;
		double baseY = Math.max(groundY, npc.smoothY);
		double bz = npc.smoothZ;
		double[] mtv = new double[6];
		if (world != null && HumanoidRagdollSolver.PbdSkeleton.resolveVoxelSphere(world, bx, baseY + 0.62, bz, 0.24, mtv)) {
			bx = mtv[0];
			bz = mtv[2];
		}

		// Derive real bullet/impact travel axis from incoming impulse/velocity first, falling back to leanDirRad
		float rawImpX = finiteOrZero(imp[0]) + finiteOrZero(vel[0]) * 0.55f;
		float rawImpZ = finiteOrZero(imp[2]) + finiteOrZero(vel[2]) * 0.55f;
		float rawImpLen = (float) Math.hypot(rawImpX, rawImpZ);
		float hitDirX;
		float hitDirZ;
		if (rawImpLen > 0.15f) {
			hitDirX = rawImpX / rawImpLen;
			hitDirZ = rawImpZ / rawImpLen;
		} else if (Math.abs(lx) + Math.abs(lz) > 0.1f) {
			hitDirX = lx;
			hitDirZ = lz;
		} else {
			hitDirX = (float) Math.sin(yaw);
			hitDirZ = (float) Math.cos(yaw);
		}

		// High-entropy per-NPC/per-shot hash so lined-up NPCs hit from the same angle fall organically & chaotically!
		int seed = npc.npcId * 73856093 ^ entry.eventSeq() * 19349663
			^ ((int) Math.round(bx * 100.0) * 83492791) ^ ((int) Math.round(bz * 100.0) * 265443576)
			^ (entry.destroyedZonesMask() * 97);
		seed ^= (seed >>> 16);
		seed *= 0x45d9f3b;
		seed ^= (seed >>> 16);
		int archetype = Math.floorMod(seed, 6);
		float jitterAngle = (((seed >>> 4) & 255) / 255.0f - 0.5f) * 0.85f;
		float cosJ = (float) Math.cos(jitterAngle);
		float sinJ = (float) Math.sin(jitterAngle);
		float chaosDirX = hitDirX * cosJ - hitDirZ * sinJ;
		float chaosDirZ = hitDirX * sinJ + hitDirZ * cosJ;
		float chaosSideX = chaosDirZ;
		float chaosSideZ = -chaosDirX;
		float chaosSign = ((seed >>> 12) & 1) == 0 ? 1.0f : -1.0f;
		float energyScale = 0.85f + (((seed >>> 13) & 63) / 63.0f) * 0.55f;

		// Start PBD ragdoll seamlessly from the live STANDING, LEANING, or GETTING_UP limb pose (ZERO death teleport!)
		boolean hadLivePose = npc.limbs[SoldierLimb.TORSO.index].posed
			&& npc.limbs[SoldierLimb.TORSO.index].y > groundY + 0.25
			&& (npc.prevPosture == NpcPosture.STANDING
				|| npc.prevPosture == NpcPosture.LEANING
				|| npc.prevPosture == NpcPosture.GETTING_UP);
		if (hadLivePose) {
			LimbPose torso = npc.limbs[SoldierLimb.TORSO.index];
			LimbPose head = npc.limbs[SoldierLimb.HEAD.index];
			LimbPose lArm = npc.limbs[SoldierLimb.LEFT_ARM.index];
			LimbPose rArm = npc.limbs[SoldierLimb.RIGHT_ARM.index];
			LimbPose lLeg = npc.limbs[SoldierLimb.LEFT_LEG.index];
			LimbPose rLeg = npc.limbs[SoldierLimb.RIGHT_LEG.index];

			// Differential directional bullet impulse + chaotic fall archetype (head whip, shoulder twist, knee buckle)
			float impMag = Math.max(1.35f, Math.min(3.8f, rawImpLen)) * energyScale;
			float headKick;
			float chestKick;
			float pelvisKick;
			float spinTorque;
			float lateralSlump;
			float kneeBuckle;
			float armFlailY;
			switch (archetype) {
				case 0 -> { // Crumple-down headshot: head snaps back along bullet vector, knees fold forward-sideways
					headKick = impMag * 1.45f;
					chestKick = impMag * 0.95f;
					pelvisKick = impMag * 0.28f;
					spinTorque = chaosSign * 0.95f;
					lateralSlump = chaosSign * 0.55f;
					kneeBuckle = -0.75f;
					armFlailY = 0.25f;
				}
				case 1 -> { // Clockwise torso twist collapse
					headKick = impMag * 1.25f;
					chestKick = impMag * 1.10f;
					pelvisKick = impMag * 0.50f;
					spinTorque = 1.95f;
					lateralSlump = 0.90f;
					kneeBuckle = 0.35f;
					armFlailY = 0.55f;
				}
				case 2 -> { // Counter-clockwise shoulder spin collapse
					headKick = impMag * 1.25f;
					chestKick = impMag * 1.10f;
					pelvisKick = impMag * 0.50f;
					spinTorque = -1.95f;
					lateralSlump = -0.90f;
					kneeBuckle = -0.35f;
					armFlailY = 0.55f;
				}
				case 3 -> { // Violent backward whip along bullet trajectory with arms flailing outward
					headKick = impMag * 1.75f;
					chestKick = impMag * 1.35f;
					pelvisKick = impMag * 0.72f;
					spinTorque = chaosSign * 0.65f;
					lateralSlump = chaosSign * 0.45f;
					kneeBuckle = 0.15f;
					armFlailY = 0.95f;
				}
				case 4 -> { // Staggered forward-angled fold (hips kick back, chest drops over knees)
					headKick = impMag * 0.75f;
					chestKick = impMag * 0.65f;
					pelvisKick = -impMag * 0.48f;
					spinTorque = chaosSign * 1.35f;
					lateralSlump = chaosSign * 1.15f;
					kneeBuckle = -0.55f;
					armFlailY = -0.15f;
				}
				default -> { // Sideways ragdoll slump perpendicular to bullet line
					headKick = impMag * 1.05f;
					chestKick = impMag * 0.85f;
					pelvisKick = impMag * 0.35f;
					spinTorque = chaosSign * 1.45f;
					lateralSlump = chaosSign * 1.65f;
					kneeBuckle = chaosSign * 0.45f;
					armFlailY = 0.35f;
				}
			}

			Vector3f tUp = torso.rot.transform(new Vector3f(0.0f, 1.0f, 0.0f));
			float pelVx = clampSpeed(vx * 0.45f + chaosDirX * pelvisKick + chaosSideX * (lateralSlump * 0.45f));
			float pelVz = clampSpeed(vz * 0.45f + chaosDirZ * pelvisKick + chaosSideZ * (lateralSlump * 0.45f));
			float chVx = clampSpeed(vx * 0.55f + chaosDirX * chestKick + chaosSideX * lateralSlump);
			float chVz = clampSpeed(vz * 0.55f + chaosDirZ * chestKick + chaosSideZ * lateralSlump);
			float hdVx = clampSpeed(vx * 0.65f + chaosDirX * headKick + chaosSideX * (lateralSlump * 1.25f));
			float hdVz = clampSpeed(vz * 0.65f + chaosDirZ * headKick + chaosSideZ * (lateralSlump * 1.25f));

			npc.nodes[N_PELVIS].set(
				torso.x - tUp.x * 0.34, Math.max(groundY + 0.16, torso.y - tUp.y * 0.34), torso.z - tUp.z * 0.34,
				pelVx, clampSpeed(vy * 0.40f - 0.35f), pelVz
			);
			npc.nodes[N_CHEST].set(
				torso.x + tUp.x * 0.34, Math.max(groundY + 0.20, torso.y + tUp.y * 0.34), torso.z + tUp.z * 0.34,
				chVx, clampSpeed(vy * 0.55f + 0.25f), chVz
			);
			npc.nodes[N_HEAD].set(
				head.x, Math.max(groundY + 0.24, head.y), head.z,
				hdVx, clampSpeed(vy * 0.70f + 0.48f), hdVz
			);
			npc.nodes[N_LHAND].set(
				lArm.x, Math.max(groundY + 0.14, lArm.y - 0.22), lArm.z,
				clampSpeed(chVx + chaosSideX * 0.95f + chaosDirX * (0.45f + spinTorque)),
				clampSpeed(vy * 0.50f + armFlailY),
				clampSpeed(chVz + chaosSideZ * 0.95f + chaosDirZ * (0.45f + spinTorque))
			);
			npc.nodes[N_RHAND].set(
				rArm.x, Math.max(groundY + 0.14, rArm.y - 0.22), rArm.z,
				clampSpeed(chVx - chaosSideX * 0.95f + chaosDirX * (0.35f - spinTorque)),
				clampSpeed(vy * 0.50f + armFlailY * 0.7f),
				clampSpeed(chVz - chaosSideZ * 0.95f + chaosDirZ * (0.35f - spinTorque))
			);
			npc.nodes[N_LFOOT].set(
				lLeg.x, Math.max(groundY + 0.13, lLeg.y - 0.34), lLeg.z,
				clampSpeed(vx * 0.15f + chaosDirX * kneeBuckle + chaosSideX * 0.35f),
				clampSpeed(vy * 0.15f),
				clampSpeed(vz * 0.15f + chaosDirZ * kneeBuckle + chaosSideZ * 0.35f)
			);
			npc.nodes[N_RFOOT].set(
				rLeg.x, Math.max(groundY + 0.13, rLeg.y - 0.34), rLeg.z,
				clampSpeed(vx * 0.15f - chaosDirX * (kneeBuckle * 0.7f) - chaosSideX * 0.35f),
				clampSpeed(vy * 0.15f),
				clampSpeed(vz * 0.15f - chaosDirZ * (kneeBuckle * 0.7f) - chaosSideZ * 0.35f)
			);
		} else {
			// Fallback for freshly streamed already-dead corpses: natural wall-safe asymmetric sprawl along chaosDir!
			float fallX = chaosDirX;
			float fallZ = chaosDirZ;
			if (world != null && HumanoidRagdollSolver.PbdSkeleton.resolveVoxelSphere(
				world, bx + fallX * 0.65, baseY + 0.85, bz + fallZ * 0.65, 0.26, mtv
			)) {
				double wnx = mtv[3];
				double wnz = mtv[5];
				double wnLen = Math.hypot(wnx, wnz);
				if (wnLen > 1e-4) {
					wnx /= wnLen;
					wnz /= wnLen;
					double into = fallX * wnx + fallZ * wnz;
					if (into < 0.0) {
						fallX = (float) (fallX - into * 1.35 * wnx);
						fallZ = (float) (fallZ - into * 1.35 * wnz);
						float fl = (float) Math.hypot(fallX, fallZ);
						if (fl > 1e-4f) {
							fallX /= fl;
							fallZ /= fl;
						} else {
							fallX = (float) wnx;
							fallZ = (float) wnz;
						}
					}
				}
			}
			float sideX = fallZ;
			float sideZ = -fallX;
			int poseStyle = Math.floorMod(seed, 4);
			float sideBias = switch (poseStyle) {
				case 0 -> 0.14f;
				case 1 -> -0.22f;
				case 2 -> 0.28f;
				default -> -0.10f;
			};
			float lArmFwd = (poseStyle == 1 || poseStyle == 3) ? 0.52f : 0.26f;
			float rArmFwd = (poseStyle == 0 || poseStyle == 2) ? 0.48f : 0.18f;
			float legSkew = (poseStyle & 1) == 0 ? 0.14f : -0.16f;
			float spinPush = (poseStyle == 1 ? -1.0f : (poseStyle == 2 ? 1.0f : 0.0f)) * 0.85f;

			npc.nodes[N_PELVIS].set(bx, baseY + 0.62, bz, vx * 0.90f, vy, vz * 0.90f);
			npc.nodes[N_CHEST].set(bx + fallX * 0.34 + sideX * (sideBias * 0.35f), baseY + 0.94,
				bz + fallZ * 0.34 + sideZ * (sideBias * 0.35f),
				vx * 1.10f + sideX * spinPush, vy, vz * 1.10f + sideZ * spinPush);
			npc.nodes[N_HEAD].set(bx + fallX * 0.54 + sideX * (sideBias * 0.55f), baseY + 1.16,
				bz + fallZ * 0.54 + sideZ * (sideBias * 0.55f),
				vx * 1.16f + sideX * (spinPush * 1.1f), vy, vz * 1.16f + sideZ * (spinPush * 1.1f));
			npc.nodes[N_LHAND].set(bx + fallX * lArmFwd + sideX * (0.50 + sideBias * 0.7f), baseY + 0.82,
				bz + fallZ * lArmFwd + sideZ * (0.50 + sideBias * 0.7f),
				vx + sideX * (1.2f + spinPush), vy, vz + sideZ * (1.2f + spinPush));
			npc.nodes[N_RHAND].set(bx + fallX * rArmFwd - sideX * (0.54 - sideBias * 0.7f), baseY + 0.78,
				bz + fallZ * rArmFwd - sideZ * (0.54 - sideBias * 0.7f),
				vx - sideX * (1.3f - spinPush), vy, vz - sideZ * (1.3f - spinPush));
			npc.nodes[N_LFOOT].set(bx - fallX * (0.42 + legSkew) + sideX * (0.22 + sideBias * 0.35f), baseY + 0.22,
				bz - fallZ * (0.42 + legSkew) + sideZ * (0.22 + sideBias * 0.35f),
				vx * 0.65f + sideX * 0.40f, vy * 0.25f, vz * 0.65f + sideZ * 0.40f);
			npc.nodes[N_RFOOT].set(bx - fallX * (0.40 - legSkew) - sideX * (0.24 - sideBias * 0.35f), baseY + 0.24,
				bz - fallZ * (0.40 - legSkew) - sideZ * (0.24 - sideBias * 0.35f),
				vx * 0.70f - sideX * 0.45f, vy * 0.25f, vz * 0.70f - sideZ * 0.45f);
		}
		// Sweep-project every spawned node from safe pelvis anchor so ZERO nodes ever start inside solid blocks!
		if (world != null) {
			double px0 = npc.nodes[N_PELVIS].x;
			double py0 = npc.nodes[N_PELVIS].y;
			double pz0 = npc.nodes[N_PELVIS].z;
			for (int i = 0; i < NODE_COUNT; i++) {
				PbdNode n = npc.nodes[i];
				sweepNpcNodeVoxels(world, px0, py0, pz0, n, mtv);
				pushNpcNodeOutOfWallsXZ(world, n, NPC_WALL_CLEARANCE_XZ[i], mtv);
			}
		}
		npc.lowEnergyTimerS = 0.0f;
		npc.pbdSleeping = false;
		npc.pbdInitialized = true;
	}

	private static boolean sweepNpcNodeVoxels(
		SolidBlockQuery world,
		double fromX,
		double fromY,
		double fromZ,
		PbdNode node,
		double[] mtv
	) {
		double r = node.clearance;
		double dx = node.x - fromX;
		double dy = node.y - fromY;
		double dz = node.z - fromZ;
		double disp = Math.sqrt(dx * dx + dy * dy + dz * dz);
		double halfClear = Math.max(0.05, 0.5 * r);
		if (disp <= halfClear) {
			if (HumanoidRagdollSolver.PbdSkeleton.resolveVoxelSphere(world, node.x, node.y, node.z, r, mtv)) {
				node.x = mtv[0];
				node.y = mtv[1];
				node.z = mtv[2];
				return true;
			}
			return false;
		}
		int steps = Math.min(16, Math.max(2, (int) Math.ceil(disp / halfClear)));
		double sx = dx / steps;
		double sy = dy / steps;
		double sz = dz / steps;
		double cx = fromX;
		double cy = fromY;
		double cz = fromZ;
		boolean hit = false;
		for (int k = 0; k < steps; k++) {
			cx += sx;
			cy += sy;
			cz += sz;
			if (HumanoidRagdollSolver.PbdSkeleton.resolveVoxelSphere(world, cx, cy, cz, r, mtv)) {
				cx = mtv[0];
				cy = mtv[1];
				cz = mtv[2];
				hit = true;
			}
		}
		node.x = cx;
		node.y = cy;
		node.z = cz;
		return hit;
	}

	private static boolean pushNpcNodeOutOfWallsXZ(SolidBlockQuery world, PbdNode n, double wallRad, double[] mtv) {
		if (world == null || wallRad <= n.clearance) {
			return false;
		}
		int by = (int) Math.floor(n.y);
		double rSq = wallRad * wallRad;
		double cx = n.x;
		double cz = n.z;
		double totX = 0.0;
		double totZ = 0.0;
		int minBx = (int) Math.floor(cx - wallRad);
		int maxBx = (int) Math.floor(cx + wallRad);
		int minBz = (int) Math.floor(cz - wallRad);
		int maxBz = (int) Math.floor(cz + wallRad);
		for (int bx = minBx; bx <= maxBx; bx++) {
			for (int bz = minBz; bz <= maxBz; bz++) {
				if (!world.isSolid(bx, by, bz)) {
					continue;
				}
				double qx = Math.max(bx, Math.min(bx + 1.0, cx));
				double qz = Math.max(bz, Math.min(bz + 1.0, cz));
				double dx = cx - qx;
				double dz = cz - qz;
				double dSq = dx * dx + dz * dz;
				if (dSq >= rSq || dSq <= 1e-12) {
					continue;
				}
				if (dx < -1e-9 && world.isSolid(bx - 1, by, bz)) {
					dx = 0.0;
				} else if (dx > 1e-9 && world.isSolid(bx + 1, by, bz)) {
					dx = 0.0;
				}
				if (dz < -1e-9 && world.isSolid(bx, by, bz - 1)) {
					dz = 0.0;
				} else if (dz > 1e-9 && world.isSolid(bx, by, bz + 1)) {
					dz = 0.0;
				}
				double adjSq = dx * dx + dz * dz;
				if (adjSq <= 1e-12 || adjSq >= rSq) {
					continue;
				}
				double d = Math.sqrt(adjSq);
				double pen = wallRad - d;
				double px = (dx / d) * pen;
				double pz = (dz / d) * pen;
				cx += px;
				cz += pz;
				totX += px;
				totZ += pz;
			}
		}
		if (totX * totX + totZ * totZ > 1e-14) {
			n.x = cx;
			n.z = cz;
			mtv[3] = totX;
			mtv[4] = 0.0;
			mtv[5] = totZ;
			return true;
		}
		return false;
	}

	private static void resolveNpcMidpointVoxels(PbdNode[] nodes, SolidBlockQuery world, double[] mtv) {
		if (world == null) {
			return;
		}
		for (int b = 0; b < NPC_BONE_PAIRS.length; b++) {
			PbdNode a = nodes[NPC_BONE_PAIRS[b][0]];
			PbdNode c = nodes[NPC_BONE_PAIRS[b][1]];
			double mx = 0.5 * (a.x + c.x);
			double my = 0.5 * (a.y + c.y);
			double mz = 0.5 * (a.z + c.z);
			if (HumanoidRagdollSolver.PbdSkeleton.resolveVoxelSphere(world, mx, my, mz, NPC_BONE_MID_CLEARANCE[b], mtv)) {
				a.x += mtv[3];
				a.y += mtv[4];
				a.z += mtv[5];
				c.x += mtv[3];
				c.y += mtv[4];
				c.z += mtv[5];
			}
		}
	}

	private void solvePbdRagdoll(
		TrackedNpc npc,
		RagdollNpcEntry entry,
		double fallbackGroundY,
		boolean underTank,
		float dt,
		SolidBlockQuery world
	) {
		float[] srvVel = entry.vel();
		float svx = clampSpeed(finiteOrZero(srvVel[0]));
		float svz = clampSpeed(finiteOrZero(srvVel[2]));
		boolean serverMoving = (svx * svx + svz * svz) > 0.08f || underTank;

		if (npc.pbdSleeping) {
			if (serverMoving) {
				npc.pbdSleeping = false;
				npc.lowEnergyTimerS = 0.0f;
			} else if (world != null) {
				for (int i = 0; i < NODE_COUNT; i++) {
					PbdNode n = npc.nodes[i];
					OptionalDouble below = world.surfaceHeightBelow(n.x, n.y + FLOOR_PROBE_HEADROOM_M, n.z, 0.8);
					if (below.isEmpty() || n.y > below.getAsDouble() + n.clearance + 0.14) {
						npc.pbdSleeping = false;
						npc.lowEnergyTimerS = 0.0f;
						break;
					}
				}
			}
		}

		if (!npc.pbdSleeping) {
			float dtSub = dt / PBD_SUBSTEPS;
			double[] preX = new double[NODE_COUNT];
			double[] preY = new double[NODE_COUNT];
			double[] preZ = new double[NODE_COUNT];
			double[] groundPerNode = new double[NODE_COUNT];
			boolean[] hitWall = new boolean[NODE_COUNT];
			double[] wallNx = new double[NODE_COUNT];
			double[] wallNz = new double[NODE_COUNT];
			double[] mtv = new double[6];

			for (int sub = 0; sub < PBD_SUBSTEPS; sub++) {
				for (int i = 0; i < NODE_COUNT; i++) {
					PbdNode n = npc.nodes[i];
					preX[i] = n.x;
					preY[i] = n.y;
					preZ[i] = n.z;
					hitWall[i] = false;
					wallNx[i] = 0.0;
					wallNz[i] = 0.0;

					n.vy -= GRAVITY_MPS2 * dtSub;
					float airDamp = (float) Math.exp(-1.15 * dtSub);
					n.vx = clampSpeed(n.vx * airDamp);
					n.vy = clampSpeed(n.vy * airDamp);
					n.vz = clampSpeed(n.vz * airDamp);

					n.x += n.vx * dtSub;
					n.y += n.vy * dtSub;
					n.z += n.vz * dtSub;

					// Sweep against 3D solid voxels BEFORE probing floor so walls NEVER act as roofs!
					if (world != null && sweepNpcNodeVoxels(world, preX[i], preY[i], preZ[i], n, mtv)) {
						if (Math.hypot(mtv[3], mtv[5]) > 1e-6) {
							hitWall[i] = true;
							wallNx[i] += mtv[3];
							wallNz[i] += mtv[5];
						}
					}
					if (world != null) {
						OptionalDouble floor = world.surfaceHeightBelow(n.x, n.y + FLOOR_PROBE_HEADROOM_M, n.z, 8.0);
						groundPerNode[i] = (floor.isPresent() && Double.isFinite(floor.getAsDouble()))
							? floor.getAsDouble()
							: fallbackGroundY;
					} else {
						groundPerNode[i] = fallbackGroundY;
					}
				}

				// Softly anchor pelvis XZ to authoritative server position ONLY when target is clear of solid walls.
				PbdNode pelvis = npc.nodes[N_PELVIS];
				double pullDx = npc.smoothX - pelvis.x;
				double pullDz = npc.smoothZ - pelvis.z;
				double shiftX = Math.clamp(pullDx * 0.14, -0.18, 0.18);
				double shiftZ = Math.clamp(pullDz * 0.14, -0.18, 0.18);
				boolean anchorBlocked = world != null
					&& HumanoidRagdollSolver.PbdSkeleton.resolveVoxelSphere(
						world, pelvis.x + shiftX, pelvis.y, pelvis.z + shiftZ, pelvis.clearance + 0.06, mtv
					);
				if (!anchorBlocked && serverMoving) {
					pelvis.x += shiftX;
					pelvis.z += shiftZ;
					for (int i = 1; i < NODE_COUNT; i++) {
						npc.nodes[i].x += shiftX * 0.45;
						npc.nodes[i].z += shiftZ * 0.45;
					}
				}

				// Phase 1 (XPBD dynamic): bone lengths + 3D voxel wall/floor/under-tank collisions.
				for (int iter = 0; iter < PBD_CONSTRAINT_ITERS; iter++) {
					enforceDistance(npc.nodes[N_PELVIS], npc.nodes[N_CHEST], 0.66, 0.90, 0.50);
					enforceDistance(npc.nodes[N_CHEST], npc.nodes[N_HEAD], 0.34, 0.92, 0.30);
					enforceDistance(npc.nodes[N_CHEST], npc.nodes[N_LHAND], 0.70, 0.80, 0.25);
					enforceDistance(npc.nodes[N_CHEST], npc.nodes[N_RHAND], 0.70, 0.80, 0.25);
					enforceDistance(npc.nodes[N_PELVIS], npc.nodes[N_LFOOT], 0.72, 0.84, 0.25);
					enforceDistance(npc.nodes[N_PELVIS], npc.nodes[N_RFOOT], 0.72, 0.84, 0.25);

					resolveNpcMidpointVoxels(npc.nodes, world, mtv);
					for (int i = 0; i < NODE_COUNT; i++) {
						PbdNode n = npc.nodes[i];
						if (world != null && HumanoidRagdollSolver.PbdSkeleton.resolveVoxelSphere(world, n.x, n.y, n.z, n.clearance, mtv)) {
							n.x = mtv[0];
							n.y = mtv[1];
							n.z = mtv[2];
							if (Math.hypot(mtv[3], mtv[5]) > 1e-6) {
								hitWall[i] = true;
								wallNx[i] += mtv[3];
								wallNz[i] += mtv[5];
							}
						}
						if (world != null && pushNpcNodeOutOfWallsXZ(world, n, NPC_WALL_CLEARANCE_XZ[i], mtv)) {
							hitWall[i] = true;
							wallNx[i] += mtv[3];
							wallNz[i] += mtv[5];
						}
						double minY = groundPerNode[i] + n.clearance;
						if (n.y < minY) {
							n.y = minY;
						}
						if (underTank) {
							double maxY = Math.max(minY, groundPerNode[i] + UNDER_TANK_CLEARANCE_Y);
							if (n.y > maxY) {
								n.y = maxY;
							}
						}
					}
				}

				// Derive velocities BEFORE split-impulse anatomical separation (kills ground & wall jitter completely!).
				float invDt = 1.0f / dtSub;
				for (int i = 0; i < NODE_COUNT; i++) {
					PbdNode n = npc.nodes[i];
					double minY = groundPerNode[i] + n.clearance;
					boolean onGround = n.y <= minY + 0.020;
					if (n.y < minY) {
						n.y = minY;
					}
					float nvx = (float) ((n.x - preX[i]) * invDt) * 0.94f;
					float nvy = (float) ((n.y - preY[i]) * invDt) * 0.94f;
					float nvz = (float) ((n.z - preZ[i]) * invDt) * 0.94f;
					if (hitWall[i]) {
						double wnLen = Math.hypot(wallNx[i], wallNz[i]);
						if (wnLen > 1e-6) {
							double wnx = wallNx[i] / wnLen;
							double wnz = wallNz[i] / wnLen;
							double vn = nvx * wnx + nvz * wnz;
							if (vn < 0.0) {
								nvx -= (float) (vn * wnx);
								nvz -= (float) (vn * wnz);
							}
							nvx *= 0.68f;
							nvz *= 0.68f;
							nvy *= 0.80f;
						}
					}
					if (onGround) {
						float horizFric = (float) Math.exp((npc.isLiving() ? -7.5 : -10.5) * dtSub);
						nvx = (serverMoving ? InterpolationMath.lerp(nvx, svx, 0.14f) : nvx) * horizFric;
						nvz = (serverMoving ? InterpolationMath.lerp(nvz, svz, 0.14f) : nvz) * horizFric;
						// Inelastic ground contact: zero bounce!
						nvy = Math.min(0.0f, nvy);
						if (nvx * nvx + nvz * nvz < 0.025f) {
							nvx = 0.0f;
							nvz = 0.0f;
						}
					}
					n.vx = clampSpeed(nvx);
					n.vy = clampSpeed(nvy);
					n.vz = clampSpeed(nvz);
				}

				// Phase 2 (XPBD split-impulse positional-only): anatomical separation + re-project bones & 3D voxels!
				for (int iter = 0; iter < PBD_SEPARATION_ITERS; iter++) {
					enforceMinDistance(npc.nodes[N_PELVIS], npc.nodes[N_HEAD], 0.86, 0.45);
					enforceMinDistance(npc.nodes[N_CHEST], npc.nodes[N_LFOOT], 1.04, 0.40);
					enforceMinDistance(npc.nodes[N_CHEST], npc.nodes[N_RFOOT], 1.04, 0.40);
					enforceMinDistance(npc.nodes[N_HEAD], npc.nodes[N_LFOOT], 1.26, 0.35);
					enforceMinDistance(npc.nodes[N_HEAD], npc.nodes[N_RFOOT], 1.26, 0.35);
					enforceMinDistance(npc.nodes[N_PELVIS], npc.nodes[N_LHAND], 0.38, 0.35);
					enforceMinDistance(npc.nodes[N_PELVIS], npc.nodes[N_RHAND], 0.38, 0.35);
					enforceMinDistance(npc.nodes[N_HEAD], npc.nodes[N_LHAND], 0.48, 0.35);
					enforceMinDistance(npc.nodes[N_HEAD], npc.nodes[N_RHAND], 0.48, 0.35);
					enforceMinDistance(npc.nodes[N_LFOOT], npc.nodes[N_RFOOT], 0.30, 0.40);
					enforceMinDistance(npc.nodes[N_LHAND], npc.nodes[N_RHAND], 0.56, 0.40);
					enforceMinDistance(npc.nodes[N_LHAND], npc.nodes[N_LFOOT], 0.56, 0.30);
					enforceMinDistance(npc.nodes[N_RHAND], npc.nodes[N_RFOOT], 0.56, 0.30);
					enforceMinDistance(npc.nodes[N_LHAND], npc.nodes[N_RFOOT], 0.56, 0.30);
					enforceMinDistance(npc.nodes[N_RHAND], npc.nodes[N_LFOOT], 0.56, 0.30);
					enforceNpcBilateralSides(npc.nodes);

					enforceDistance(npc.nodes[N_PELVIS], npc.nodes[N_CHEST], 0.66, 0.90, 0.50);
					enforceDistance(npc.nodes[N_CHEST], npc.nodes[N_HEAD], 0.34, 0.92, 0.30);
					enforceDistance(npc.nodes[N_CHEST], npc.nodes[N_LHAND], 0.70, 0.80, 0.25);
					enforceDistance(npc.nodes[N_CHEST], npc.nodes[N_RHAND], 0.70, 0.80, 0.25);
					enforceDistance(npc.nodes[N_PELVIS], npc.nodes[N_LFOOT], 0.72, 0.84, 0.25);
					enforceDistance(npc.nodes[N_PELVIS], npc.nodes[N_RFOOT], 0.72, 0.84, 0.25);

					resolveNpcMidpointVoxels(npc.nodes, world, mtv);
					for (int i = 0; i < NODE_COUNT; i++) {
						PbdNode n = npc.nodes[i];
						if (world != null && HumanoidRagdollSolver.PbdSkeleton.resolveVoxelSphere(world, n.x, n.y, n.z, n.clearance, mtv)) {
							n.x = mtv[0];
							n.y = mtv[1];
							n.z = mtv[2];
						}
						if (world != null) {
							pushNpcNodeOutOfWallsXZ(world, n, NPC_WALL_CLEARANCE_XZ[i], mtv);
						}
						double minY = groundPerNode[i] + n.clearance;
						if (n.y < minY) {
							n.y = minY;
						}
						if (underTank) {
							double maxY = Math.max(minY, groundPerNode[i] + UNDER_TANK_CLEARANCE_Y);
							if (n.y > maxY) {
								n.y = maxY;
							}
						}
					}
				}
			}

			float maxSpdSq = 0.0f;
			for (int i = 0; i < NODE_COUNT; i++) {
				PbdNode n = npc.nodes[i];
				float spdSq = n.vx * n.vx + n.vy * n.vy + n.vz * n.vz;
				if (spdSq > maxSpdSq) {
					maxSpdSq = spdSq;
				}
			}
			boolean pelSupported = (npc.nodes[N_PELVIS].y <= groundPerNode[N_PELVIS] + npc.nodes[N_PELVIS].clearance + 0.04) || hitWall[N_PELVIS];
			boolean chestSupported = (npc.nodes[N_CHEST].y <= groundPerNode[N_CHEST] + npc.nodes[N_CHEST].clearance + 0.04) || hitWall[N_CHEST];
			if (!serverMoving && maxSpdSq < 0.03f && pelSupported && chestSupported) {
				npc.lowEnergyTimerS += dt;
				if (npc.lowEnergyTimerS >= SLEEP_HYSTERESIS_S) {
					for (int i = 0; i < NODE_COUNT; i++) {
						npc.nodes[i].vx = 0.0f;
						npc.nodes[i].vy = 0.0f;
						npc.nodes[i].vz = 0.0f;
					}
					npc.pbdSleeping = true;
				}
			} else {
				npc.lowEnergyTimerS = 0.0f;
			}
		}

		// Map the 7 solved PBD nodes onto the 6 articulated soldier limbs!
		PbdNode pelvis = npc.nodes[N_PELVIS];
		PbdNode chest = npc.nodes[N_CHEST];
		PbdNode head = npc.nodes[N_HEAD];
		PbdNode lHand = npc.nodes[N_LHAND];
		PbdNode rHand = npc.nodes[N_RHAND];
		PbdNode lFoot = npc.nodes[N_LFOOT];
		PbdNode rFoot = npc.nodes[N_RFOOT];

		Vector3f spine = new Vector3f(
			(float) (chest.x - pelvis.x),
			(float) (chest.y - pelvis.y),
			(float) (chest.z - pelvis.z)
		);
		if (spine.lengthSquared() < 1e-6f) {
			spine.set((float) Math.sin(npc.smoothYaw), 0.0f, (float) Math.cos(npc.smoothYaw));
		} else {
			spine.normalize();
		}
		Vector3f lateralHint = new Vector3f(
			(float) (lHand.x - rHand.x),
			(float) (lHand.y - rHand.y),
			(float) (lHand.z - rHand.z)
		);
		if (lateralHint.lengthSquared() < 1e-4f) {
			lateralHint.set((float) Math.cos(npc.smoothYaw), 0.0f, -(float) Math.sin(npc.smoothYaw));
		}

		Quaternionf torsoRot = buildLimbBasis(spine, lateralHint);
		Vector3f leftAxis = torsoRot.transform(new Vector3f(1.0f, 0.0f, 0.0f)).normalize();

		double torsoCx = 0.5 * (pelvis.x + chest.x);
		double torsoCy = Math.max(fallbackGroundY + 0.14, 0.5 * (pelvis.y + chest.y));
		double torsoCz = 0.5 * (pelvis.z + chest.z);
		setLimbWorld(npc, SoldierLimb.TORSO, torsoCx, torsoCy, torsoCz, torsoRot);

		Vector3f neckDir = new Vector3f(
			(float) (head.x - chest.x),
			(float) (head.y - chest.y),
			(float) (head.z - chest.z)
		);
		Quaternionf headRot = neckDir.lengthSquared() > 1e-5f
			? buildLimbBasis(neckDir.normalize(), leftAxis)
			: new Quaternionf(torsoRot);
		setLimbWorld(npc, SoldierLimb.HEAD, head.x, Math.max(fallbackGroundY + 0.23, head.y), head.z, headRot);

		double lShX = chest.x + leftAxis.x * SHOULDER_HALF_X;
		double lShY = chest.y + leftAxis.y * SHOULDER_HALF_X;
		double lShZ = chest.z + leftAxis.z * SHOULDER_HALF_X;
		placeLimbBetween(npc, SoldierLimb.LEFT_ARM, lShX, lShY, lShZ, lHand.x, lHand.y, lHand.z, leftAxis);

		double rShX = chest.x - leftAxis.x * SHOULDER_HALF_X;
		double rShY = chest.y - leftAxis.y * SHOULDER_HALF_X;
		double rShZ = chest.z - leftAxis.z * SHOULDER_HALF_X;
		placeLimbBetween(npc, SoldierLimb.RIGHT_ARM, rShX, rShY, rShZ, rHand.x, rHand.y, rHand.z, leftAxis);

		double lHipX = pelvis.x + leftAxis.x * HIP_HALF_X;
		double lHipY = pelvis.y + leftAxis.y * HIP_HALF_X;
		double lHipZ = pelvis.z + leftAxis.z * HIP_HALF_X;
		placeLimbBetween(npc, SoldierLimb.LEFT_LEG, lHipX, lHipY, lHipZ, lFoot.x, lFoot.y, lFoot.z, leftAxis);

		double rHipX = pelvis.x - leftAxis.x * HIP_HALF_X;
		double rHipY = pelvis.y - leftAxis.y * HIP_HALF_X;
		double rHipZ = pelvis.z - leftAxis.z * HIP_HALF_X;
		placeLimbBetween(npc, SoldierLimb.RIGHT_LEG, rHipX, rHipY, rHipZ, rFoot.x, rFoot.y, rFoot.z, leftAxis);
	}

	private static void enforceNpcBilateralSides(PbdNode[] nodes) {
		PbdNode pelvis = nodes[N_PELVIS];
		PbdNode chest = nodes[N_CHEST];
		double sx = chest.x - pelvis.x;
		double sy = chest.y - pelvis.y;
		double sz = chest.z - pelvis.z;
		double sLen = Math.sqrt(sx * sx + sy * sy + sz * sz);
		if (sLen < 1e-4) {
			return;
		}
		sx /= sLen;
		sz /= sLen;
		double lx = sz;
		double lz = -sx;
		double lLen = Math.hypot(lx, lz);
		if (lLen < 1e-3) {
			return;
		}
		lx /= lLen;
		lz /= lLen;
		double spanDot = ((nodes[N_LHAND].x - nodes[N_RHAND].x) + (nodes[N_LFOOT].x - nodes[N_RFOOT].x)) * lx
			+ ((nodes[N_LHAND].z - nodes[N_RHAND].z) + (nodes[N_LFOOT].z - nodes[N_RFOOT].z)) * lz;
		if (spanDot < 0.0) {
			lx = -lx;
			lz = -lz;
		}
		pushNpcSideXZ(nodes[N_LHAND], chest, lx, lz, 0.24, 1.0);
		pushNpcSideXZ(nodes[N_RHAND], chest, lx, lz, -0.24, -1.0);
		pushNpcSideXZ(nodes[N_LFOOT], pelvis, lx, lz, 0.14, 1.0);
		pushNpcSideXZ(nodes[N_RFOOT], pelvis, lx, lz, -0.14, -1.0);
	}

	private static void pushNpcSideXZ(PbdNode node, PbdNode anchor, double lx, double lz, double limitProj, double sideSign) {
		double proj = (node.x - anchor.x) * lx + (node.z - anchor.z) * lz;
		if (sideSign > 0.0 && proj < limitProj) {
			double push = (limitProj - proj) * 0.40;
			node.x += lx * push;
			node.z += lz * push;
		} else if (sideSign < 0.0 && proj > limitProj) {
			double push = (limitProj - proj) * 0.40;
			node.x += lx * push;
			node.z += lz * push;
		}
	}

	private void captureGetUpStartPose(TrackedNpc npc, double groundY) {
		if (npc.pbdInitialized) {
			for (int i = 0; i < npc.limbs.length; i++) {
				npc.getUpStart[i].copyFrom(npc.limbs[i]);
			}
		} else {
			// Default prone starting pose if spawned directly into GETTING_UP.
			LimbPose[] prone = computeProneRecoveryPose(npc.smoothX, groundY, npc.smoothZ, npc.smoothYaw);
			for (int i = 0; i < npc.limbs.length; i++) {
				npc.getUpStart[i].copyFrom(prone[i]);
			}
		}
		npc.getUpSnapshotValid = true;
	}

	private void solveGettingUpPose(TrackedNpc npc, RagdollNpcEntry entry, double groundY) {
		float p = Math.clamp(finiteOrZero(entry.animProgress()), 0.0f, 1.0f);
		double bx = npc.smoothX;
		double bz = npc.smoothZ;
		float yaw = npc.smoothYaw;

		LimbPose[] stageA;
		LimbPose[] stageB;
		float u;
		if (p <= 0.35f) {
			// Stage 1 (0.00..0.35): roll chest prone/angled, tuck knees, plant arms on ground.
			u = smoothstep01(p / 0.35f);
			stageA = npc.getUpStart;
			stageB = computeAllFoursPose(bx, groundY, bz, yaw);
		} else if (p <= 0.75f) {
			// Stage 2 (0.35..0.75): push torso upward onto crouched knee/feet stance.
			u = smoothstep01((p - 0.35f) / 0.40f);
			stageA = computeAllFoursPose(bx, groundY, bz, yaw);
			stageB = computeCrouchedRisePose(bx, groundY, bz, yaw);
		} else {
			// Stage 3 (0.75..1.00): rise smoothly upright into standing posture.
			u = smoothstep01((p - 0.75f) / 0.25f);
			stageA = computeCrouchedRisePose(bx, groundY, bz, yaw);
			stageB = computeStandingPoseArray(bx, groundY, bz, yaw);
		}

		Quaternionf blendedRot = new Quaternionf();
		for (SoldierLimb limb : SoldierLimb.values()) {
			int idx = limb.index;
			LimbPose a = stageA[idx];
			LimbPose b = stageB[idx];
			double x = InterpolationMath.lerp(a.x, b.x, u);
			double y = Math.max(groundY + 0.11, InterpolationMath.lerp(a.y, b.y, u));
			double z = InterpolationMath.lerp(a.z, b.z, u);
			a.rot.slerp(b.rot, u, blendedRot).normalize();
			setLimbWorld(npc, limb, x, y, z, blendedRot);
		}
	}

	private void solveCrushedPose(TrackedNpc npc, RagdollNpcEntry entry, double groundY, float dt) {
		npc.crushBlend = Math.min(1.0f, npc.crushBlend + dt / 0.18f);
		float b = smoothstep01(npc.crushBlend);
		float scaleThick = InterpolationMath.lerp(1.0f, CRUSH_SCALE_THICK, b);
		float scaleWide = InterpolationMath.lerp(1.0f, CRUSH_SCALE_WIDE, b);

		int mask = entry.destroyedZonesMask();
		boolean torsoCrushed = (mask & MASK_TORSO_CAVITY) != 0 || mask == 0;
		boolean legsCrushed = (mask & (BIT_LEFT_LEG | BIT_RIGHT_LEG)) != 0;
		int variant = npc.deathVariant;
		float sideSign = (variant & 1) == 0 ? 1.0f : -1.0f;

		// Align crushed body along server lean_dir_rad so head (+0.72m), torso (+0.10m), and legs (-0.58m)
		// match the exact track-contact points that were rolled over!
		float bodyYaw = finiteOrZero(entry.leanDirRad());
		boolean faceUp = !torsoCrushed && variant >= 2;
		float torsoRoll = torsoCrushed ? 0.0f : (sideSign * (legsCrushed ? 0.38f : 0.24f));
		Quaternionf flatRot = faceUp
			? new Quaternionf().rotationY(bodyYaw + (float) Math.PI).rotateX((float) (-Math.PI * 0.5)).normalize()
			: new Quaternionf().rotationY(bodyYaw).rotateX((float) (Math.PI * 0.5)).normalize();
		Quaternionf torsoRot = new Quaternionf(flatRot).rotateY(torsoRoll).normalize();

		float tThick = torsoCrushed ? scaleThick : 1.0f;
		float tWide = torsoCrushed ? scaleWide : 1.0f;
		float armThick = torsoCrushed ? InterpolationMath.lerp(1.0f, CRUSH_SCALE_THICK + 0.18f, b) : 1.0f;
		float armWide = torsoCrushed ? InterpolationMath.lerp(1.0f, 1.18f, b) : 1.0f;
		float legThick = legsCrushed ? scaleThick : (torsoCrushed ? InterpolationMath.lerp(1.0f, 0.52f, b) : 1.0f);
		float legWide = legsCrushed ? scaleWide : (torsoCrushed ? InterpolationMath.lerp(1.0f, 1.12f, b) : 1.0f);

		// Keep every visible limb center <= groundY + 0.26 m (safely below tank belly & track clearance).
		double torsoY = groundY + (torsoCrushed ? (0.02 + 0.15 * tThick) : 0.16);
		setCrushedLimb(npc, SoldierLimb.TORSO, npc.smoothX, torsoY, npc.smoothZ, flatRot,
			0.0f, 0.10f, 0.0f, torsoRot, tWide, torsoCrushed ? 1.05f : 1.0f, tThick);

		Quaternionf headRot = new Quaternionf(torsoRot).rotateZ(sideSign * (torsoCrushed ? 0.22f : 0.42f)).normalize();
		double headY = groundY + (torsoCrushed ? 0.18 : 0.23);
		setCrushedLimb(npc, SoldierLimb.HEAD, npc.smoothX, headY, npc.smoothZ, flatRot,
			sideSign * 0.05f, 0.68f, 0.0f, headRot, 1.0f, 1.0f, 1.0f);

		float lArmAngle = switch (variant) {
			case 0 -> -0.52f;
			case 1 -> -1.05f;
			case 2 -> -0.28f;
			default -> -0.78f;
		};
		float rArmAngle = switch (variant) {
			case 0 -> 0.58f;
			case 1 -> 0.34f;
			case 2 -> 1.12f;
			default -> 0.72f;
		};
		Quaternionf lArmRot = new Quaternionf(flatRot).rotateZ(lArmAngle).normalize();
		setCrushedLimb(npc, SoldierLimb.LEFT_ARM, npc.smoothX, groundY + 0.02 + 0.12 * armThick, npc.smoothZ, flatRot,
			0.46f, 0.22f, 0.0f, lArmRot, armWide, 1.02f, armThick);

		Quaternionf rArmRot = new Quaternionf(flatRot).rotateZ(rArmAngle).normalize();
		setCrushedLimb(npc, SoldierLimb.RIGHT_ARM, npc.smoothX, groundY + 0.02 + 0.12 * armThick, npc.smoothZ, flatRot,
			-0.48f, 0.18f, 0.0f, rArmRot, armWide, 1.02f, armThick);

		float lLegAngle = legsCrushed ? 0.28f : (variant >= 2 ? 0.36f : 0.14f);
		float rLegAngle = legsCrushed ? -0.32f : (variant == 1 ? -0.44f : -0.18f);
		Quaternionf lLegRot = new Quaternionf(flatRot).rotateZ(lLegAngle).normalize();
		setCrushedLimb(npc, SoldierLimb.LEFT_LEG, npc.smoothX, groundY + 0.02 + 0.135 * legThick, npc.smoothZ, flatRot,
			0.22f, -0.60f, 0.0f, lLegRot, legWide, legsCrushed ? 1.06f : 1.0f, legThick);

		Quaternionf rLegRot = new Quaternionf(flatRot).rotateZ(rLegAngle).normalize();
		setCrushedLimb(npc, SoldierLimb.RIGHT_LEG, npc.smoothX, groundY + 0.02 + 0.135 * legThick, npc.smoothZ, flatRot,
			-0.24f, -0.58f, 0.0f, rLegRot, legWide, legsCrushed ? 1.06f : 1.0f, legThick);
	}

	private void solveTornOpenPose(
		TrackedNpc npc,
		RagdollNpcEntry entry,
		double groundY,
		float dt,
		SolidBlockQuery world,
		MuzzleBlastPool vfxPool
	) {
		npc.tornTumbleAgeS += dt;
		int mask = entry.destroyedZonesMask();
		int variant = npc.deathVariant;
		boolean obliterated = (mask & BIT_OBLITERATED) != 0;
		boolean hasCavity = npc.hasTornTorsoCavity();
		boolean headOnly = !obliterated && !hasCavity && (mask & BIT_HEAD) != 0;
		boolean legsOnly = !obliterated && !hasCavity && !headOnly && (mask & (BIT_LEFT_LEG | BIT_RIGHT_LEG)) != 0;
		boolean armOnly = !obliterated && !hasCavity && !headOnly && !legsOnly && (mask & (BIT_LEFT_ARM | BIT_RIGHT_ARM)) != 0;

		boolean highBlastFling = !obliterated && npc.tornImpulseLen > 6.0f;
		float flightDuration = highBlastFling
			? Math.clamp((float) (2.0 * Math.max(1.8, npc.tornVelY) / GRAVITY_MPS2), 0.55f, 1.25f)
			: 0.42f;
		float rawT = Math.clamp(npc.tornTumbleAgeS / flightDuration, 0.0f, 1.0f);
		float settleT = smoothstep01(rawT);

		// Pick zone-tailored resting attitude (prone collapse vs side-flank roll vs supine hollow cavity).
		float leanYaw = finiteOrZero(entry.leanDirRad());
		float baseYaw = Math.abs(leanYaw) > 1e-4f ? leanYaw : npc.smoothYaw;
		float yawJitter = (variant - 1.5f) * 0.24f;
		float targetPitch;
		float targetRoll;
		float finalYaw;
		if (hasCavity) {
			// Supine / angled-upward so the blown-open hollow ribcage cavity faces clearly upward.
			finalYaw = baseYaw + (float) Math.PI + yawJitter;
			targetPitch = (float) (-Math.PI * 0.5);
			targetRoll = switch (variant) {
				case 0 -> 0.05f;
				case 1 -> 0.34f;
				case 2 -> -0.32f;
				default -> 0.16f;
			};
		} else if (headOnly) {
			// Decapitation: alternate prone face-down collapse and twisted supine/side slump.
			boolean prone = (variant & 1) == 0;
			finalYaw = baseYaw + (prone ? 0.0f : (float) Math.PI) + yawJitter;
			targetPitch = prone ? (float) (Math.PI * 0.5) : (float) (-Math.PI * 0.5);
			targetRoll = switch (variant) {
				case 0 -> -0.18f;
				case 1 -> 0.44f;
				case 2 -> 0.26f;
				default -> -0.46f;
			};
		} else if (legsOnly) {
			// Legs blown off: torso drops flat/semi-twisted with intact head tilted toward the grass.
			boolean prone = variant == 2;
			finalYaw = baseYaw + (prone ? 0.0f : (float) Math.PI) + yawJitter * 1.2f;
			targetPitch = prone ? (float) (Math.PI * 0.5) : (float) (-Math.PI * 0.5);
			targetRoll = switch (variant) {
				case 0 -> 0.38f;
				case 1 -> -0.42f;
				case 2 -> 0.18f;
				default -> -0.22f;
			};
		} else if (armOnly) {
			// Arm torn off: spun hard onto the opposite intact flank from lateral shoulder torque.
			float awaySign = (mask & BIT_LEFT_ARM) != 0 ? -1.0f : 1.0f;
			finalYaw = baseYaw + (float) Math.PI + awaySign * 0.42f + yawJitter * 0.6f;
			targetPitch = (float) (-Math.PI * 0.5);
			targetRoll = awaySign * (0.78f + (variant & 1) * 0.22f);
		} else {
			finalYaw = baseYaw + (float) Math.PI + yawJitter;
			targetPitch = (float) (-Math.PI * 0.5);
			targetRoll = (variant - 1.5f) * 0.22f;
		}

		float yaw;
		float pitch;
		float roll;
		double liftY;
		if (highBlastFling) {
			float flingIntensity = Math.clamp((npc.tornImpulseLen - 6.0f) / 10.0f, 0.0f, 1.0f);
			float spinSign = (variant & 1) == 0 ? 1.0f : -1.0f;
			yaw = finalYaw + (0.45f + 1.15f * flingIntensity) * spinSign * (1.0f - settleT);
			pitch = InterpolationMath.lerp(
				targetPitch * 0.25f - spinSign * (1.35f + 1.45f * flingIntensity),
				targetPitch,
				settleT
			);
			roll = InterpolationMath.lerp(
				targetRoll * 0.3f + spinSign * (1.10f + 1.20f * flingIntensity),
				targetRoll,
				settleT
			);
			double peakLift = Math.clamp((npc.tornVelY * npc.tornVelY) / (2.0 * GRAVITY_MPS2), 0.45, 2.25);
			double serverAirY = Math.max(0.0, npc.smoothY - groundY);
			double arcLift = 4.0 * rawT * (1.0 - rawT) * peakLift;
			liftY = Math.max(serverAirY, arcLift);
			if (rawT >= 0.96f && !npc.tornLandingSmearSpawned && vfxPool != null) {
				npc.tornLandingSmearSpawned = true;
				float smearYaw = Math.hypot(npc.tornVelX, npc.tornVelZ) > 0.2
					? (float) Math.atan2(npc.tornVelX, npc.tornVelZ)
					: finalYaw;
				double smearGy = sampleGroundY(world, npc.smoothX, groundY, npc.smoothZ, groundY);
				vfxPool.spawnBloodSplatter(
					npc.smoothX, smearGy + BLOOD_GROUND_EPS + 0.0025, npc.smoothZ,
					smearYaw,
					0.42f, 0.95f + 0.50f * flingIntensity,
					0.88f
				);
			}
		} else {
			yaw = finalYaw + 0.22f * (1.0f - settleT);
			pitch = InterpolationMath.lerp(targetPitch * 0.35f, targetPitch, settleT);
			roll = InterpolationMath.lerp(targetRoll * 0.3f + 0.25f, targetRoll, settleT);
			liftY = (1.0 - settleT) * Math.max(0.0, Math.min(0.65, npc.tornVelY * 0.12));
		}
		Quaternionf bodyRot = new Quaternionf().rotationY(yaw).rotateX(pitch).rotateZ(roll).normalize();
		double torsoY = groundY + (armOnly ? 0.19 : 0.14) + liftY;

		setLimbWorld(npc, SoldierLimb.TORSO, npc.smoothX, torsoY, npc.smoothZ, bodyRot);

		float headTwist = switch (variant) {
			case 0 -> 0.18f;
			case 1 -> -0.38f;
			case 2 -> 0.42f;
			default -> -0.22f;
		};
		Vector3f headOff = bodyRot.transform(new Vector3f(0.0f, 0.59f, 0.0f));
		setLimbWorld(npc, SoldierLimb.HEAD,
			npc.smoothX + headOff.x, Math.max(groundY + 0.23, torsoY + headOff.y), npc.smoothZ + headOff.z,
			new Quaternionf(bodyRot).rotateZ(headTwist).normalize());

		float lArmSplay = switch (variant) {
			case 0 -> -0.58f;
			case 1 -> -1.24f;
			case 2 -> -0.32f;
			default -> -0.92f;
		};
		float rArmSplay = switch (variant) {
			case 0 -> 0.64f;
			case 1 -> 0.34f;
			case 2 -> 1.18f;
			default -> 0.86f;
		};
		Vector3f lArmOff = bodyRot.transform(new Vector3f(0.46f, 0.06f + (variant == 1 ? 0.16f : 0.0f), 0.0f));
		setLimbWorld(npc, SoldierLimb.LEFT_ARM,
			npc.smoothX + lArmOff.x, Math.max(groundY + 0.11, torsoY + lArmOff.y), npc.smoothZ + lArmOff.z,
			new Quaternionf(bodyRot).rotateZ(lArmSplay).normalize());

		Vector3f rArmOff = bodyRot.transform(new Vector3f(-0.48f, 0.04f + (variant == 2 ? 0.14f : 0.0f), 0.0f));
		setLimbWorld(npc, SoldierLimb.RIGHT_ARM,
			npc.smoothX + rArmOff.x, Math.max(groundY + 0.11, torsoY + rArmOff.y), npc.smoothZ + rArmOff.z,
			new Quaternionf(bodyRot).rotateZ(rArmSplay).normalize());

		float lLegSplay = switch (variant) {
			case 0 -> 0.24f;
			case 1 -> -0.14f;
			case 2 -> 0.46f;
			default -> 0.12f;
		};
		float rLegSplay = switch (variant) {
			case 0 -> -0.28f;
			case 1 -> -0.48f;
			case 2 -> 0.10f;
			default -> -0.36f;
		};
		Vector3f lLegOff = bodyRot.transform(new Vector3f(0.20f, -0.71f, 0.0f));
		setLimbWorld(npc, SoldierLimb.LEFT_LEG,
			npc.smoothX + lLegOff.x, Math.max(groundY + 0.12, torsoY + lLegOff.y), npc.smoothZ + lLegOff.z,
			new Quaternionf(bodyRot).rotateZ(lLegSplay).normalize());

		Vector3f rLegOff = bodyRot.transform(new Vector3f(-0.22f, -0.70f, 0.0f));
		setLimbWorld(npc, SoldierLimb.RIGHT_LEG,
			npc.smoothX + rLegOff.x, Math.max(groundY + 0.12, torsoY + rLegOff.y), npc.smoothZ + rLegOff.z,
			new Quaternionf(bodyRot).rotateZ(rLegSplay).normalize());
	}

	private void onCrushEvent(
		TrackedNpc npc,
		RagdollNpcEntry entry,
		double groundY,
		Collection<VehicleClientEntity> vehicles,
		MuzzleBlastPool vfxPool
	) {
		int mask = entry.destroyedZonesMask();
		int newMask = mask & ~npc.crushedZonesProcessedMask;
		boolean firstCrush = npc.crushedZonesProcessedMask == 0;
		if (newMask == 0 && !firstCrush) {
			return;
		}
		if (newMask == 0) {
			newMask = MASK_TORSO_CAVITY;
		}
		npc.crushedZonesProcessedMask |= newMask;

		float leanDir = finiteOrZero(entry.leanDirRad());
		float lx = (float) Math.sin(leanDir);
		float lz = (float) Math.cos(leanDir);
		double headX = npc.smoothX + lx * 0.72;
		double headZ = npc.smoothZ + lz * 0.72;
		double torsoX = npc.smoothX + lx * 0.10;
		double torsoZ = npc.smoothZ + lz * 0.10;
		double legsX = npc.smoothX - lx * 0.58;
		double legsZ = npc.smoothZ - lz * 0.58;

		boolean newHead = (newMask & BIT_HEAD) != 0;
		boolean newTorso = (newMask & MASK_TORSO_CAVITY) != 0;
		boolean newLegs = (newMask & (BIT_LEFT_LEG | BIT_RIGHT_LEG)) != 0;

		double focusX = newHead ? headX : (newTorso ? torsoX : legsX);
		double focusZ = newHead ? headZ : (newTorso ? torsoZ : legsZ);
		double bloodY = groundY + BLOOD_GROUND_EPS;

		// Derive track travel axis from the crushing vehicle (entry.impulse is the sideways pop vector).
		VehicleClientEntity nearestVeh = findNearestVehicle(focusX, focusZ, vehicles, 6.5);
		float dirX = 0.0f;
		float dirZ = 0.0f;
		if (nearestVeh != null) {
			VehicleState vs = nearestVeh.currState();
			float[] vv = vs.vel();
			float vLen = (float) Math.hypot(finiteOrZero(vv[0]), finiteOrZero(vv[2]));
			if (vLen >= 0.15f) {
				dirX = finiteOrZero(vv[0]) / vLen;
				dirZ = finiteOrZero(vv[2]) / vLen;
			} else {
				Vector3f fwd = InterpolationMath.chassisRotationYXZ(vs.yawRad(), vs.pitchRad(), vs.rollRad())
					.transform(new Vector3f(0.0f, 0.0f, -1.0f));
				float fLen = (float) Math.hypot(fwd.x, fwd.z);
				if (fLen >= 1e-4f) {
					dirX = fwd.x / fLen;
					dirZ = fwd.z / fLen;
				}
			}
		}
		if (Math.hypot(dirX, dirZ) < 0.1f) {
			float[] imp = entry.impulse();
			dirX = finiteOrZero(imp[0]);
			dirZ = finiteOrZero(imp[2]);
			float dirLen = (float) Math.hypot(dirX, dirZ);
			if (dirLen < 0.1f) {
				dirX = (float) Math.sin(npc.smoothYaw);
				dirZ = (float) Math.cos(npc.smoothYaw);
			} else {
				dirX /= dirLen;
				dirZ /= dirLen;
			}
		}
		float sideX = -dirZ;
		float sideZ = dirX;
		float crushYaw = (float) Math.atan2(dirX, dirZ);

		if (vfxPool != null) {
			float poolMaxR = newTorso ? 1.45f : (newHead ? 1.35f : 1.18f);
			vfxPool.spawnBloodPool(focusX, bloodY, focusZ, crushYaw, 0.34f, poolMaxR, 2.5f, 0.92f);

			// Arm bloody tread prints strictly on the crushing track side, starting at the crush site.
			if (nearestVeh != null) {
				boolean rightTrack = isPointOnVehicleRightTrack(nearestVeh, focusX, focusZ);
				vfxPool.markVehicleTrackSideBloody(nearestVeh.vehicleId(), rightTrack, focusX, focusZ, 7.5f);
			}
			// Stamp immediate crimson tread smears across the crushed body segment.
			for (int k = 0; k < 2; k++) {
				double offset = (k - 0.5) * 0.75;
				vfxPool.spawnTrackMark(
					focusX + dirX * offset, bloodY + 0.002 * k, focusZ + dirZ * offset,
					crushYaw, 0.62f, 0.85f,
					0x76070C, 0.84f, MuzzleBlastPool.TRACK_MARK_LIFETIME_S
				);
			}
		}

		// Head explosion under tank track: burst 16 meat/skull gibs + lateral arterial blood mist & splatter!
		if (newHead) {
			LimbPose headPose = npc.limbs[SoldierLimb.HEAD.index];
			double hx = headPose.posed ? headPose.x : headX;
			double hz = headPose.posed ? headPose.z : headZ;
			double hy = groundY + 0.18;

			for (int i = 0; i < 16; i++) {
				float sideSign = (i & 1) == 0 ? 1.0f : -1.0f;
				float spread = (nextUnit() - 0.5f) * 1.4f;
				float spd = 2.6f + nextUnit() * 4.4f;
				float gvx = sideX * sideSign * spd + dirX * spread;
				float gvy = 1.2f + nextUnit() * 2.4f;
				float gvz = sideZ * sideSign * spd + dirZ * spread;
				float sizeM = (i % 4 == 0) ? 0.12f : (0.075f + nextUnit() * 0.045f);
				int col = (i % 5 == 0) ? COL_RIB_BONE : GIB_PALETTE[i % GIB_PALETTE.length];
				npc.gibs.add(new GibParticle(
					hx, hy, hz, gvx, gvy, gvz,
					(nextUnit() - 0.5f) * 14.0f, (nextUnit() - 0.5f) * 14.0f, (nextUnit() - 0.5f) * 14.0f,
					sizeM, col
				));
			}

			if (vfxPool != null) {
				for (int i = 0; i < 6; i++) {
					float sideSign = (i & 1) == 0 ? 1.0f : -1.0f;
					float spd = 2.4f + nextUnit() * 2.8f;
					vfxPool.spawnBloodMist(
						hx, hy + 0.06, hz,
						sideX * sideSign * spd + (nextUnit() - 0.5f) * 0.8f,
						0.85f + nextUnit() * 1.1f,
						sideZ * sideSign * spd + (nextUnit() - 0.5f) * 0.8f,
						0.18f, 0.85f + nextUnit() * 0.35f,
						0.65f + nextUnit() * 0.35f
					);
				}
				float sprayYawPos = (float) Math.atan2(sideX, sideZ);
				float sprayYawNeg = (float) Math.atan2(-sideX, -sideZ);
				vfxPool.spawnBloodSplatter(
					hx + sideX * 0.85, bloodY + 0.002, hz + sideZ * 0.85,
					sprayYawPos, 0.38f, 0.92f, 0.88f
				);
				vfxPool.spawnBloodSplatter(
					hx - sideX * 0.85, bloodY + 0.003, hz - sideZ * 0.85,
					sprayYawNeg, 0.34f, 0.82f, 0.84f
				);
			}
		}

		// Torso or leg crush burst: smaller localized lateral gibs + mist & splatter at the crushed zone.
		if (newTorso || newLegs) {
			double gx = newTorso ? torsoX : legsX;
			double gz = newTorso ? torsoZ : legsZ;
			int gibCount = newTorso ? 10 : 8;
			for (int i = 0; i < gibCount; i++) {
				float sideSign = (i & 1) == 0 ? 1.0f : -1.0f;
				float spd = 1.6f + nextUnit() * 2.6f;
				float spread = (nextUnit() - 0.5f) * 1.0f;
				int col = (i % 4 == 0) ? COL_RIB_BONE : GIB_PALETTE[i % GIB_PALETTE.length];
				npc.gibs.add(new GibParticle(
					gx, groundY + 0.14, gz,
					sideX * sideSign * spd + dirX * spread,
					0.8f + nextUnit() * 1.5f,
					sideZ * sideSign * spd + dirZ * spread,
					(nextUnit() - 0.5f) * 12.0f, (nextUnit() - 0.5f) * 12.0f, (nextUnit() - 0.5f) * 12.0f,
					0.065f + nextUnit() * 0.045f, col
				));
			}
			if (vfxPool != null) {
				for (int i = 0; i < 4; i++) {
					float sideSign = (i & 1) == 0 ? 1.0f : -1.0f;
					float spd = 1.6f + nextUnit() * 1.8f;
					vfxPool.spawnBloodMist(
						gx, groundY + 0.20, gz,
						sideX * sideSign * spd, 0.65f + nextUnit() * 0.75f, sideZ * sideSign * spd,
						0.16f, 0.72f + nextUnit() * 0.25f, 0.55f + nextUnit() * 0.30f
					);
				}
				vfxPool.spawnBloodSplatter(
					gx + sideX * 0.68, bloodY + 0.0025, gz + sideZ * 0.68,
					(float) Math.atan2(sideX, sideZ), 0.32f, 0.76f, 0.82f
				);
			}
		}
	}

	private void onTornOpenEvent(
		TrackedNpc npc,
		RagdollNpcEntry entry,
		double groundY,
		MuzzleBlastPool vfxPool,
		boolean wasAlreadyDead
	) {
		int mask = entry.destroyedZonesMask();
		boolean obliterated = (mask & BIT_OBLITERATED) != 0;
		boolean alreadyObliterated = (npc.tornZonesProcessedMask & BIT_OBLITERATED) != 0;
		if (obliterated && alreadyObliterated) {
			return;
		}

		boolean firstTornEvent = npc.tornZonesProcessedMask == 0;
		int prevProcessed = npc.tornZonesProcessedMask | (npc.crushedZonesProcessedMask & BIT_HEAD);
		int newMask = mask & ~prevProcessed;
		npc.tornZonesProcessedMask |= mask;

		float[] imp = entry.impulse();
		float ix = clampGibSpeed(finiteOrZero(imp[0]));
		float iy = clampGibSpeed(finiteOrZero(imp[1]));
		float iz = clampGibSpeed(finiteOrZero(imp[2]));
		float impLen = (float) Math.sqrt(ix * ix + iy * iy + iz * iz);
		if (!obliterated && !firstTornEvent && newMask == 0 && impLen <= 6.0f) {
			// Small post-mortem bullet impulse on an already-settled torn corpse: do not reset tumble upright!
			return;
		}
		boolean keepSettled = wasAlreadyDead && !obliterated && impLen <= 6.0f;
		if (keepSettled) {
			// Keep an already-settled dead corpse lying flat instead of popping upright on post-mortem bullet head-pop.
			npc.tornTumbleAgeS = Math.max(npc.tornTumbleAgeS, 1.0f);
		} else {
			npc.tornTumbleAgeS = 0.0f;
			npc.tornLandingSmearSpawned = false;
		}
		npc.restingBloodPoolSpawned = obliterated;

		boolean hasCavity = !obliterated && (mask & MASK_TORSO_CAVITY) != 0;
		boolean headOnly = !obliterated && !hasCavity && (mask & BIT_HEAD) != 0;
		LimbPose headPose = npc.limbs[SoldierLimb.HEAD.index];
		double headX = (wasAlreadyDead && headPose.posed) ? headPose.x : npc.smoothX;
		double headY = (wasAlreadyDead && headPose.posed)
			? headPose.y
			: (wasAlreadyDead ? (groundY + 0.25) : (groundY + 1.62));
		double headZ = (wasAlreadyDead && headPose.posed) ? headPose.z : npc.smoothZ;
		if ((newMask & BIT_HEAD) != 0 && !obliterated) {
			com.sector0.client.Sector0ClientMod.audioEngine()
				.playHeadPopSound(net.minecraft.client.Minecraft.getInstance(), headX, headY, headZ);
		}
		boolean legsOnly = !obliterated && !hasCavity && !headOnly && (mask & (BIT_LEFT_LEG | BIT_RIGHT_LEG)) != 0;

		double cx = headOnly ? headX : npc.smoothX;
		double defaultCy = headOnly ? headY : (legsOnly ? (groundY + 0.55) : (groundY + 1.05));
		LimbPose torsoPose = npc.limbs[SoldierLimb.TORSO.index];
		double cy = ((hasCavity || obliterated) && torsoPose.posed) ? Math.max(groundY + 0.85, torsoPose.y) : defaultCy;
		double cz = headOnly ? headZ : npc.smoothZ;
		double bloodY = groundY + BLOOD_GROUND_EPS;

		npc.tornVelX = ix;
		npc.tornVelY = keepSettled ? 0.0f : Math.max(1.2f, iy);
		npc.tornVelZ = iz;
		npc.tornImpulseLen = impLen;

		float dirX = ix;
		float dirZ = iz;
		float dirLen = (float) Math.hypot(dirX, dirZ);
		if (dirLen < 0.2f) {
			dirX = (float) Math.sin(npc.smoothYaw);
			dirZ = (float) Math.cos(npc.smoothYaw);
		} else {
			dirX /= dirLen;
			dirZ /= dirLen;
		}
		float exitYaw = (float) Math.atan2(dirX, dirZ);

		// Dramatic full obliteration / splat burst: vaporizes torso, flings remaining limbs at 9..16 m/s,
		// bursts 36-44 high-velocity gibs, 12-16 crimson blood-mist puffs, a 2.1-2.6m pool, and 8-10 splatters!
		if (obliterated) {
			for (SoldierLimb limb : SoldierLimb.values()) {
				if (limb == SoldierLimb.TORSO || (newMask & limb.zoneBitMask) == 0) {
					continue;
				}
				LimbPose lp = npc.limbs[limb.index];
				double lx = lp.posed ? lp.x : cx;
				double ly = lp.posed ? lp.y : cy;
				double lz = lp.posed ? lp.z : cz;
				double angle = (2.0 * Math.PI * limb.index) / 5.0 + nextUnit() * 0.7;
				float scatterSpd = 7.5f + nextUnit() * 5.0f;
				float rawVx = ix * 0.50f + (float) Math.cos(angle) * scatterSpd;
				float rawVy = Math.max(3.8f, iy * 0.55f + 3.2f) + nextUnit() * 2.4f;
				float rawVz = iz * 0.50f + (float) Math.sin(angle) * scatterSpd;
				float speed3d = (float) Math.sqrt(rawVx * rawVx + rawVy * rawVy + rawVz * rawVz);
				float targetSpeed = Math.clamp(speed3d, 9.2f, 15.8f);
				float scale = speed3d > 1e-4f ? (targetSpeed / speed3d) : 1.0f;
				npc.detachedLimbs.add(new DetachedLimb(
					limb, lx, ly, lz,
					rawVx * scale, Math.max(3.0f, rawVy * scale), rawVz * scale,
					(nextUnit() - 0.5f) * 24.0f,
					(nextUnit() - 0.5f) * 20.0f,
					(nextUnit() - 0.5f) * 24.0f,
					lp.rot
				));
			}

			int gibCount = 36 + Math.floorMod(npc.npcId * 7 + entry.eventSeq() * 13, 9);
			for (int i = 0; i < gibCount; i++) {
				double theta = (2.0 * Math.PI * i) / gibCount + nextUnit() * 0.45;
				float radialSpd = 5.0f + nextUnit() * 9.5f;
				float gvx = ix * 0.45f + (float) Math.cos(theta) * radialSpd;
				float gvy = Math.max(3.2f, iy * 0.55f + 2.4f) + nextUnit() * 5.4f;
				float gvz = iz * 0.45f + (float) Math.sin(theta) * radialSpd;
				float sizeM = (i % 4 == 0) ? (0.12f + nextUnit() * 0.05f) : (0.075f + nextUnit() * 0.055f);
				int col = (i % 5 == 0) ? COL_RIB_BONE : GIB_PALETTE[i % GIB_PALETTE.length];
				npc.gibs.add(new GibParticle(
					cx + (nextUnit() - 0.5f) * 0.36,
					cy + (nextUnit() - 0.5f) * 0.40,
					cz + (nextUnit() - 0.5f) * 0.36,
					gvx, gvy, gvz,
					(nextUnit() - 0.5f) * 22.0f, (nextUnit() - 0.5f) * 22.0f, (nextUnit() - 0.5f) * 22.0f,
					sizeM, col
				));
			}

			if (vfxPool != null) {
				int mistCount = 12 + Math.floorMod(npc.npcId * 5 + entry.eventSeq() * 11, 5);
				for (int i = 0; i < mistCount; i++) {
					double theta = (2.0 * Math.PI * i) / mistCount + nextUnit() * 0.4;
					float rSpd = 2.8f + nextUnit() * 4.8f;
					vfxPool.spawnBloodMist(
						cx + (nextUnit() - 0.5f) * 0.35,
						cy + (nextUnit() - 0.5f) * 0.30,
						cz + (nextUnit() - 0.5f) * 0.35,
						dirX * (2.6f + nextUnit() * 3.8f) + (float) Math.cos(theta) * rSpd,
						1.4f + nextUnit() * 2.8f,
						dirZ * (2.6f + nextUnit() * 3.8f) + (float) Math.sin(theta) * rSpd,
						0.34f + nextUnit() * 0.18f,
						1.65f + nextUnit() * 0.85f,
						1.10f + nextUnit() * 0.65f
					);
				}
				float poolMaxR = 2.1f + nextUnit() * 0.5f;
				vfxPool.spawnBloodPool(cx, bloodY, cz, exitYaw, 0.58f, poolMaxR, 2.2f, 0.96f);

				int sprayCount = 8 + Math.floorMod(npc.npcId * 3 + entry.eventSeq() * 7, 3);
				for (int i = 0; i < sprayCount; i++) {
					double theta = (2.0 * Math.PI * i) / sprayCount + (nextUnit() - 0.5) * 0.35;
					float radialDist = 1.0f + nextUnit() * 2.4f;
					float biasDist = (i < 4) ? (0.6f + i * 0.45f) : 0.0f;
					double sx = cx + Math.cos(theta) * radialDist + dirX * biasDist;
					double sz = cz + Math.sin(theta) * radialDist + dirZ * biasDist;
					float sprayYaw = (float) Math.atan2(sx - cx, sz - cz);
					vfxPool.spawnBloodSplatter(
						sx,
						bloodY + 0.0010 * (i + 1),
						sz,
						sprayYaw,
						0.36f + nextUnit() * 0.32f,
						0.78f + nextUnit() * 0.68f,
						0.92f - (i * 0.03f)
					);
				}
			}
			return;
		}

		// Secondary blast tossed an already-torn corpse with no newly severed zones: re-launch tumble only.
		if (!firstTornEvent && newMask == 0) {
			return;
		}

		// Launch ONLY newly severed non-torso limbs as physically tumbling limbs leaving blood drag trails!
		// Direct headshots vaporize the skull into gibs rather than launching an intact head block.
		int newlySeveredLimbs = 0;
		for (SoldierLimb limb : SoldierLimb.values()) {
			if (limb == SoldierLimb.TORSO || (newMask & limb.zoneBitMask) == 0) {
				continue;
			}
			if (limb == SoldierLimb.HEAD && headOnly) {
				continue;
			}
			newlySeveredLimbs++;
			LimbPose lp = npc.limbs[limb.index];
			double lx = lp.posed ? lp.x : cx;
			double ly = lp.posed ? lp.y : cy;
			double lz = lp.posed ? lp.z : cz;
			double angle = (2.0 * Math.PI * limb.index) / 6.0 + nextUnit() * 0.6;
			float scatterSpd = 2.8f + nextUnit() * 3.2f;
			float lvx = ix * 0.65f + (float) Math.cos(angle) * scatterSpd;
			float lvy = Math.max(2.2f, iy * 0.55f + 2.4f) + nextUnit() * 1.6f;
			float lvz = iz * 0.65f + (float) Math.sin(angle) * scatterSpd;
			npc.detachedLimbs.add(new DetachedLimb(
				limb, lx, ly, lz, lvx, lvy, lvz,
				(nextUnit() - 0.5f) * 14.0f,
				(nextUnit() - 0.5f) * 12.0f,
				(nextUnit() - 0.5f) * 14.0f,
				lp.rot
			));
		}

		// Zone-proportional burst of crimson flesh & bone gibs from the struck body zone.
		int gibCount = firstTornEvent
			? (hasCavity ? 24 : (legsOnly ? 18 : (headOnly ? 16 : 14)))
			: Math.max(8, newlySeveredLimbs * 6 + ((newMask & MASK_TORSO_CAVITY) != 0 ? 10 : 0));
		for (int i = 0; i < gibCount; i++) {
			double theta = (2.0 * Math.PI * i) / gibCount + nextUnit() * 0.35;
			float radialSpd = 2.2f + nextUnit() * (hasCavity ? 4.6f : 3.8f);
			float gvx = ix * 0.55f + (float) Math.cos(theta) * radialSpd;
			float gvy = Math.max(1.3f, iy * 0.4f) + (headOnly ? 1.8f : 1.3f) + nextUnit() * 3.2f;
			float gvz = iz * 0.55f + (float) Math.sin(theta) * radialSpd;
			float sizeM = (i % 4 == 0) ? 0.13f : (0.075f + nextUnit() * 0.05f);
			int col = (i % 5 == 0) ? COL_RIB_BONE : GIB_PALETTE[i % GIB_PALETTE.length];
			npc.gibs.add(new GibParticle(
				cx + (nextUnit() - 0.5f) * 0.24,
				cy + (nextUnit() - 0.5f) * 0.22,
				cz + (nextUnit() - 0.5f) * 0.24,
				gvx, gvy, gvz,
				(nextUnit() - 0.5f) * 16.0f, (nextUnit() - 0.5f) * 16.0f, (nextUnit() - 0.5f) * 16.0f,
				sizeM, col
			));
		}

		// Volumetric red blood-mist puffs + growing pool + directional exit-trajectory spray decals!
		if (vfxPool != null) {
			int mistCount = firstTornEvent ? (hasCavity ? 10 : (legsOnly ? 8 : 7)) : 5;
			for (int i = 0; i < mistCount; i++) {
				double theta = (2.0 * Math.PI * i) / mistCount + nextUnit() * 0.4;
				float rSpd = 1.5f + nextUnit() * 2.6f;
				vfxPool.spawnBloodMist(
					cx, cy, cz,
					dirX * (2.4f + nextUnit() * 2.6f) + (float) Math.cos(theta) * rSpd,
					(headOnly ? 1.2f : 0.85f) + nextUnit() * 1.7f,
					dirZ * (2.4f + nextUnit() * 2.6f) + (float) Math.sin(theta) * rSpd,
					0.24f + nextUnit() * 0.14f,
					1.20f + nextUnit() * 0.55f,
					0.90f + nextUnit() * 0.55f
				);
			}
			if (firstTornEvent) {
				vfxPool.spawnBloodPool(cx, bloodY, cz, exitYaw, 0.38f, hasCavity ? 1.70f : 1.38f, 2.5f, 0.94f);
			}

			float sideX = -dirZ;
			float sideZ = dirX;
			int sprayCount = firstTornEvent ? (hasCavity ? 5 : 4) : 3;
			for (int i = 0; i < sprayCount; i++) {
				float dist = 0.78f + i * 0.56f;
				float lat = ((i & 1) == 0 ? 1.0f : -1.0f) * (0.14f + nextUnit() * 0.35f);
				float sprayYaw = exitYaw + (nextUnit() - 0.5f) * 0.36f;
				vfxPool.spawnBloodSplatter(
					cx + dirX * dist + sideX * lat,
					bloodY + 0.0012 * (i + 1),
					cz + dirZ * dist + sideZ * lat,
					sprayYaw,
					0.30f + nextUnit() * 0.24f,
					0.68f + nextUnit() * 0.50f,
					0.88f - i * 0.07f
				);
			}
		}
	}

	private void stepDetachedLimbs(TrackedNpc npc, float dt, SolidBlockQuery world, MuzzleBlastPool vfxPool) {
		for (DetachedLimb dl : npc.detachedLimbs) {
			dl.prevX = dl.x;
			dl.prevY = dl.y;
			dl.prevZ = dl.z;
			dl.prevRot.set(dl.rot);
			if (dl.resting) {
				if (world != null && world.surfaceHeightBelow(dl.x, dl.y + 0.15, dl.z, dl.clearance + 0.25).isEmpty()) {
					dl.resting = false;
				} else {
					continue;
				}
			}
			dl.vy -= GRAVITY_MPS2 * dt;
			float airDrag = Math.clamp(1.0f - 0.28f * dt, 0.0f, 1.0f);
			dl.vx *= airDrag;
			dl.vy *= airDrag;
			dl.vz *= airDrag;
			dl.x += dl.vx * dt;
			dl.y += dl.vy * dt;
			dl.z += dl.vz * dt;
			integrateRotation(dl.rot, dl.ax, dl.ay, dl.az, dt);

			double gy = sampleParticleGroundY(world, dl.x, dl.y, dl.z, npc.smoothY);
			double minY = gy + dl.clearance;
			if (dl.y <= minY) {
				boolean bounced = dl.vy < -1.1f;
				dl.y = minY;
				if (bounced) {
					dl.vy = -dl.vy * 0.06f;
				} else {
					dl.vy = 0.0f;
				}
				float horizSpd = (float) Math.hypot(dl.vx, dl.vz);
				dl.dragTrailDistM += horizSpd * dt;
				if (vfxPool != null && (bounced || (horizSpd > 0.9f && dl.dragTrailDistM >= 0.42f))) {
					dl.dragTrailDistM = 0.0f;
					float slideYaw = horizSpd > 0.1f ? (float) Math.atan2(dl.vx, dl.vz) : npc.smoothYaw;
					vfxPool.spawnBloodSplatter(
						dl.x, gy + BLOOD_GROUND_EPS + 0.002, dl.z,
						slideYaw,
						0.22f, Math.clamp(0.32f + horizSpd * 0.09f, 0.32f, 0.78f),
						0.80f
					);
				}

				float friction = Math.clamp(1.0f - 7.5f * dt, 0.0f, 1.0f);
				dl.vx *= friction;
				dl.vz *= friction;
				float angDamp = Math.clamp(1.0f - 8.5f * dt, 0.0f, 1.0f);
				dl.ax *= angDamp;
				dl.ay *= angDamp;
				dl.az *= angDamp;

				// Lay severed arms/legs flat onto the grass as they settle instead of freezing upright.
				Vector3f limbUp = dl.rot.transform(new Vector3f(0.0f, 1.0f, 0.0f));
				if (Math.abs(limbUp.y) > 0.18f) {
					Vector3f horiz = new Vector3f(limbUp.x, 0.0f, limbUp.z);
					if (horiz.lengthSquared() < 1e-4f) {
						horiz.set(1.0f, 0.0f, 0.0f);
					} else {
						horiz.normalize();
					}
					Quaternionf flatAlign = new Quaternionf().rotationTo(limbUp, horiz).mul(dl.rot).normalize();
					dl.rot.slerp(flatAlign, Math.min(1.0f, 8.0f * dt)).normalize();
					limbUp = dl.rot.transform(new Vector3f(0.0f, 1.0f, 0.0f));
				}

				if (dl.vy == 0.0f && dl.vx * dl.vx + dl.vz * dl.vz < 0.02f
					&& dl.ax * dl.ax + dl.ay * dl.ay + dl.az * dl.az < 0.08f
					&& Math.abs(limbUp.y) <= 0.24f) {
					dl.vx = dl.vy = dl.vz = 0.0f;
					dl.ax = dl.ay = dl.az = 0.0f;
					dl.resting = true;
				}
			}
		}
	}

	private void stepGibs(TrackedNpc npc, float dt, SolidBlockQuery world, MuzzleBlastPool vfxPool) {
		for (GibParticle g : npc.gibs) {
			g.prevX = g.x;
			g.prevY = g.y;
			g.prevZ = g.z;
			g.prevRot.set(g.rot);
			if (g.resting) {
				if (world != null && world.surfaceHeightBelow(g.x, g.y + 0.15, g.z, g.sizeM * 0.5 + 0.25).isEmpty()) {
					g.resting = false;
				} else {
					continue;
				}
			}
			g.vy -= GRAVITY_MPS2 * dt;
			float airDrag = Math.clamp(1.0f - 0.30f * dt, 0.0f, 1.0f);
			g.vx *= airDrag;
			g.vy *= airDrag;
			g.vz *= airDrag;
			g.x += g.vx * dt;
			g.y += g.vy * dt;
			g.z += g.vz * dt;
			integrateRotation(g.rot, g.ax, g.ay, g.az, dt);

			double gy = sampleParticleGroundY(world, g.x, g.y, g.z, npc.smoothY);
			double minY = gy + g.sizeM * 0.5;
			if (g.y <= minY) {
				g.y = minY;
				if (!g.landedBloodStamped && vfxPool != null) {
					g.landedBloodStamped = true;
					float gibYaw = (float) Math.atan2(g.vx, g.vz);
					vfxPool.spawnBloodSplatter(
						g.x, gy + BLOOD_GROUND_EPS + 0.0015, g.z,
						gibYaw, 0.14f + g.sizeM, 0.18f + g.sizeM * 1.4f, 0.72f
					);
				}
				if (g.vy < -0.9f) {
					g.vy = -g.vy * 0.06f;
				} else {
					g.vy = 0.0f;
				}
				float friction = Math.clamp(1.0f - 8.5f * dt, 0.0f, 1.0f);
				g.vx *= friction;
				g.vz *= friction;
				g.ax *= friction;
				g.ay *= friction;
				g.az *= friction;
				if (g.vy == 0.0f && g.vx * g.vx + g.vz * g.vz < 0.02f) {
					g.vx = g.vy = g.vz = 0.0f;
					g.ax = g.ay = g.az = 0.0f;
					g.resting = true;
				}
			}
		}
	}

	/**
	 * Collects solid oriented limb boxes for all active standing/ragdolled/dead NPCs and detached limbs
	 * so spent shell casings physically bounce off soldiers and corpses.
	 */
	public void collectCollisionObbs(List<WorldObb> out) {
		Objects.requireNonNull(out, "out");
		for (TrackedNpc npc : npcs.values()) {
			for (SoldierLimb limb : SoldierLimb.values()) {
				LimbPose lp = npc.limbs[limb.index];
				if (!lp.visible) {
					continue;
				}
				Vector3f ax = lp.rot.transform(new Vector3f(1.0f, 0.0f, 0.0f));
				Vector3f ay = lp.rot.transform(new Vector3f(0.0f, 1.0f, 0.0f));
				Vector3f az = lp.rot.transform(new Vector3f(0.0f, 0.0f, 1.0f));
				out.add(new WorldObb(
					lp.x, lp.y, lp.z,
					ax, ay, az,
					Math.max(0.06f, limb.sizeX * lp.scaleX * 0.5f),
					Math.max(0.06f, limb.sizeY * lp.scaleY * 0.5f),
					Math.max(0.06f, limb.sizeZ * lp.scaleZ * 0.5f)
				));
			}
			for (DetachedLimb dl : npc.detachedLimbs) {
				Vector3f ax = dl.rot.transform(new Vector3f(1.0f, 0.0f, 0.0f));
				Vector3f ay = dl.rot.transform(new Vector3f(0.0f, 1.0f, 0.0f));
				Vector3f az = dl.rot.transform(new Vector3f(0.0f, 0.0f, 1.0f));
				out.add(new WorldObb(
					dl.x, dl.y, dl.z,
					ax, ay, az,
					dl.limb.sizeX * 0.5f,
					dl.limb.sizeY * 0.5f,
					dl.limb.sizeZ * 0.5f
				));
			}
		}
	}

	/**
	 * World-space head/torso attachment point for rendering real 3D Blockbench helmets and plate carriers on armored NPCs.
	 */
	public record NpcGearAttachment(
		int npcId,
		double x,
		double y,
		double z,
		Quaternionf rotation,
		boolean isHelmet,
		int visualId,
		boolean livingWarm,
		float deadAgeS
	) {
	}

	/**
	 * Snapshot for rendering a living standing NPC through the 1-to-1 articulated player renderer pipeline.
	 */
	public record LivingArticulatedNpc(
		int npcId,
		double x,
		double y,
		double z,
		float yawRad,
		float walkPos,
		float walkSpeed01,
		boolean crouching,
		boolean sprinting,
		boolean aiming,
		boolean firing,
		boolean reloading,
		boolean limping,
		float reloadProgress01,
		float recoilKick01,
		float flinchEnvelope01,
		int helmetVisualId,
		int vestVisualId,
		int weaponVisualId
	) {
	}

	/**
	 * Collects all living standing NPCs for 1-to-1 rendering via {@link com.sector0.client.render.ArticulatedPlayerRenderer}.
	 */
	public void collectLivingArticulatedNpcs(float partialTick, List<LivingArticulatedNpc> out, IntPredicate livingNpcVisibility) {
		Objects.requireNonNull(out, "out");
		float pt = Float.isFinite(partialTick) ? Math.clamp(partialTick, 0.0f, 1.0f) : 1.0f;
		for (TrackedNpc npc : npcs.values()) {
			RagdollNpcEntry entry = npc.latestEntry;
			if (entry == null || entry.posture() != NpcPosture.STANDING || npc.isObliterated()) {
				continue;
			}
			if (livingNpcVisibility != null && !livingNpcVisibility.test(npc.npcId)) {
				continue;
			}
			double nx = InterpolationMath.lerp(npc.prevSmoothX, npc.smoothX, pt);
			double ny = InterpolationMath.lerp(npc.prevSmoothY, npc.smoothY, pt);
			double nz = InterpolationMath.lerp(npc.prevSmoothZ, npc.smoothZ, pt);
			float yaw = InterpolationMath.lerpAngleRad(npc.prevSmoothYaw, npc.smoothYaw, pt);
			int aiFlags = entry.aiFlags();
			boolean crouch = (aiFlags & com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_CROUCHING) != 0;
			boolean aim = (aiFlags & com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_AIMING) != 0;
			boolean fire = (aiFlags & com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_FIRING) != 0;
			boolean sprint = (aiFlags & com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_SPRINTING) != 0;
			boolean reload = (aiFlags & com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_RELOADING) != 0;
			boolean limp = (aiFlags & com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_LIMPING) != 0;
			float relProg = reload ? Math.clamp(npc.reloadElapsedS / 2.35f, 0.0f, 1.0f) : 0.0f;
			out.add(new LivingArticulatedNpc(
				npc.npcId, nx, ny, nz, yaw,
				npc.walkPosAccum, Math.clamp(npc.smoothMove01, 0.0f, 1.25f),
				crouch, sprint, aim, fire, reload, limp, relProg,
				npc.smoothRecoil01, npc.flinchEnvelope01(),
				entry.helmetVisualId(), entry.vestVisualId(), entry.weaponVisualId()
			));
		}
	}

	/**
	 * Collects live interpolated 3D gear attachment transforms for armored NPCs (standing, leaning, knocked down, or ragdolled).
	 */
	public void collectNpcGearAttachments(float partialTick, List<NpcGearAttachment> out, IntPredicate livingNpcVisibility) {
		collectNpcGearAttachments(partialTick, out, livingNpcVisibility, false);
	}

	public void collectNpcGearAttachments(
		float partialTick,
		List<NpcGearAttachment> out,
		IntPredicate livingNpcVisibility,
		boolean skipStandingLiving
	) {
		Objects.requireNonNull(out, "out");
		float pt = Float.isFinite(partialTick) ? Math.clamp(partialTick, 0.0f, 1.0f) : 1.0f;
		for (TrackedNpc npc : npcs.values()) {
			RagdollNpcEntry entry = npc.latestEntry;
			if (entry == null || (entry.helmetVisualId() == 0 && entry.vestVisualId() == 0)) {
				continue;
			}
			if (skipStandingLiving && entry.posture() == NpcPosture.STANDING && !npc.isObliterated()) {
				continue;
			}
			boolean warm = npc.isLiving();
			if (warm && livingNpcVisibility != null && !livingNpcVisibility.test(npc.npcId)) {
				continue;
			}
			if (entry.helmetVisualId() > 0 && !npc.isHeadDestroyed()) {
				LimbPose lp = npc.limbs[SoldierLimb.HEAD.index];
				if (lp.visible) {
					double lx = InterpolationMath.lerp(lp.prevX, lp.x, pt);
					double ly = InterpolationMath.lerp(lp.prevY, lp.y, pt);
					double lz = InterpolationMath.lerp(lp.prevZ, lp.z, pt);
					Quaternionf rot = lp.prevRot.slerp(lp.rot, pt, new Quaternionf());
					out.add(new NpcGearAttachment(npc.npcId, lx, ly, lz, rot, true, entry.helmetVisualId(), warm, npc.deadAgeS));
				}
			}
			if (entry.vestVisualId() > 0 && !npc.hasTornTorsoCavity()) {
				LimbPose lp = npc.limbs[SoldierLimb.TORSO.index];
				if (lp.visible) {
					double lx = InterpolationMath.lerp(lp.prevX, lp.x, pt);
					double ly = InterpolationMath.lerp(lp.prevY, lp.y, pt);
					double lz = InterpolationMath.lerp(lp.prevZ, lp.z, pt);
					Quaternionf rot = lp.prevRot.slerp(lp.rot, pt, new Quaternionf());
					out.add(new NpcGearAttachment(npc.npcId, lx, ly, lz, rot, false, entry.vestVisualId(), warm, npc.deadAgeS));
				}
			}
		}
	}

	/**
	 * World-space intact limb rendered with the unified 64x64 military soldier skin texture.
	 */
	public record NpcSkinLimb(
		int npcId,
		SoldierLimb limb,
		double x,
		double y,
		double z,
		Quaternionf rotation,
		float sizeX,
		float sizeY,
		float sizeZ,
		boolean livingWarm,
		float deadAgeS
	) {
	}

	/**
	 * World-space held firearm attachment point for armed living NPCs.
	 */
	public record NpcWeaponAttachment(
		int npcId,
		double x,
		double y,
		double z,
		Quaternionf rotation,
		int weaponVisualId,
		boolean aiming,
		boolean firing,
		boolean livingWarm
	) {
	}

	private static float skinSizeX(SoldierLimb limb) {
		return switch (limb) {
			case HEAD -> HEAD_SIZE;
			case TORSO -> 0.48f;
			case LEFT_ARM, RIGHT_ARM -> 0.23f;
			case LEFT_LEG, RIGHT_LEG -> 0.24f;
		};
	}

	private static float skinSizeY(SoldierLimb limb) {
		return switch (limb) {
			case HEAD -> HEAD_SIZE;
			case TORSO -> TORSO_LEN;
			case LEFT_ARM, RIGHT_ARM -> ARM_LEN;
			case LEFT_LEG, RIGHT_LEG -> LEG_LEN;
		};
	}

	private static float skinSizeZ(SoldierLimb limb) {
		return switch (limb) {
			case HEAD -> HEAD_SIZE;
			case TORSO -> 0.25f;
			case LEFT_ARM, RIGHT_ARM -> 0.23f;
			case LEFT_LEG, RIGHT_LEG -> 0.24f;
		};
	}

	/**
	 * Collects all intact NPC body limbs (living, ragdolled, and detached) for unified military skin rendering.
	 */
	public void collectNpcSkinLimbs(float partialTick, List<NpcSkinLimb> out, IntPredicate livingNpcVisibility) {
		collectNpcSkinLimbs(partialTick, out, livingNpcVisibility, false);
	}

	public void collectNpcSkinLimbs(
		float partialTick,
		List<NpcSkinLimb> out,
		IntPredicate livingNpcVisibility,
		boolean skipStandingLiving
	) {
		Objects.requireNonNull(out, "out");
		float pt = Float.isFinite(partialTick) ? Math.clamp(partialTick, 0.0f, 1.0f) : 1.0f;
		for (TrackedNpc npc : npcs.values()) {
			if (skipStandingLiving && npc.latestEntry != null
				&& npc.latestEntry.posture() == NpcPosture.STANDING && !npc.isObliterated()) {
				continue;
			}
			boolean warm = npc.isLiving();
			if (warm && livingNpcVisibility != null && !livingNpcVisibility.test(npc.npcId)) {
				continue;
			}
			float deadAge = npc.deadAgeS;
			boolean tornTorso = npc.hasTornTorsoCavity();
			for (SoldierLimb limb : SoldierLimb.values()) {
				if (limb == SoldierLimb.TORSO && tornTorso) {
					continue;
				}
				LimbPose lp = npc.limbs[limb.index];
				if (!lp.visible) {
					continue;
				}
				double lx = InterpolationMath.lerp(lp.prevX, lp.x, pt);
				double ly = InterpolationMath.lerp(lp.prevY, lp.y, pt);
				double lz = InterpolationMath.lerp(lp.prevZ, lp.z, pt);
				Quaternionf rot = lp.prevRot.slerp(lp.rot, pt, new Quaternionf()).normalize();
				float sx = InterpolationMath.lerp(lp.prevScaleX, lp.scaleX, pt);
				float sy = InterpolationMath.lerp(lp.prevScaleY, lp.scaleY, pt);
				float sz = InterpolationMath.lerp(lp.prevScaleZ, lp.scaleZ, pt);
				out.add(new NpcSkinLimb(
					npc.npcId, limb, lx, ly, lz, rot,
					skinSizeX(limb) * sx, skinSizeY(limb) * sy, skinSizeZ(limb) * sz,
					warm, deadAge
				));
			}
			for (DetachedLimb dl : npc.detachedLimbs) {
				double lx = InterpolationMath.lerp(dl.prevX, dl.x, pt);
				double ly = InterpolationMath.lerp(dl.prevY, dl.y, pt);
				double lz = InterpolationMath.lerp(dl.prevZ, dl.z, pt);
				Quaternionf rot = dl.prevRot.slerp(dl.rot, pt, new Quaternionf()).normalize();
				out.add(new NpcSkinLimb(
					npc.npcId, dl.limb, lx, ly, lz, rot,
					skinSizeX(dl.limb), skinSizeY(dl.limb), skinSizeZ(dl.limb),
					false, deadAge
				));
			}
		}
	}

	/**
	 * Collects held 3D firearm transforms anchored to armed living NPCs' hands.
	 */
	public void collectNpcWeaponAttachments(float partialTick, List<NpcWeaponAttachment> out, IntPredicate livingNpcVisibility) {
		collectNpcWeaponAttachments(partialTick, out, livingNpcVisibility, false);
	}

	public void collectNpcWeaponAttachments(
		float partialTick,
		List<NpcWeaponAttachment> out,
		IntPredicate livingNpcVisibility,
		boolean skipStandingLiving
	) {
		Objects.requireNonNull(out, "out");
		float pt = Float.isFinite(partialTick) ? Math.clamp(partialTick, 0.0f, 1.0f) : 1.0f;
		for (TrackedNpc npc : npcs.values()) {
			RagdollNpcEntry entry = npc.latestEntry;
			if (entry == null || entry.weaponVisualId() <= 0 || !npc.isLiving()) {
				continue;
			}
			if (skipStandingLiving && entry.posture() == NpcPosture.STANDING && !npc.isObliterated()) {
				continue;
			}
			if (livingNpcVisibility != null && !livingNpcVisibility.test(npc.npcId)) {
				continue;
			}
			LimbPose rArm = npc.limbs[SoldierLimb.RIGHT_ARM.index];
			if (!rArm.visible) {
				continue;
			}
			double ax = InterpolationMath.lerp(rArm.prevX, rArm.x, pt);
			double ay = InterpolationMath.lerp(rArm.prevY, rArm.y, pt);
			double az = InterpolationMath.lerp(rArm.prevZ, rArm.z, pt);
			Quaternionf armRot = rArm.prevRot.slerp(rArm.rot, pt, new Quaternionf()).normalize();
			// Right hand grip sits at the distal end (-Y) of the right arm box.
			Vector3f handWorldOff = armRot.transform(new Vector3f(0.0f, -ARM_LEN * 0.44f, 0.04f));
			double wx = ax + handWorldOff.x;
			double wy = ay + handWorldOff.y;
			double wz = az + handWorldOff.z;

			int aiFlags = entry.aiFlags();
			boolean aiming = (aiFlags & com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_AIMING) != 0;
			boolean firing = (aiFlags & com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_FIRING) != 0;
			// Blockbench weapon models have barrel along -Z; NPC faces +Z at yaw, so rotateY(yaw + PI) aligns barrel along NPC forward!
			float pitchRad = InterpolationMath.lerp(-0.34f, 0.0f, npc.smoothAim01) + 0.06f * npc.smoothRecoil01;
			float yawOff = InterpolationMath.lerp(0.32f, 0.0f, npc.smoothAim01);
			Quaternionf wepRot = new Quaternionf()
				.rotationY(npc.smoothYaw + (float) Math.PI + yawOff)
				.rotateX(pitchRad);
			out.add(new NpcWeaponAttachment(
				npc.npcId, wx, wy, wz, wepRot, entry.weaponVisualId(), aiming, firing, true
			));
		}
	}

	/**
	 * Collects all interpolated multi-part voxel soldier boxes, torn-torso cavity walls,
	 * neck stumps, severed detached limbs, and crimson gibs for the current render frame.
	 */
	public void collectRenderBoxes(float partialTick, List<RenderBox> out) {
		collectRenderBoxes(partialTick, out, null, false);
	}

	public void collectRenderBoxes(float partialTick, List<RenderBox> out, IntPredicate livingNpcVisibility) {
		collectRenderBoxes(partialTick, out, livingNpcVisibility, false);
	}

	public void collectRenderBoxes(
		float partialTick,
		List<RenderBox> out,
		IntPredicate livingNpcVisibility,
		boolean skipIntactSkinnedLimbs
	) {
		collectRenderBoxes(partialTick, out, livingNpcVisibility, skipIntactSkinnedLimbs, false);
	}

	public void collectRenderBoxes(
		float partialTick,
		List<RenderBox> out,
		IntPredicate livingNpcVisibility,
		boolean skipIntactSkinnedLimbs,
		boolean skipStandingLiving
	) {
		Objects.requireNonNull(out, "out");
		float pt = Float.isFinite(partialTick) ? Math.clamp(partialTick, 0.0f, 1.0f) : 1.0f;
		Vector3f localOff = new Vector3f();

		for (TrackedNpc npc : npcs.values()) {
			if (skipStandingLiving && npc.latestEntry != null
				&& npc.latestEntry.posture() == NpcPosture.STANDING && !npc.isObliterated()) {
				continue;
			}
			boolean warm = npc.isLiving();
			if (warm && livingNpcVisibility != null && !livingNpcVisibility.test(npc.npcId)) {
				continue;
			}
			float deadAge = npc.deadAgeS;
			boolean tornTorso = npc.hasTornTorsoCavity();
			boolean headless = npc.isHeadDestroyed();

			for (SoldierLimb limb : SoldierLimb.values()) {
				LimbPose lp = npc.limbs[limb.index];
				if (!lp.visible) {
					continue;
				}
				double lx = InterpolationMath.lerp(lp.prevX, lp.x, pt);
				double ly = InterpolationMath.lerp(lp.prevY, lp.y, pt);
				double lz = InterpolationMath.lerp(lp.prevZ, lp.z, pt);
				Quaternionf rot = lp.prevRot.slerp(lp.rot, pt, new Quaternionf()).normalize();
				float sx = InterpolationMath.lerp(lp.prevScaleX, lp.scaleX, pt);
				float sy = InterpolationMath.lerp(lp.prevScaleY, lp.scaleY, pt);
				float sz = InterpolationMath.lerp(lp.prevScaleZ, lp.scaleZ, pt);

				if (!skipIntactSkinnedLimbs || (limb == SoldierLimb.TORSO && tornTorso)) {
					List<LocalDetailBox> parts = detailBoxesFor(limb, tornTorso);
					emitDetailBoxes(out, parts, lx, ly, lz, rot, sx, sy, sz, warm, deadAge, localOff);
				}
				if (!npc.bloodMarks.isEmpty() && !(limb == SoldierLimb.TORSO && tornTorso)) {
					for (LimbBloodMark mark : npc.bloodMarks) {
						if (mark.limb() == limb) {
							emitDetailBoxes(out, mark.boxes(), lx, ly, lz, rot, sx, sy, sz, warm, deadAge, localOff);
						}
					}
				}
				if (limb == SoldierLimb.TORSO) {
					int dMask = npc.destroyedZonesMask();
					if (headless) {
						emitDetailBoxes(out, NECK_STUMP_BOXES, lx, ly, lz, rot, sx, sy, sz, warm, deadAge, localOff);
					}
					if (!npc.limbs[SoldierLimb.LEFT_ARM.index].visible && (dMask & BIT_LEFT_ARM) != 0) {
						emitDetailBoxes(out, LEFT_SHOULDER_STUMP_BOXES, lx, ly, lz, rot, sx, sy, sz, warm, deadAge, localOff);
					}
					if (!npc.limbs[SoldierLimb.RIGHT_ARM.index].visible && (dMask & BIT_RIGHT_ARM) != 0) {
						emitDetailBoxes(out, RIGHT_SHOULDER_STUMP_BOXES, lx, ly, lz, rot, sx, sy, sz, warm, deadAge, localOff);
					}
					if (!npc.limbs[SoldierLimb.LEFT_LEG.index].visible && (dMask & BIT_LEFT_LEG) != 0) {
						emitDetailBoxes(out, LEFT_HIP_STUMP_BOXES, lx, ly, lz, rot, sx, sy, sz, warm, deadAge, localOff);
					}
					if (!npc.limbs[SoldierLimb.RIGHT_LEG.index].visible && (dMask & BIT_RIGHT_LEG) != 0) {
						emitDetailBoxes(out, RIGHT_HIP_STUMP_BOXES, lx, ly, lz, rot, sx, sy, sz, warm, deadAge, localOff);
					}
				}
			}

			for (DetachedLimb dl : npc.detachedLimbs) {
				double lx = InterpolationMath.lerp(dl.prevX, dl.x, pt);
				double ly = InterpolationMath.lerp(dl.prevY, dl.y, pt);
				double lz = InterpolationMath.lerp(dl.prevZ, dl.z, pt);
				Quaternionf rot = dl.prevRot.slerp(dl.rot, pt, new Quaternionf()).normalize();
				if (!skipIntactSkinnedLimbs) {
					emitDetailBoxes(out, detailBoxesFor(dl.limb, false), lx, ly, lz, rot, 1.0f, 1.0f, 1.0f, false, deadAge, localOff);
				}
				if (!npc.bloodMarks.isEmpty()) {
					for (LimbBloodMark mark : npc.bloodMarks) {
						if (mark.limb() == dl.limb) {
							emitDetailBoxes(out, mark.boxes(), lx, ly, lz, rot, 1.0f, 1.0f, 1.0f, false, deadAge, localOff);
						}
					}
				}
			}

			for (GibParticle g : npc.gibs) {
				double gx = InterpolationMath.lerp(g.prevX, g.x, pt);
				double gy = InterpolationMath.lerp(g.prevY, g.y, pt);
				double gz = InterpolationMath.lerp(g.prevZ, g.z, pt);
				Quaternionf rot = g.prevRot.slerp(g.rot, pt, new Quaternionf()).normalize();
				out.add(new RenderBox(gx, gy, gz, rot, g.sizeM, g.sizeM * 0.85f, g.sizeM * 1.1f, g.colorArgb, false, deadAge));
			}
		}
	}

	private static List<LocalDetailBox> detailBoxesFor(SoldierLimb limb, boolean tornTorso) {
		return switch (limb) {
			case HEAD -> HEAD_BOXES;
			case TORSO -> tornTorso ? TORN_TORSO_BOXES : INTACT_TORSO_BOXES;
			case LEFT_ARM, RIGHT_ARM -> ARM_BOXES;
			case LEFT_LEG, RIGHT_LEG -> LEG_BOXES;
		};
	}

	private static void emitDetailBoxes(
		List<RenderBox> out,
		List<LocalDetailBox> parts,
		double baseX, double baseY, double baseZ,
		Quaternionf rot,
		float scaleX, float scaleY, float scaleZ,
		boolean warm,
		float deadAgeS,
		Vector3f scratch
	) {
		for (LocalDetailBox p : parts) {
			rot.transform(scratch.set(p.cx() * scaleX, p.cy() * scaleY, p.cz() * scaleZ));
			out.add(new RenderBox(
				baseX + scratch.x, baseY + scratch.y, baseZ + scratch.z,
				rot,
				p.sx() * scaleX, p.sy() * scaleY, p.sz() * scaleZ,
				p.colorArgb(), warm, deadAgeS
			));
		}
	}

	private static void applyDestroyedLimbVisibility(TrackedNpc npc, NpcPosture posture, int destroyedMask) {
		boolean obliterated = (destroyedMask & BIT_OBLITERATED) != 0;
		for (SoldierLimb limb : SoldierLimb.values()) {
			if (obliterated) {
				// Vaporized / splattered: hide torso and every attached limb (zero intact ribcage left behind).
				npc.limbs[limb.index].visible = false;
			} else if (limb == SoldierLimb.TORSO) {
				// Torso always renders unless obliterated (intact, flattened, or hollow blown-open ribcage).
				npc.limbs[limb.index].visible = true;
			} else if (posture == NpcPosture.DEAD_CRUSHED
				&& (limb == SoldierLimb.LEFT_LEG || limb == SoldierLimb.RIGHT_LEG)) {
				// Track-crushed legs stay visible and pancake-flattened under the tread rather than disappearing.
				npc.limbs[limb.index].visible = true;
			} else {
				npc.limbs[limb.index].visible = (destroyedMask & limb.zoneBitMask) == 0;
			}
		}
	}

	private static LimbPose[] computeProneRecoveryPose(double bx, double gy, double bz, float yaw) {
		LimbPose[] out = newPoseArray();
		Quaternionf flat = new Quaternionf().rotationY(yaw).rotateX((float) (-Math.PI * 0.5)).normalize();
		setPoseLocal(out[SoldierLimb.TORSO.index], bx, gy + 0.16, bz, flat, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f);
		setPoseLocal(out[SoldierLimb.HEAD.index], bx, gy + 0.23, bz, flat, 0.0f, 0.58f, 0.0f, 0.0f, 0.0f, 0.0f);
		setPoseLocal(out[SoldierLimb.LEFT_ARM.index], bx, gy + 0.13, bz, flat, -0.44f, 0.12f, 0.0f, 0.0f, 0.0f, 0.35f);
		setPoseLocal(out[SoldierLimb.RIGHT_ARM.index], bx, gy + 0.13, bz, flat, 0.44f, 0.12f, 0.0f, 0.0f, 0.0f, -0.35f);
		setPoseLocal(out[SoldierLimb.LEFT_LEG.index], bx, gy + 0.14, bz, flat, -0.18f, -0.70f, 0.0f, 0.0f, 0.0f, -0.14f);
		setPoseLocal(out[SoldierLimb.RIGHT_LEG.index], bx, gy + 0.14, bz, flat, 0.18f, -0.70f, 0.0f, 0.0f, 0.0f, 0.14f);
		return out;
	}

	private static LimbPose[] computeAllFoursPose(double bx, double gy, double bz, float yaw) {
		LimbPose[] out = newPoseArray();
		Quaternionf yawQ = new Quaternionf().rotationY(yaw);
		// Chest rolled face-down angled ~18 deg above grass, arms planted pushing off ground, knees tucked.
		setPoseLocal(out[SoldierLimb.TORSO.index], bx, gy, bz, yawQ, 0.0f, 0.44f, 0.0f, 1.28f, 0.0f, 0.0f);
		setPoseLocal(out[SoldierLimb.HEAD.index], bx, gy, bz, yawQ, 0.0f, 0.56f, 0.52f, 0.42f, 0.0f, 0.0f);
		setPoseLocal(out[SoldierLimb.LEFT_ARM.index], bx, gy, bz, yawQ, 0.34f, 0.30f, 0.34f, -0.15f, 0.0f, -0.10f);
		setPoseLocal(out[SoldierLimb.RIGHT_ARM.index], bx, gy, bz, yawQ, -0.34f, 0.30f, 0.34f, -0.15f, 0.0f, 0.10f);
		setPoseLocal(out[SoldierLimb.LEFT_LEG.index], bx, gy, bz, yawQ, 0.16f, 0.24f, -0.34f, 0.85f, 0.0f, 0.0f);
		setPoseLocal(out[SoldierLimb.RIGHT_LEG.index], bx, gy, bz, yawQ, -0.16f, 0.24f, -0.32f, 0.78f, 0.0f, 0.0f);
		return out;
	}

	private static LimbPose[] computeCrouchedRisePose(double bx, double gy, double bz, float yaw) {
		LimbPose[] out = newPoseArray();
		Quaternionf yawQ = new Quaternionf().rotationY(yaw);
		// Pushing upright onto crouched knee/feet stance.
		setPoseLocal(out[SoldierLimb.TORSO.index], bx, gy, bz, yawQ, 0.0f, 0.84f, 0.06f, 0.46f, 0.0f, 0.0f);
		setPoseLocal(out[SoldierLimb.HEAD.index], bx, gy, bz, yawQ, 0.0f, 1.32f, 0.22f, 0.12f, 0.0f, 0.0f);
		setPoseLocal(out[SoldierLimb.LEFT_ARM.index], bx, gy, bz, yawQ, 0.35f, 0.82f, 0.22f, 0.48f, 0.0f, -0.14f);
		setPoseLocal(out[SoldierLimb.RIGHT_ARM.index], bx, gy, bz, yawQ, -0.35f, 0.82f, 0.20f, 0.42f, 0.0f, 0.14f);
		setPoseLocal(out[SoldierLimb.LEFT_LEG.index], bx, gy, bz, yawQ, 0.15f, 0.35f, 0.12f, -0.36f, 0.0f, 0.0f);
		setPoseLocal(out[SoldierLimb.RIGHT_LEG.index], bx, gy, bz, yawQ, -0.15f, 0.34f, -0.16f, 0.34f, 0.0f, 0.0f);
		return out;
	}

	private static LimbPose[] computeStandingPoseArray(double bx, double gy, double bz, float yaw) {
		LimbPose[] out = newPoseArray();
		Quaternionf yawQ = new Quaternionf().rotationY(yaw);
		setPoseLocal(out[SoldierLimb.TORSO.index], bx, gy, bz, yawQ, 0.0f, TORSO_CENTER_Y, 0.0f, 0.0f, 0.0f, 0.0f);
		setPoseLocal(out[SoldierLimb.HEAD.index], bx, gy, bz, yawQ, 0.0f, HEAD_CENTER_Y, 0.0f, 0.0f, 0.0f, 0.0f);
		setPoseLocal(out[SoldierLimb.LEFT_ARM.index], bx, gy, bz, yawQ, SHOULDER_HALF_X, SHOULDER_Y - ARM_LEN * 0.5f, 0.0f, 0.0f, 0.0f, -0.06f);
		setPoseLocal(out[SoldierLimb.RIGHT_ARM.index], bx, gy, bz, yawQ, -SHOULDER_HALF_X, SHOULDER_Y - ARM_LEN * 0.5f, 0.0f, 0.0f, 0.0f, 0.06f);
		setPoseLocal(out[SoldierLimb.LEFT_LEG.index], bx, gy, bz, yawQ, HIP_HALF_X, LEG_LEN * 0.5f, 0.0f, 0.0f, 0.0f, 0.0f);
		setPoseLocal(out[SoldierLimb.RIGHT_LEG.index], bx, gy, bz, yawQ, -HIP_HALF_X, LEG_LEN * 0.5f, 0.0f, 0.0f, 0.0f, 0.0f);
		return out;
	}

	private static LimbPose[] newPoseArray() {
		LimbPose[] arr = new LimbPose[SoldierLimb.values().length];
		for (int i = 0; i < arr.length; i++) {
			arr[i] = new LimbPose();
		}
		return arr;
	}

	private static void setPoseLocal(
		LimbPose lp,
		double bx, double by, double bz,
		Quaternionf baseRot,
		float lx, float ly, float lz,
		float rx, float ry, float rz
	) {
		Vector3f off = baseRot.transform(new Vector3f(lx, ly, lz));
		lp.x = bx + off.x;
		lp.y = by + off.y;
		lp.z = bz + off.z;
		lp.rot.set(baseRot).rotateYXZ(ry, rx, rz).normalize();
		lp.scaleX = lp.scaleY = lp.scaleZ = 1.0f;
		lp.posed = true;
	}

	private static void setLimbLocal(
		TrackedNpc npc, SoldierLimb limb,
		double bx, double by, double bz,
		Quaternionf baseRot,
		float lx, float ly, float lz,
		float rx, float ry, float rz
	) {
		setPoseLocal(npc.limbs[limb.index], bx, by, bz, baseRot, lx, ly, lz, rx, ry, rz);
	}

	private static void setLimbWorld(
		TrackedNpc npc, SoldierLimb limb,
		double x, double y, double z,
		Quaternionf rot
	) {
		LimbPose lp = npc.limbs[limb.index];
		lp.x = x;
		lp.y = y;
		lp.z = z;
		lp.rot.set(rot).normalize();
		lp.scaleX = lp.scaleY = lp.scaleZ = 1.0f;
		lp.posed = true;
	}

	private static void setCrushedLimb(
		TrackedNpc npc, SoldierLimb limb,
		double bx, double by, double bz,
		Quaternionf frameRot,
		float lx, float ly, float lz,
		float scaleX, float scaleY, float scaleZ
	) {
		setCrushedLimb(npc, limb, bx, by, bz, frameRot, lx, ly, lz, frameRot, scaleX, scaleY, scaleZ);
	}

	private static void setCrushedLimb(
		TrackedNpc npc, SoldierLimb limb,
		double bx, double by, double bz,
		Quaternionf frameRot,
		float lx, float ly, float lz,
		Quaternionf limbRot,
		float scaleX, float scaleY, float scaleZ
	) {
		Vector3f off = frameRot.transform(new Vector3f(lx, ly, lz));
		LimbPose lp = npc.limbs[limb.index];
		lp.x = bx + off.x;
		lp.y = by;
		lp.z = bz + off.z;
		lp.rot.set(limbRot).normalize();
		lp.scaleX = scaleX;
		lp.scaleY = scaleY;
		lp.scaleZ = scaleZ;
		lp.posed = true;
	}

	private static void placeLimbBetween(
		TrackedNpc npc,
		SoldierLimb limb,
		double topX, double topY, double topZ,
		double botX, double botY, double botZ,
		Vector3f rightHint
	) {
		Vector3f upAxis = new Vector3f(
			(float) (topX - botX),
			(float) (topY - botY),
			(float) (topZ - botZ)
		);
		if (upAxis.lengthSquared() < 1e-6f) {
			upAxis.set(0.0f, 1.0f, 0.0f);
		} else {
			upAxis.normalize();
		}
		Quaternionf rot = buildLimbBasis(upAxis, rightHint);
		setLimbWorld(npc, limb, 0.5 * (topX + botX), 0.5 * (topY + botY), 0.5 * (topZ + botZ), rot);
	}

	/**
	 * Builds an orthonormal right-handed rotation whose local {@code +Y} aligns with {@code upAxis}
	 * and whose local {@code +X} aligns as closely as possible with {@code rightHint}.
	 */
	private static Quaternionf buildLimbBasis(Vector3f upAxis, Vector3f rightHint) {
		Vector3f y = new Vector3f(upAxis);
		if (y.lengthSquared() < 1e-6f) {
			y.set(0.0f, 1.0f, 0.0f);
		} else {
			y.normalize();
		}
		Vector3f x = new Vector3f(rightHint);
		float dot = x.dot(y);
		x.fma(-dot, y);
		if (x.lengthSquared() < 1e-5f) {
			if (Math.abs(y.y) < 0.9f) {
				x.set(0.0f, 1.0f, 0.0f).cross(y);
			} else {
				x.set(1.0f, 0.0f, 0.0f);
			}
		}
		x.normalize();
		Vector3f z = x.cross(y, new Vector3f()).normalize();
		// Re-orthogonalize X = Y x Z to guarantee det = +1.
		y.cross(z, x).normalize();
		return new org.joml.Matrix3f(
			x.x, x.y, x.z,
			y.x, y.y, y.z,
			z.x, z.y, z.z
		).getNormalizedRotation(new Quaternionf()).normalize();
	}

	private static void enforceDistance(PbdNode a, PbdNode b, double restLen, double stiffness, double weightA) {
		double dx = b.x - a.x;
		double dy = b.y - a.y;
		double dz = b.z - a.z;
		double dist = Math.sqrt(dx * dx + dy * dy + dz * dz);
		if (dist < 1e-6) {
			return;
		}
		double err = (dist - restLen) * stiffness / dist;
		double weightB = 1.0 - weightA;
		a.x += dx * err * weightA;
		a.y += dy * err * weightA;
		a.z += dz * err * weightA;
		b.x -= dx * err * weightB;
		b.y -= dy * err * weightB;
		b.z -= dz * err * weightB;
	}

	private static void enforceMinDistance(PbdNode a, PbdNode b, double minLen, double stiffness) {
		double dx = b.x - a.x;
		double dy = b.y - a.y;
		double dz = b.z - a.z;
		double dist = Math.sqrt(dx * dx + dy * dy + dz * dz);
		if (dist >= minLen || dist < 1e-6) {
			return;
		}
		double corr = (minLen - dist) * stiffness * 0.5 / dist;
		a.x -= dx * corr;
		a.y -= dy * corr;
		a.z -= dz * corr;
		b.x += dx * corr;
		b.y += dy * corr;
		b.z += dz * corr;
	}

	private static boolean isUnderAnyVehicle(double x, double z, Collection<VehicleClientEntity> vehicles) {
		if (vehicles == null || vehicles.isEmpty()) {
			return false;
		}
		for (VehicleClientEntity veh : vehicles) {
			double[] vp = veh.currState().pos();
			double dx = x - vp[0];
			double dz = z - vp[2];
			if (dx * dx + dz * dz > 5.2 * 5.2) {
				continue;
			}
			float yaw = veh.currState().yawRad();
			float cos = (float) Math.cos(yaw);
			float sin = (float) Math.sin(yaw);
			double localX = dx * cos - dz * sin;
			double localZ = dx * sin + dz * cos;
			if (Math.abs(localX) <= 2.05 && Math.abs(localZ) <= 4.15) {
				return true;
			}
		}
		return false;
	}

	private static VehicleClientEntity findNearestVehicle(
		double x, double z, Collection<VehicleClientEntity> vehicles, double maxDistM
	) {
		if (vehicles == null || vehicles.isEmpty()) {
			return null;
		}
		VehicleClientEntity best = null;
		double bestSq = maxDistM * maxDistM;
		for (VehicleClientEntity veh : vehicles) {
			double[] vp = veh.currState().pos();
			double dx = x - vp[0];
			double dz = z - vp[2];
			double dSq = dx * dx + dz * dz;
			if (dSq <= bestSq) {
				bestSq = dSq;
				best = veh;
			}
		}
		return best;
	}

	/**
	 * Classifies a world XZ point against a vehicle's right-handed hull-local X axis ({@code -X} left track, {@code +X} right track).
	 */
	static boolean isPointOnVehicleRightTrack(VehicleClientEntity veh, double wx, double wz) {
		VehicleState vs = veh.currState();
		double[] vp = vs.pos();
		Quaternionf invChassis = InterpolationMath.chassisRotationYXZ(vs.yawRad(), vs.pitchRad(), vs.rollRad()).invert();
		Vector3f local = invChassis.transform(new Vector3f((float) (wx - vp[0]), 0.0f, (float) (wz - vp[2])));
		return local.x >= 0.0f;
	}

	private static double sampleGroundY(SolidBlockQuery world, double x, double y, double z, double fallbackY) {
		if (world == null) {
			return fallbackY;
		}
		OptionalDouble gy = world.surfaceHeightBelow(x, Math.max(y, fallbackY) + 1.25, z, 8.0);
		return gy.isPresent() && Double.isFinite(gy.getAsDouble()) ? gy.getAsDouble() : fallbackY;
	}

	private static double sampleParticleGroundY(SolidBlockQuery world, double x, double y, double z, double fallbackY) {
		if (world == null) {
			return fallbackY;
		}
		OptionalDouble gy = world.surfaceHeightBelow(x, y + 0.5, z, 8.0);
		return gy.isPresent() && Double.isFinite(gy.getAsDouble()) ? gy.getAsDouble() : y - 8.0;
	}

	private static void integrateRotation(Quaternionf q, float ax, float ay, float az, float dt) {
		float wx = ax * dt;
		float wy = ay * dt;
		float wz = az * dt;
		float angle = (float) Math.sqrt(wx * wx + wy * wy + wz * wz);
		if (angle > 1e-6f) {
			float inv = 1.0f / angle;
			Quaternionf delta = new Quaternionf().fromAxisAngleRad(wx * inv, wy * inv, wz * inv, angle);
			delta.mul(q, q).normalize();
		}
	}

	private float nextUnit() {
		int h = (++rngCounter) * 747796405 + 289133645;
		h = ((h >>> ((h >>> 28) + 4)) ^ h) * 277803737;
		h = h ^ (h >>> 22);
		return (h & 0xFFFF) / 65535.0f;
	}

	private static float smoothstep01(float x) {
		float t = Math.clamp(x, 0.0f, 1.0f);
		return t * t * (3.0f - 2.0f * t);
	}

	private static float clampSpeed(float v) {
		return Float.isFinite(v) ? Math.clamp(v, -MAX_NODE_SPEED_MPS, MAX_NODE_SPEED_MPS) : 0.0f;
	}

	private static float clampGibSpeed(float v) {
		return Float.isFinite(v) ? Math.clamp(v, -MAX_GIB_SPEED_MPS, MAX_GIB_SPEED_MPS) : 0.0f;
	}

	private static float finiteOrZero(float v) {
		return Float.isFinite(v) ? v : 0.0f;
	}

	private static double finiteDouble(double v) {
		return Double.isFinite(v) ? v : 0.0;
	}
}
