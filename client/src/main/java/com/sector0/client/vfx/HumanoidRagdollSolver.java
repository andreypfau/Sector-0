package com.sector0.client.vfx;

import com.sector0.client.input.VehicleCollisionHelper.WorldObb;
import com.sector0.client.protocol.Sector0Messages.BlockDecalEntry;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.CorpsePostMortemUpdate;
import com.sector0.client.protocol.Sector0Messages.CorpseRagdoll;
import com.sector0.client.protocol.Sector0Messages.DecalKind;
import com.sector0.client.protocol.Sector0Messages.DismembermentKind;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.vfx.RagdollNpcManager.RenderBox;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.OptionalDouble;
import net.minecraft.resources.Identifier;
import org.joml.Matrix3f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Unified 7-node Position-Based Dynamics (PBD) humanoid ragdoll engine shared by live players
 * ({@code KnockedDown}/{@code GettingUp}), post-mortem player corpses ({@code 60 s} lifetime with
 * tank-crush &amp; massive-trauma updates), and {@link RagdollNpcManager}.
 * Replaces legacy {@code CorpseRagdollPool}.
 */
public final class HumanoidRagdollSolver {
	public static final int MAX_CORPSES = 64;
	public static final int MAX_BLOOD_MARKS = 28;
	public static final float CORPSE_LIFETIME_S = 60.0f;

	public static final int POSTURE_NORMAL = 0;
	public static final int POSTURE_KNOCKED_DOWN = 1;
	public static final int POSTURE_GETTING_UP = 2;

	public static final float MAX_HEAD_CAMERA_ROLL_DEG = 55.0f;
	public static final float VOMIT_DURATION_S = 1.8f;

	public static final int N_PELVIS = 0;
	public static final int N_CHEST = 1;
	public static final int N_HEAD = 2;
	public static final int N_LHAND = 3;
	public static final int N_RHAND = 4;
	public static final int N_LFOOT = 5;
	public static final int N_RFOOT = 6;
	public static final int NODE_COUNT = 7;

	public static final int BONE_TORSO = 0;
	public static final int BONE_HEAD = 1;
	public static final int BONE_LEFT_ARM = 2;
	public static final int BONE_RIGHT_ARM = 3;
	public static final int BONE_LEFT_LEG = 4;
	public static final int BONE_RIGHT_LEG = 5;
	private static final int BONE_COUNT = 6;

	private static final float GRAVITY_MPS2 = 9.81f;
	private static final float MAX_NODE_SPEED_MPS = 14.0f;
	private static final float LEG_LEN = 0.72f;
	private static final float TORSO_LEN = 0.72f;
	private static final float ARM_LEN = 0.68f;
	private static final float HEAD_OFFSET_Y = 0.34f;
	private static final int PBD_SUBSTEPS = 4;
	private static final int PBD_CONSTRAINT_ITERS = 6;
	private static final int PBD_SEPARATION_ITERS = 4;
	private static final float FLOOR_PROBE_HEADROOM_M = 0.18f;
	private static final float GROUNDED_INV_MASS_SCALE = 0.15f;
	private static final float MIN_DIST_COMPLIANCE = 0.00025f;
	private static final float BILATERAL_COMPLIANCE = 0.00040f;
	private static final float MICRO_VIBRATION_SPEED_MPS = 0.25f;
	private static final float SLEEP_HYSTERESIS_S = 0.35f;

	static final float[] NODE_CLEARANCE = {
		0.16f, 0.17f, 0.24f, 0.13f, 0.13f, 0.14f, 0.14f
	};
	private static final int[][] BONE_PAIRS = {
		{N_PELVIS, N_CHEST},
		{N_CHEST, N_HEAD},
		{N_CHEST, N_LHAND},
		{N_CHEST, N_RHAND},
		{N_PELVIS, N_LFOOT},
		{N_PELVIS, N_RFOOT}
	};
	private static final float[] BONE_MID_CLEARANCE = {
		0.15f, 0.16f, 0.12f, 0.12f, 0.13f, 0.13f
	};
	private static final int[] GIB_PALETTE = {0xFF8C0D12, 0xFFB0141A, 0xFF6B080B, 0xFF5A0609};
	private static final int COL_BLOOD_SOAK = 0xFF5A090D;
	private static final int COL_BLOOD_CORE = 0xFF8E0F15;
	private static final int COL_BLOOD_HOLE = 0xFF280305;

	public record CorpseBloodMark(
		int boneIdx,
		float localX,
		float localY,
		float localZ,
		float size,
		boolean heavy
	) {
	}

	public record HeadCameraSample(
		double x,
		double y,
		double z,
		float yawDeg,
		float pitchDeg,
		float rollDeg
	) {
	}

	public record LimpCameraOffset(float eyeDyM, float pitchDeg, float rollDeg) {
		public static final LimpCameraOffset ZERO = new LimpCameraOffset(0.0f, 0.0f, 0.0f);
	}

	/**
	 * Pure Tarkov-style procedural limp camera solver (smooth raised-power stride pulse so broken legs
	 * hobble authentically without harsh camera shaking):
	 * {@code limpMode == 1} (left leg) or {@code 2} (right leg) dips {@code -0.075 m}, rolls
	 * {@code +-2.2 deg}, and pitches {@code +1.35 deg} asymmetrically only on the injured stride half-cycle;
	 * {@code limpMode == 3} (both legs) dips {@code -0.10 m} and rolls {@code +-2.6 deg} symmetrically every stride.
	 */
	public static LimpCameraOffset computeLimpCameraOffset(
		int limpMode,
		float walkDistCycles,
		boolean painkillerSuppressed
	) {
		if (painkillerSuppressed || limpMode <= 0 || limpMode > 3 || !Float.isFinite(walkDistCycles)) {
			return LimpCameraOffset.ZERO;
		}
		double phase = (walkDistCycles - Math.floor(walkDistCycles)) * Math.PI * 2.0;
		float sinP = (float) Math.sin(phase);
		if (limpMode == 1 || limpMode == 2) {
			float injuredWave = Math.max(0.0f, sinP);
			if (injuredWave <= 1e-4f) {
				return LimpCameraOffset.ZERO;
			}
			float smooth = injuredWave * injuredWave;
			float sign = limpMode == 1 ? -1.0f : 1.0f;
			return new LimpCameraOffset(
				-0.075f * smooth,
				1.35f * smooth,
				sign * 2.2f * smooth
			);
		}
		float absSin = Math.abs(sinP);
		return new LimpCameraOffset(
			-0.10f * absSin,
			1.2f * absSin,
			2.6f * sinP
		);
	}

	/**
	 * Smooth {@code +32 deg} downward head pitch curve over the {@code 1.8 s} vomit episode.
	 */
	public static float computeVomitPitchDeg(float vomitElapsedS) {
		if (!Float.isFinite(vomitElapsedS) || vomitElapsedS < 0.0f || vomitElapsedS >= VOMIT_DURATION_S) {
			return 0.0f;
		}
		float t = vomitElapsedS / VOMIT_DURATION_S;
		return 32.0f * (float) Math.sin(Math.PI * t);
	}

	/**
	 * Reusable 7-node PBD skeleton shared by player knockdowns, player corpses, and NPCs.
	 */
	public static final class PbdSkeleton {
		final double[] prevX = new double[NODE_COUNT];
		final double[] prevY = new double[NODE_COUNT];
		final double[] prevZ = new double[NODE_COUNT];
		final double[] x = new double[NODE_COUNT];
		final double[] y = new double[NODE_COUNT];
		final double[] z = new double[NODE_COUNT];
		final float[] vx = new float[NODE_COUNT];
		final float[] vy = new float[NODE_COUNT];
		final float[] vz = new float[NODE_COUNT];
		private final double[] preX = new double[NODE_COUNT];
		private final double[] preY = new double[NODE_COUNT];
		private final double[] preZ = new double[NODE_COUNT];
		private final double[] floorY = new double[NODE_COUNT];
		private final double[] restFloorY = new double[NODE_COUNT];
		private final boolean[] hitGround = new boolean[NODE_COUNT];
		private final boolean[] hitCeiling = new boolean[NODE_COUNT];
		private final boolean[] hitWall = new boolean[NODE_COUNT];
		private final double[] wallNx = new double[NODE_COUNT];
		private final double[] wallNz = new double[NODE_COUNT];
		private final double[] mtvScratch = new double[6];
		byte faceUpLatch; // 0 = unset, +1 = face-up (+spanDot), -1 = face-down (-spanDot)
		private float lowEnergyTimerS;
		boolean resting;

		public void initStanding(double footX, double footY, double footZ, float yawRad) {
			double fx = Double.isFinite(footX) ? footX : 0.0;
			double fy = Double.isFinite(footY) ? footY : 0.0;
			double fz = Double.isFinite(footZ) ? footZ : 0.0;
			float safeYaw = Float.isFinite(yawRad) ? yawRad : 0.0f;
			float sinY = (float) Math.sin(safeYaw);
			float cosY = (float) Math.cos(safeYaw);
			float rightX = cosY;
			float rightZ = -sinY;
			float fwdX = sinY;
			float fwdZ = cosY;

			// Exact rest-length initialization with natural forward/lateral lean:
			// zero pre-loaded spring bounce on tick 0, yet reliably buckles at hips & torso to collapse flat on drop.
			double footY0 = fy + NODE_CLEARANCE[N_LFOOT];
			double pelvisY = footY0 + 0.7017;
			double chestX = fx + fwdX * 0.11 + rightX * 0.03;
			double chestY = pelvisY + 0.7109;
			double chestZ = fz + fwdZ * 0.11 + rightZ * 0.03;
			setNode(N_PELVIS, fx, pelvisY, fz);
			setNode(N_CHEST, chestX, chestY, chestZ);
			setNode(N_HEAD, chestX + fwdX * 0.08 + rightX * 0.02, chestY + 0.3298, chestZ + fwdZ * 0.08 + rightZ * 0.02);
			setNode(N_LHAND, chestX - rightX * 0.34, chestY - 0.5889, chestZ - rightZ * 0.34);
			setNode(N_RHAND, chestX + rightX * 0.34, chestY - 0.5889, chestZ + rightZ * 0.34);
			setNode(N_LFOOT, fx - rightX * 0.14 - fwdX * 0.08, footY0, fz - rightZ * 0.14 - fwdZ * 0.08);
			setNode(N_RFOOT, fx + rightX * 0.14 - fwdX * 0.08, footY0, fz + rightZ * 0.14 - fwdZ * 0.08);
			for (int i = 0; i < NODE_COUNT; i++) {
				floorY[i] = Double.NEGATIVE_INFINITY;
				restFloorY[i] = Double.NEGATIVE_INFINITY;
			}
			faceUpLatch = 0;
			lowEnergyTimerS = 0.0f;
			resting = false;
		}

		void setNode(int idx, double nx, double ny, double nz) {
			double sx = Double.isFinite(nx) ? nx : 0.0;
			double sy = Double.isFinite(ny) ? ny : 0.0;
			double sz = Double.isFinite(nz) ? nz : 0.0;
			prevX[idx] = sx;
			prevY[idx] = sy;
			prevZ[idx] = sz;
			x[idx] = sx;
			y[idx] = sy;
			z[idx] = sz;
			vx[idx] = 0.0f;
			vy[idx] = 0.0f;
			vz[idx] = 0.0f;
		}

		public void applyImpulse(float ix, float iy, float iz, int seed) {
			float sx = finite(ix);
			float sy = finite(iy);
			float sz = finite(iz);
			for (int i = 0; i < NODE_COUNT; i++) {
				float jitter = (((seed + i * 37) & 15) / 15.0f - 0.5f) * 0.65f;
				float topScale = (i == N_HEAD || i == N_CHEST) ? 1.15f : 0.85f;
				vx[i] = clamp(vx[i] + sx * topScale + jitter, -MAX_NODE_SPEED_MPS, MAX_NODE_SPEED_MPS);
				vy[i] = clamp(vy[i] + sy * topScale, -MAX_NODE_SPEED_MPS, MAX_NODE_SPEED_MPS);
				vz[i] = clamp(vz[i] + sz * topScale - jitter * 0.8f, -MAX_NODE_SPEED_MPS, MAX_NODE_SPEED_MPS);
			}
			lowEnergyTimerS = 0.0f;
			resting = false;
		}

		void applyToppleNudge(int seed) {
			double ang = ((seed * 137) & 255) * (Math.PI * 2.0 / 256.0);
			float dx = (float) Math.cos(ang);
			float dz = (float) Math.sin(ang);
			addNodeVelocity(N_CHEST, dx * 1.10f, 0.0f, dz * 1.10f);
			addNodeVelocity(N_HEAD, dx * 1.25f, 0.0f, dz * 1.25f);
			addNodeVelocity(N_PELVIS, dx * 0.35f, 0.0f, dz * 0.35f);
			addNodeVelocity(N_LFOOT, -dx * 0.25f, 0.0f, -dz * 0.25f);
			addNodeVelocity(N_RFOOT, -dx * 0.25f, 0.0f, -dz * 0.25f);
		}

		void addNodeVelocity(int idx, float dvx, float dvy, float dvz) {
			vx[idx] = clamp(vx[idx] + finite(dvx), -MAX_NODE_SPEED_MPS, MAX_NODE_SPEED_MPS);
			vy[idx] = clamp(vy[idx] + finite(dvy), -MAX_NODE_SPEED_MPS, MAX_NODE_SPEED_MPS);
			vz[idx] = clamp(vz[idx] + finite(dvz), -MAX_NODE_SPEED_MPS, MAX_NODE_SPEED_MPS);
			lowEnergyTimerS = 0.0f;
			resting = false;
		}

		private boolean isNodeOnGround(int idx) {
			return hitGround[idx]
				|| (Double.isFinite(floorY[idx]) && y[idx] <= floorY[idx] + NODE_CLEARANCE[idx] + 0.025);
		}

		private boolean shouldWakeFromRest(SolidBlockQuery world, List<WorldObb> vehicleObbs) {
			for (int i = 0; i < NODE_COUNT; i++) {
				if (Double.isFinite(restFloorY[i])) {
					OptionalDouble below = world.surfaceHeightBelow(x[i], y[i] + FLOOR_PROBE_HEADROOM_M, z[i], 1.2);
					double curFloor = (below.isPresent() && Double.isFinite(below.getAsDouble()))
						? below.getAsDouble()
						: Double.NEGATIVE_INFINITY;
					if (!Double.isFinite(curFloor) || curFloor < restFloorY[i] - 0.05) {
						return true;
					}
				}
				if (resolveVoxelSphere(world, x[i], y[i], z[i], NODE_CLEARANCE[i] - 0.015, mtvScratch)) {
					return true;
				}
				if (vehicleObbs != null && !vehicleObbs.isEmpty()) {
					for (WorldObb obb : vehicleObbs) {
						if (obb.containsPoint(x[i], y[i], z[i], NODE_CLEARANCE[i])) {
							return true;
						}
					}
				}
			}
			return false;
		}

		public void step(float dt, SolidBlockQuery world, List<WorldObb> vehicleObbs) {
			if (!Float.isFinite(dt) || dt <= 0.0f) {
				return;
			}
			for (int i = 0; i < NODE_COUNT; i++) {
				prevX[i] = x[i];
				prevY[i] = y[i];
				prevZ[i] = z[i];
			}
			if (resting) {
				if (world != null && shouldWakeFromRest(world, vehicleObbs)) {
					resting = false;
					lowEnergyTimerS = 0.0f;
				} else {
					return;
				}
			}

			float subDt = dt / PBD_SUBSTEPS;
			if (!Float.isFinite(subDt) || subDt <= 1e-6f) {
				return;
			}
			float invSubDt = 1.0f / subDt;
			float airDrag = Math.max(0.0f, 1.0f - 0.6f * subDt);
			float subDtSq = subDt * subDt;
			float minDistStiff = Math.min(0.42f, 1.0f / (1.0f + MIN_DIST_COMPLIANCE / subDtSq));
			float bilateralStiff = Math.min(0.35f, 1.0f / (1.0f + BILATERAL_COMPLIANCE / subDtSq));
			float floorViscous = (float) Math.pow(0.36, subDt / 0.05);
			float floorCoulombDrop = 0.55f * GRAVITY_MPS2 * subDt;
			float wallSlideDamp = Math.max(0.0f, 1.0f - 14.0f * subDt);

			for (int s = 0; s < PBD_SUBSTEPS; s++) {
				for (int i = 0; i < NODE_COUNT; i++) {
					preX[i] = x[i];
					preY[i] = y[i];
					preZ[i] = z[i];
					hitGround[i] = false;
					hitCeiling[i] = false;
					hitWall[i] = false;
					wallNx[i] = 0.0;
					wallNz[i] = 0.0;

					vy[i] = finite(vy[i]) - GRAVITY_MPS2 * subDt;
					vx[i] = finite(vx[i]);
					vz[i] = finite(vz[i]);
					float spd = (float) Math.sqrt(vx[i] * vx[i] + vy[i] * vy[i] + vz[i] * vz[i]);
					if (spd > MAX_NODE_SPEED_MPS) {
						float k = MAX_NODE_SPEED_MPS / spd;
						vx[i] *= k;
						vy[i] *= k;
						vz[i] *= k;
					}
					x[i] += vx[i] * subDt;
					y[i] += vy[i] * subDt;
					z[i] += vz[i] * subDt;
					if (!Double.isFinite(x[i]) || !Double.isFinite(y[i]) || !Double.isFinite(z[i])) {
						x[i] = preX[i];
						y[i] = preY[i];
						z[i] = preZ[i];
						vx[i] = 0.0f;
						vy[i] = 0.0f;
						vz[i] = 0.0f;
					}

					if (world != null) {
						// Swept 3D wall/voxel MTV pushout BEFORE floor support query so brushing a wall
						// pushes the node clear of the wall column before probing surfaceHeightBelow.
						sweepNodeVoxels(world, i);
						OptionalDouble floor = world.surfaceHeightBelow(x[i], y[i] + FLOOR_PROBE_HEADROOM_M, z[i], 3.5);
						floorY[i] = (floor.isPresent() && Double.isFinite(floor.getAsDouble()))
							? floor.getAsDouble()
							: Double.NEGATIVE_INFINITY;
					} else {
						floorY[i] = Double.NEGATIVE_INFINITY;
					}
				}

				// Phase 1: hard structural bone constraints + 3D voxel/floor/OBB collision projection.
				for (int iter = 0; iter < PBD_CONSTRAINT_ITERS; iter++) {
					solveBoneLengths();
					resolveMidpointVoxels(world, true);
					resolveAllNodeCollisions(world, vehicleObbs, true);
				}

				// XPBD split-impulse velocity derivation BEFORE soft separation constraints:
				// constrainMinDist & enforceBilateralSides position deltas can never inject velocity.
				boolean torsoSupportedNow = (world == null)
					|| ((isNodeOnGround(N_PELVIS) || hitWall[N_PELVIS])
						&& (isNodeOnGround(N_CHEST) || hitWall[N_CHEST]));
				for (int i = 0; i < NODE_COUNT; i++) {
					boolean onGround = hitGround[i];
					if (Double.isFinite(floorY[i])) {
						double minY = floorY[i] + NODE_CLEARANCE[i];
						if (y[i] <= minY + 0.020) {
							if (y[i] < minY) {
								y[i] = minY;
							}
							onGround = true;
						}
					}
					float nvx = finite((float) ((x[i] - preX[i]) * invSubDt)) * airDrag;
					float nvy = finite((float) ((y[i] - preY[i]) * invSubDt)) * airDrag;
					float nvz = finite((float) ((z[i] - preZ[i]) * invSubDt)) * airDrag;

					if (hitCeiling[i] && nvy > 0.0f) {
						nvy = 0.0f;
					}
					if (hitWall[i]) {
						double wLen = Math.hypot(wallNx[i], wallNz[i]);
						if (wLen > 1e-9) {
							float wnx = (float) (wallNx[i] / wLen);
							float wnz = (float) (wallNz[i] / wLen);
							float vn = nvx * wnx + nvz * wnz;
							// Zero-bounce inelastic wall contact (v_n = 0) + strong tangential sliding friction.
							nvx = (nvx - vn * wnx) * wallSlideDamp;
							nvz = (nvz - vn * wnz) * wallSlideDamp;
							if (nvy > 0.0f) {
								nvy = 0.0f;
							} else {
								nvy *= wallSlideDamp;
							}
						}
					}
					if (onGround) {
						nvy = 0.0f;
						float horizSpd = (float) Math.hypot(nvx, nvz);
						if (horizSpd > 1e-5f) {
							float coulomb = torsoSupportedNow ? floorCoulombDrop : (floorCoulombDrop * 0.25f);
							float newSpd = Math.max(0.0f, horizSpd * floorViscous - coulomb);
							float scale = newSpd / horizSpd;
							nvx *= scale;
							nvz *= scale;
						} else {
							nvx = 0.0f;
							nvz = 0.0f;
						}
					}

					float spdSq = nvx * nvx + nvy * nvy + nvz * nvz;
					if (torsoSupportedNow && spdSq < MICRO_VIBRATION_SPEED_MPS * MICRO_VIBRATION_SPEED_MPS) {
						if (onGround || hitWall[i]) {
							nvx *= 0.45f;
							nvy *= 0.45f;
							nvz *= 0.45f;
							if (nvx * nvx + nvy * nvy + nvz * nvz < 0.006f) {
								nvx = 0.0f;
								nvy = 0.0f;
								nvz = 0.0f;
							}
						} else {
							nvx *= 0.65f;
							nvz *= 0.65f;
							if (nvy > 0.0f) {
								nvy *= 0.45f;
							}
						}
					}

					vx[i] = clamp(finite(nvx), -MAX_NODE_SPEED_MPS, MAX_NODE_SPEED_MPS);
					vy[i] = clamp(finite(nvy), -MAX_NODE_SPEED_MPS, MAX_NODE_SPEED_MPS);
					vz[i] = clamp(finite(nvz), -MAX_NODE_SPEED_MPS, MAX_NODE_SPEED_MPS);
				}

				// Phase 2: split-impulse positional-only anatomical separation + re-project bones & collisions.
				for (int iter = 0; iter < PBD_SEPARATION_ITERS; iter++) {
					solveAnatomicalSeparation(minDistStiff, bilateralStiff);
					solveBoneLengths();
					resolveMidpointVoxels(world, false);
					resolveAllNodeCollisions(world, vehicleObbs, false);
				}
			}

			float maxSpeedSq = 0.0f;
			for (int i = 0; i < NODE_COUNT; i++) {
				if (!Double.isFinite(x[i]) || !Double.isFinite(y[i]) || !Double.isFinite(z[i])) {
					x[i] = prevX[i];
					y[i] = prevY[i];
					z[i] = prevZ[i];
					vx[i] = 0.0f;
					vy[i] = 0.0f;
					vz[i] = 0.0f;
				}
				float spdSq = vx[i] * vx[i] + vy[i] * vy[i] + vz[i] * vz[i];
				if (spdSq > maxSpeedSq) {
					maxSpeedSq = spdSq;
				}
			}
			boolean torsoSupported = (world == null)
				|| ((isNodeOnGround(N_PELVIS) || hitWall[N_PELVIS])
					&& (isNodeOnGround(N_CHEST) || hitWall[N_CHEST]));
			if (maxSpeedSq < 0.020f && torsoSupported) {
				lowEnergyTimerS += dt;
				if (lowEnergyTimerS >= SLEEP_HYSTERESIS_S - 1e-4f) {
					for (int i = 0; i < NODE_COUNT; i++) {
						vx[i] = 0.0f;
						vy[i] = 0.0f;
						vz[i] = 0.0f;
						if (world != null) {
							OptionalDouble below = world.surfaceHeightBelow(x[i], y[i] + FLOOR_PROBE_HEADROOM_M, z[i], 1.2);
							restFloorY[i] = (below.isPresent() && Double.isFinite(below.getAsDouble()))
								? below.getAsDouble()
								: Double.NEGATIVE_INFINITY;
						} else {
							restFloorY[i] = Double.NEGATIVE_INFINITY;
						}
					}
					resting = true;
				}
			} else {
				lowEnergyTimerS = 0.0f;
			}
		}

		private void solveBoneLengths() {
			constrainDist(N_PELVIS, N_CHEST, TORSO_LEN, 0.9f);
			constrainDist(N_CHEST, N_HEAD, HEAD_OFFSET_Y, 0.95f);
			constrainDist(N_CHEST, N_LHAND, ARM_LEN, 0.85f);
			constrainDist(N_CHEST, N_RHAND, ARM_LEN, 0.85f);
			constrainDist(N_PELVIS, N_LFOOT, LEG_LEN, 0.88f);
			constrainDist(N_PELVIS, N_RFOOT, LEG_LEN, 0.88f);
		}

		private void solveAnatomicalSeparation(float minDistStiff, float bilateralStiff) {
			// Anatomical joint-angle & non-overlap limits: legs cannot fold over torso/head,
			// arms cannot clip into head/pelvis, and left/right limbs cannot stack or cross.
			constrainMinDist(N_HEAD, N_PELVIS, 0.88f, minDistStiff);
			constrainMinDist(N_CHEST, N_LFOOT, 1.08f, minDistStiff);
			constrainMinDist(N_CHEST, N_RFOOT, 1.08f, minDistStiff);
			constrainMinDist(N_HEAD, N_LFOOT, 1.32f, minDistStiff);
			constrainMinDist(N_HEAD, N_RFOOT, 1.32f, minDistStiff);
			constrainMinDist(N_PELVIS, N_LHAND, 0.38f, minDistStiff);
			constrainMinDist(N_PELVIS, N_RHAND, 0.38f, minDistStiff);
			constrainMinDist(N_HEAD, N_LHAND, 0.52f, minDistStiff);
			constrainMinDist(N_HEAD, N_RHAND, 0.52f, minDistStiff);
			constrainMinDist(N_LFOOT, N_RFOOT, 0.30f, minDistStiff);
			constrainMinDist(N_LHAND, N_RHAND, 0.54f, minDistStiff);
			constrainMinDist(N_LHAND, N_LFOOT, 0.62f, minDistStiff);
			constrainMinDist(N_RHAND, N_RFOOT, 0.62f, minDistStiff);
			constrainMinDist(N_LHAND, N_RFOOT, 0.62f, minDistStiff);
			constrainMinDist(N_RHAND, N_LFOOT, 0.62f, minDistStiff);
			enforceBilateralSides(bilateralStiff);
		}

		private void sweepNodeVoxels(SolidBlockQuery world, int idx) {
			double r = NODE_CLEARANCE[idx];
			double dx = x[idx] - preX[idx];
			double dy = y[idx] - preY[idx];
			double dz = z[idx] - preZ[idx];
			double disp = Math.sqrt(dx * dx + dy * dy + dz * dz);
			double halfClear = 0.5 * r;
			if (disp <= halfClear) {
				if (resolveVoxelSphere(world, x[idx], y[idx], z[idx], r, mtvScratch)) {
					applyNodeVoxelMtv(idx, true);
				}
				return;
			}
			int steps = Math.min(16, Math.max(2, (int) Math.ceil(disp / halfClear)));
			double stepX = dx / steps;
			double stepY = dy / steps;
			double stepZ = dz / steps;
			double cx = preX[idx];
			double cy = preY[idx];
			double cz = preZ[idx];
			for (int k = 0; k < steps; k++) {
				cx += stepX;
				cy += stepY;
				cz += stepZ;
				if (resolveVoxelSphere(world, cx, cy, cz, r, mtvScratch)) {
					cx = mtvScratch[0];
					cy = mtvScratch[1];
					cz = mtvScratch[2];
					recordVoxelContact(idx, mtvScratch[3], mtvScratch[4], mtvScratch[5]);
				}
			}
			x[idx] = cx;
			y[idx] = cy;
			z[idx] = cz;
		}

		private void resolveMidpointVoxels(SolidBlockQuery world, boolean recordContacts) {
			if (world == null) {
				return;
			}
			for (int b = 0; b < BONE_PAIRS.length; b++) {
				int a = BONE_PAIRS[b][0];
				int c = BONE_PAIRS[b][1];
				double mx = 0.5 * (x[a] + x[c]);
				double my = 0.5 * (y[a] + y[c]);
				double mz = 0.5 * (z[a] + z[c]);
				if (!resolveVoxelSphere(world, mx, my, mz, BONE_MID_CLEARANCE[b], mtvScratch)) {
					continue;
				}
				double px = mtvScratch[3];
				double py = mtvScratch[4];
				double pz = mtvScratch[5];
				double pyA = (isNodeOnGround(a) && py > 0.0) ? py * GROUNDED_INV_MASS_SCALE : py;
				double pyC = (isNodeOnGround(c) && py > 0.0) ? py * GROUNDED_INV_MASS_SCALE : py;
				x[a] += px;
				y[a] += pyA;
				z[a] += pz;
				x[c] += px;
				y[c] += pyC;
				z[c] += pz;
				if (recordContacts) {
					recordVoxelContact(a, px, pyA, pz);
					recordVoxelContact(c, px, pyC, pz);
				}
			}
		}

		private void resolveAllNodeCollisions(SolidBlockQuery world, List<WorldObb> vehicleObbs, boolean recordContacts) {
			for (int i = 0; i < NODE_COUNT; i++) {
				if (world != null && resolveVoxelSphere(world, x[i], y[i], z[i], NODE_CLEARANCE[i], mtvScratch)) {
					applyNodeVoxelMtv(i, recordContacts);
				}
				if (Double.isFinite(floorY[i])) {
					double minY = floorY[i] + NODE_CLEARANCE[i];
					if (y[i] < minY) {
						y[i] = minY;
						if (recordContacts) {
							hitGround[i] = true;
						}
					}
				}
				if (vehicleObbs != null && !vehicleObbs.isEmpty()) {
					for (WorldObb obb : vehicleObbs) {
						if (obb.containsPoint(x[i], y[i], z[i], NODE_CLEARANCE[i])) {
							double[] pushed = pushPointOutOfObb(obb, x[i], y[i], z[i], NODE_CLEARANCE[i]);
							if (Double.isFinite(pushed[0]) && Double.isFinite(pushed[1]) && Double.isFinite(pushed[2])) {
								if (recordContacts && pushed[1] > y[i] + 1e-6) {
									hitGround[i] = true;
								}
								x[i] = pushed[0];
								y[i] = pushed[1];
								z[i] = pushed[2];
							}
						}
					}
				}
			}
		}

		private void applyNodeVoxelMtv(int idx, boolean recordContacts) {
			x[idx] = mtvScratch[0];
			y[idx] = mtvScratch[1];
			z[idx] = mtvScratch[2];
			if (recordContacts) {
				recordVoxelContact(idx, mtvScratch[3], mtvScratch[4], mtvScratch[5]);
			}
		}

		private void recordVoxelContact(int idx, double px, double py, double pz) {
			if (Math.hypot(px, pz) > 1e-6) {
				hitWall[idx] = true;
				wallNx[idx] += px;
				wallNz[idx] += pz;
			}
			if (py > 1e-6) {
				hitGround[idx] = true;
			} else if (py < -1e-6) {
				hitCeiling[idx] = true;
			}
		}

		/**
		 * Exact 3D sphere-vs-voxel-AABB Minimum Translation Vector (MTV) pushout with internal-face
		 * suppression so flat floors and wall seams never snag horizontally or vertically.
		 */
		public static boolean resolveVoxelSphere(
			SolidBlockQuery world,
			double px,
			double py,
			double pz,
			double radius,
			double[] out
		) {
			if (!Double.isFinite(px) || !Double.isFinite(py) || !Double.isFinite(pz) || radius <= 0.0) {
				return false;
			}
			double cx = px;
			double cy = py;
			double cz = pz;
			double totalPushX = 0.0;
			double totalPushY = 0.0;
			double totalPushZ = 0.0;
			double rSq = radius * radius;

			int minBx = (int) Math.floor(cx - radius);
			int maxBx = (int) Math.floor(cx + radius);
			int minBy = (int) Math.floor(cy - radius);
			int maxBy = (int) Math.floor(cy + radius);
			int minBz = (int) Math.floor(cz - radius);
			int maxBz = (int) Math.floor(cz + radius);

			for (int by = minBy; by <= maxBy; by++) {
				for (int bx = minBx; bx <= maxBx; bx++) {
					for (int bz = minBz; bz <= maxBz; bz++) {
						if (!world.isSolid(bx, by, bz)) {
							continue;
						}
						double qx = Math.max(bx, Math.min(bx + 1.0, cx));
						double qy = Math.max(by, Math.min(by + 1.0, cy));
						double qz = Math.max(bz, Math.min(bz + 1.0, cz));
						double dx = cx - qx;
						double dy = cy - qy;
						double dz = cz - qz;
						double distSq = dx * dx + dy * dy + dz * dz;
						if (distSq >= rSq) {
							continue;
						}

						double pushX = 0.0;
						double pushY = 0.0;
						double pushZ = 0.0;
						if (distSq > 1e-12) {
							// Suppress internal shared faces between adjacent solid voxels.
							if (dx < -1e-9 && world.isSolid(bx - 1, by, bz)) {
								dx = 0.0;
							} else if (dx > 1e-9 && world.isSolid(bx + 1, by, bz)) {
								dx = 0.0;
							}
							if (dy < -1e-9 && world.isSolid(bx, by - 1, bz)) {
								dy = 0.0;
							} else if (dy > 1e-9 && world.isSolid(bx, by + 1, bz)) {
								dy = 0.0;
							}
							if (dz < -1e-9 && world.isSolid(bx, by, bz - 1)) {
								dz = 0.0;
							} else if (dz > 1e-9 && world.isSolid(bx, by, bz + 1)) {
								dz = 0.0;
							}
							double adjDistSq = dx * dx + dy * dy + dz * dz;
							if (adjDistSq <= 1e-12 || adjDistSq >= rSq) {
								continue;
							}
							double dist = Math.sqrt(adjDistSq);
							double pen = radius - dist;
							double scale = pen / dist;
							pushX = dx * scale;
							pushY = dy * scale;
							pushZ = dz * scale;
						} else {
							// Sphere center is inside the solid voxel: exit via shallowest open face.
							double bestPen = Double.POSITIVE_INFINITY;
							int bestAxis = -1;
							double dNegX = (cx - bx) + radius;
							double dPosX = (bx + 1.0 - cx) + radius;
							double dNegY = (cy - by) + radius;
							double dPosY = (by + 1.0 - cy) + radius;
							double dNegZ = (cz - bz) + radius;
							double dPosZ = (bz + 1.0 - cz) + radius;

							boolean openNegX = !world.isSolid(bx - 1, by, bz);
							boolean openPosX = !world.isSolid(bx + 1, by, bz);
							boolean openNegY = !world.isSolid(bx, by - 1, bz);
							boolean openPosY = !world.isSolid(bx, by + 1, bz);
							boolean openNegZ = !world.isSolid(bx, by, bz - 1);
							boolean openPosZ = !world.isSolid(bx, by, bz + 1);
							boolean anyOpen = openNegX || openPosX || openNegY || openPosY || openNegZ || openPosZ;

							if ((!anyOpen || openNegX) && dNegX < bestPen) { bestPen = dNegX; bestAxis = 0; }
							if ((!anyOpen || openPosX) && dPosX < bestPen) { bestPen = dPosX; bestAxis = 1; }
							if ((!anyOpen || openNegZ) && dNegZ < bestPen) { bestPen = dNegZ; bestAxis = 2; }
							if ((!anyOpen || openPosZ) && dPosZ < bestPen) { bestPen = dPosZ; bestAxis = 3; }
							if ((!anyOpen || openPosY) && dPosY < bestPen) { bestPen = dPosY; bestAxis = 4; }
							if ((!anyOpen || openNegY) && dNegY < bestPen) { bestPen = dNegY; bestAxis = 5; }

							switch (bestAxis) {
								case 0 -> pushX = -bestPen;
								case 1 -> pushX = bestPen;
								case 2 -> pushZ = -bestPen;
								case 3 -> pushZ = bestPen;
								case 4 -> pushY = bestPen;
								case 5 -> pushY = -bestPen;
								default -> {
								}
							}
						}

						cx += pushX;
						cy += pushY;
						cz += pushZ;
						totalPushX += pushX;
						totalPushY += pushY;
						totalPushZ += pushZ;
					}
				}
			}

			out[0] = cx;
			out[1] = cy;
			out[2] = cz;
			out[3] = totalPushX;
			out[4] = totalPushY;
			out[5] = totalPushZ;
			return (totalPushX * totalPushX + totalPushY * totalPushY + totalPushZ * totalPushZ) > 1e-14;
		}

		private void constrainDist(int a, int b, float targetLen, float stiffness) {
			double dx = x[b] - x[a];
			double dy = y[b] - y[a];
			double dz = z[b] - z[a];
			double dist = Math.sqrt(dx * dx + dy * dy + dz * dz);
			if (!Double.isFinite(dist) || dist < 1e-6) {
				return;
			}
			double diff = (dist - targetLen) / dist * stiffness;
			double cx = dx * diff;
			double cy = dy * diff;
			double cz = dz * diff;
			// Grounded nodes use invMass * 0.15 vertically so falling torso/chest never yanks grounded
			// feet/head upward, while horizontal XZ slides evenly so the body collapses flat instead of bridging.
			double wAy = isNodeOnGround(a) ? GROUNDED_INV_MASS_SCALE : 1.0;
			double wBy = isNodeOnGround(b) ? GROUNDED_INV_MASS_SCALE : 1.0;
			double invSumY = 1.0 / (wAy + wBy);
			x[a] += cx * 0.5;
			y[a] += cy * (wAy * invSumY);
			z[a] += cz * 0.5;
			x[b] -= cx * 0.5;
			y[b] -= cy * (wBy * invSumY);
			z[b] -= cz * 0.5;
		}

		private void constrainMinDist(int a, int b, float minLen, float complianceStiff) {
			double dx = x[b] - x[a];
			double dy = y[b] - y[a];
			double dz = z[b] - z[a];
			double dist = Math.sqrt(dx * dx + dy * dy + dz * dz);
			if (!Double.isFinite(dist) || dist >= minLen || dist < 1e-6) {
				return;
			}
			double diff = (minLen - dist) / dist * complianceStiff;
			double cx = dx * diff;
			double cy = dy * diff;
			double cz = dz * diff;
			double wAy = isNodeOnGround(a) ? GROUNDED_INV_MASS_SCALE : 1.0;
			double wBy = isNodeOnGround(b) ? GROUNDED_INV_MASS_SCALE : 1.0;
			double invSumY = 1.0 / (wAy + wBy);
			// Never let pairwise separation bounce grounded nodes upward off the floor.
			double dyA = -cy * (wAy * invSumY);
			double dyB = cy * (wBy * invSumY);
			if (isNodeOnGround(a) && dyA > 0.0) {
				dyA = 0.0;
			}
			if (isNodeOnGround(b) && dyB > 0.0) {
				dyB = 0.0;
			}
			x[a] -= cx * 0.5;
			y[a] += dyA;
			z[a] -= cz * 0.5;
			x[b] += cx * 0.5;
			y[b] += dyB;
			z[b] += cz * 0.5;
		}

		private void enforceBilateralSides(float complianceStiff) {
			double sx = x[N_CHEST] - x[N_PELVIS];
			double sy = y[N_CHEST] - y[N_PELVIS];
			double sz = z[N_CHEST] - z[N_PELVIS];
			double sLen = Math.sqrt(sx * sx + sy * sy + sz * sz);
			if (!Double.isFinite(sLen) || sLen < 1e-4) {
				return;
			}
			sx /= sLen;
			sy /= sLen;
			sz /= sLen;
			// Compute horizontal right-axis perpendicular to torso spine so separation stays flat along XZ (zero bounce).
			double rx = -sz;
			double rz = sx;
			double rLen = Math.hypot(rx, rz);
			if (rLen < 0.08) {
				double hx = (x[N_RHAND] - x[N_LHAND]) + (x[N_RFOOT] - x[N_LFOOT]);
				double hz = (z[N_RHAND] - z[N_LHAND]) + (z[N_RFOOT] - z[N_LFOOT]);
				double hLen = Math.hypot(hx, hz);
				if (hLen < 1e-4) {
					return;
				}
				rx = hx / hLen;
				rz = hz / hLen;
			} else {
				rx /= rLen;
				rz /= rLen;
				// Latch face-up vs face-down handedness on first clear horizontal frame with hysteresis
				// so spanDot sign never flips between frames.
				if (faceUpLatch == 0) {
					double spanDot = ((x[N_RHAND] - x[N_LHAND]) + (x[N_RFOOT] - x[N_LFOOT])) * rx
						+ ((z[N_RHAND] - z[N_LHAND]) + (z[N_RFOOT] - z[N_LFOOT])) * rz;
					if (rLen >= 0.14 && Math.abs(spanDot) >= 0.08) {
						faceUpLatch = (byte) (spanDot >= 0.0 ? 1 : -1);
					} else if (spanDot < 0.0) {
						rx = -rx;
						rz = -rz;
					}
				}
				if (faceUpLatch < 0) {
					rx = -rx;
					rz = -rz;
				}
			}
			pushToSideXZ(N_LHAND, N_CHEST, rx, rz, -0.22, -1.0, complianceStiff);
			pushToSideXZ(N_RHAND, N_CHEST, rx, rz, 0.22, 1.0, complianceStiff);
			pushToSideXZ(N_LFOOT, N_PELVIS, rx, rz, -0.13, -1.0, complianceStiff);
			pushToSideXZ(N_RFOOT, N_PELVIS, rx, rz, 0.13, 1.0, complianceStiff);
		}

		private void pushToSideXZ(int node, int anchor, double rx, double rz, double limitProj, double sideSign, float complianceStiff) {
			double proj = (x[node] - x[anchor]) * rx + (z[node] - z[anchor]) * rz;
			if (sideSign > 0.0 && proj < limitProj) {
				double push = (limitProj - proj) * complianceStiff;
				x[node] += rx * push;
				z[node] += rz * push;
			} else if (sideSign < 0.0 && proj > limitProj) {
				double push = (limitProj - proj) * complianceStiff;
				x[node] += rx * push;
				z[node] += rz * push;
			}
		}
	}

	private static final class GibCube {
		double prevX, prevY, prevZ;
		double x, y, z;
		float vx, vy, vz;
		final float sizeM;
		final int colorArgb;
		boolean resting;

		GibCube(double x, double y, double z, float vx, float vy, float vz, float sizeM, int colorArgb) {
			this.x = x;
			this.y = y;
			this.z = z;
			this.prevX = x;
			this.prevY = y;
			this.prevZ = z;
			this.vx = finite(vx);
			this.vy = finite(vy);
			this.vz = finite(vz);
			this.sizeM = sizeM;
			this.colorArgb = colorArgb;
		}

		void step(float dt, SolidBlockQuery world) {
			prevX = x;
			prevY = y;
			prevZ = z;
			if (resting) {
				return;
			}
			vy -= GRAVITY_MPS2 * dt;
			x += vx * dt;
			y += vy * dt;
			z += vz * dt;
			if (world != null) {
				OptionalDouble floor = world.surfaceHeightBelow(x, y + 0.25, z, 3.0);
				if (floor.isPresent() && y < floor.getAsDouble() + sizeM * 0.5) {
					y = floor.getAsDouble() + sizeM * 0.5;
					vy = 0.0f;
					vx *= Math.max(0.0f, 1.0f - 8.0f * dt);
					vz *= Math.max(0.0f, 1.0f - 8.0f * dt);
					if (vx * vx + vz * vz < 0.02f) {
						vx = 0.0f;
						vz = 0.0f;
						resting = true;
					}
				}
			}
		}
	}

	public static final class LivePlayerRagdoll {
		final int entityId;
		int posture;
		float yawRad;
		float prevGetUpAlpha;
		float getUpAlpha;
		boolean hasGetUpStart;
		double targetX;
		double targetY;
		double targetZ;
		double getUpAnchorX;
		double getUpFloorY;
		double getUpAnchorZ;
		final double[] getUpStartX = new double[NODE_COUNT];
		final double[] getUpStartY = new double[NODE_COUNT];
		final double[] getUpStartZ = new double[NODE_COUNT];
		Identifier skinTextureId;
		boolean slim;
		final PbdSkeleton skeleton = new PbdSkeleton();

		LivePlayerRagdoll(int entityId, double x, double y, double z, float yawRad, int posture, float[] impulse, Identifier skin, boolean slim) {
			this.entityId = entityId;
			this.posture = posture;
			this.yawRad = yawRad;
			this.targetX = Double.isFinite(x) ? x : 0.0;
			this.targetY = Double.isFinite(y) ? y : 0.0;
			this.targetZ = Double.isFinite(z) ? z : 0.0;
			this.skinTextureId = skin;
			this.slim = slim;
			this.skeleton.initStanding(x, y, z, yawRad);
			if (impulse != null && impulse.length == 3) {
				this.skeleton.applyImpulse(impulse[0], impulse[1], impulse[2], entityId);
			}
		}
	}

	public static final class CorpseEntry {
		int corpseId; // Legacy 0x0B frames wait for CorpsePostMortemUpdate.
		float catchUp;
		int rootAgeMs;
		double rootX, rootZ;
		final int ownerEntityId;
		NpcPosture posture;
		int destroyedZonesMask;
		float ageSeconds;
		int lastEventSeq;
		boolean cameraDetached;
		final Identifier skinTextureId;
		final boolean slim;
		final PbdSkeleton skeleton = new PbdSkeleton();
		final List<GibCube> gibs = new ArrayList<>();
		final List<CorpseBloodMark> bloodMarks = new ArrayList<>();

		CorpseEntry(int ownerEntityId, double x, double y, double z, float[] impulse, DismembermentKind kind, Optional<BodyZone> destroyedZone, Identifier skin, boolean slim) {
			this.ownerEntityId = ownerEntityId;
			this.skinTextureId = skin;
			this.slim = slim;
			float impX = (impulse != null && impulse.length == 3) ? finite(impulse[0]) : 0.0f;
			float impY = (impulse != null && impulse.length == 3) ? finite(impulse[1]) : 0.0f;
			float impZ = (impulse != null && impulse.length == 3) ? finite(impulse[2]) : 0.0f;
			double horizImp = Math.hypot(impX, impZ);
			float initYaw = horizImp > 0.2
				? (float) Math.atan2(impX, impZ)
				: (float) (((ownerEntityId * 137) & 255) * (Math.PI * 2.0 / 256.0));
			this.skeleton.initStanding(x, y, z, initYaw);
			if (impulse != null && impulse.length == 3) {
				this.skeleton.applyImpulse(impX, impY, impZ, ownerEntityId);
			}
			if (horizImp < 0.8) {
				this.skeleton.applyToppleNudge(ownerEntityId);
			}
			switch (kind) {
				case INTACT_RAGDOLL -> {
					this.posture = NpcPosture.DEAD_INTACT;
					this.destroyedZonesMask = 0;
				}
				case ZONE_DESTROYED -> {
					this.posture = NpcPosture.DEAD_TORN_OPEN;
					this.destroyedZonesMask = destroyedZone.map(z0 -> 1 << z0.wireTag()).orElse(RagdollNpcManager.BIT_THORAX);
					boolean headDestroyed = (this.destroyedZonesMask & RagdollNpcManager.BIT_HEAD) != 0;
					spawnGibs(x, y + (headDestroyed ? 1.62 : 0.9), z, impulse, headDestroyed ? 16 : 10, ownerEntityId);
				}
				case FULL_BLAST_SCATTER -> {
					this.posture = NpcPosture.DEAD_TORN_OPEN;
					this.destroyedZonesMask = RagdollNpcManager.BIT_OBLITERATED | 0x7F;
					spawnGibs(x, y + 0.9, z, impulse, 20, ownerEntityId);
				}
				case CRUSHED -> {
					this.posture = NpcPosture.DEAD_CRUSHED;
					this.destroyedZonesMask = RagdollNpcManager.BIT_HEAD;
					spawnGibs(x, y + 0.35, z, impulse, 12, ownerEntityId);
				}
			}
		}

		void spawnGibs(double cx, double cy, double cz, float[] baseImp, int count, int seed) {
			float bx = (baseImp != null && baseImp.length == 3) ? finite(baseImp[0]) * 0.45f : 0.0f;
			float by = (baseImp != null && baseImp.length == 3) ? Math.max(1.5f, finite(baseImp[1]) * 0.55f) : 2.2f;
			float bz = (baseImp != null && baseImp.length == 3) ? finite(baseImp[2]) * 0.45f : 0.0f;
			for (int i = 0; i < count; i++) {
				double ang = ((seed * 31 + i * 137) % 360) * Math.PI / 180.0;
				float spd = 2.0f + ((i * 29) % 10) * 0.35f;
				float vx = bx + (float) Math.cos(ang) * spd;
				float vy = by + ((i * 17) % 7) * 0.38f;
				float vz = bz + (float) Math.sin(ang) * spd;
				float sz = 0.09f + (i % 3) * 0.035f;
				int col = GIB_PALETTE[i % GIB_PALETTE.length];
				gibs.add(new GibCube(cx, cy, cz, vx, vy, vz, sz, col));
			}
		}

		public boolean isResting() {
			return skeleton.resting && gibs.stream().allMatch(g -> g.resting);
		}

		public int gibCount() {
			return gibs.size();
		}

		public NpcPosture posture() {
			return posture;
		}

		public int destroyedZonesMask() {
			return destroyedZonesMask;
		}

		public List<CorpseBloodMark> bloodMarks() {
			return List.copyOf(bloodMarks);
		}
	}

	private final Map<Integer, LivePlayerRagdoll> livePlayers = new LinkedHashMap<>();
	private final ArrayDeque<CorpseEntry> corpses = new ArrayDeque<>();

	public void syncLivePlayerPosture(
		int entityId,
		double x, double y, double z,
		float yawRad,
		int posture,
		float[] impulse,
		Identifier skinTextureId,
		boolean slim
	) {
		if (posture == POSTURE_NORMAL) {
			livePlayers.remove(entityId);
			detachCorpseCameraOwner(entityId);
			return;
		}
		LivePlayerRagdoll existing = livePlayers.get(entityId);
		if (existing == null) {
			livePlayers.put(entityId, new LivePlayerRagdoll(entityId, x, y, z, yawRad, posture, impulse, skinTextureId, slim));
		} else {
			if (existing.posture != posture && posture == POSTURE_KNOCKED_DOWN) {
				existing.getUpAlpha = 0.0f;
				existing.prevGetUpAlpha = 0.0f;
				existing.hasGetUpStart = false;
				if (impulse != null && impulse.length == 3) {
					existing.skeleton.applyImpulse(impulse[0], impulse[1], impulse[2], entityId);
				}
			}
			existing.posture = posture;
			existing.yawRad = yawRad;
			if (Double.isFinite(x) && Double.isFinite(y) && Double.isFinite(z)) {
				existing.targetX = x;
				existing.targetY = y;
				existing.targetZ = z;
			}
			if (skinTextureId != null) {
				existing.skinTextureId = skinTextureId;
				existing.slim = slim;
			}
		}
	}

	public void clearLivePlayer(int entityId) {
		livePlayers.remove(entityId);
	}

	public void detachCorpseCameraOwner(int entityId) {
		for (CorpseEntry c : corpses) {
			if (c.ownerEntityId == entityId) {
				c.cameraDetached = true;
			}
		}
	}

	public boolean isPlayerInRagdoll(int entityId) {
		return livePlayers.containsKey(entityId);
	}

	public Optional<HeadCameraSample> sampleHeadCamera(int entityId, float partialTick) {
		return sampleHeadCamera(entityId, partialTick, true);
	}

	public Optional<HeadCameraSample> sampleHeadCamera(int entityId, float partialTick, boolean allowCorpseFallback) {
		PbdSkeleton skel = null;
		float yawRad = 0.0f;
		float getUpFade = 1.0f;
		float alpha = Math.clamp(Float.isFinite(partialTick) ? partialTick : 1.0f, 0.0f, 1.0f);
		LivePlayerRagdoll r = livePlayers.get(entityId);
		if (r != null) {
			skel = r.skeleton;
			yawRad = r.yawRad;
			float interpGetUp = r.prevGetUpAlpha + (r.getUpAlpha - r.prevGetUpAlpha) * alpha;
			getUpFade = r.posture == POSTURE_GETTING_UP ? (1.0f - interpGetUp) : 1.0f;
		} else if (allowCorpseFallback) {
			Iterator<CorpseEntry> desc = corpses.descendingIterator();
			while (desc.hasNext()) {
				CorpseEntry c = desc.next();
				if (c.ownerEntityId == entityId && !c.cameraDetached) {
					skel = c.skeleton;
					break;
				}
			}
		}
		if (skel == null) {
			return Optional.empty();
		}
		double hx = InterpolationMath.lerp(skel.prevX[N_HEAD], skel.x[N_HEAD], alpha);
		double hy = InterpolationMath.lerp(skel.prevY[N_HEAD], skel.y[N_HEAD], alpha);
		double hz = InterpolationMath.lerp(skel.prevZ[N_HEAD], skel.z[N_HEAD], alpha);
		double cx = InterpolationMath.lerp(skel.prevX[N_CHEST], skel.x[N_CHEST], alpha);
		double cy = InterpolationMath.lerp(skel.prevY[N_CHEST], skel.y[N_CHEST], alpha);
		double cz = InterpolationMath.lerp(skel.prevZ[N_CHEST], skel.z[N_CHEST], alpha);
		double px = InterpolationMath.lerp(skel.prevX[N_PELVIS], skel.x[N_PELVIS], alpha);
		double py = InterpolationMath.lerp(skel.prevY[N_PELVIS], skel.y[N_PELVIS], alpha);
		double pz = InterpolationMath.lerp(skel.prevZ[N_PELVIS], skel.z[N_PELVIS], alpha);

		// Compute torso-to-head axis and lateral tilt for realistic but comfortable +-55 deg clamped roll.
		float spineX = (float) (hx - px);
		float spineY = (float) (hy - py);
		float spineZ = (float) (hz - pz);
		float spineLen = (float) Math.sqrt(spineX * spineX + spineY * spineY + spineZ * spineZ);
		float yawDeg = (float) Math.toDegrees(yawRad);
		float pitchDeg = 12.0f;
		float rollDeg = 0.0f;
		if (spineLen > 1e-4f) {
			float upTilt = spineY / spineLen;
			pitchDeg = Math.clamp((1.0f - upTilt) * 32.0f, -45.0f, 65.0f);
			float rightX = (float) Math.cos(yawRad);
			float rightZ = -(float) Math.sin(yawRad);
			float lateral = (spineX * rightX + spineZ * rightZ) / spineLen;
			rollDeg = Math.clamp(lateral * MAX_HEAD_CAMERA_ROLL_DEG * getUpFade, -MAX_HEAD_CAMERA_ROLL_DEG, MAX_HEAD_CAMERA_ROLL_DEG);
		}
		if (!Double.isFinite(hx) || !Double.isFinite(hy) || !Double.isFinite(hz)) {
			hx = cx;
			hy = cy;
			hz = cz;
		}
		return Optional.of(new HeadCameraSample(hx, hy, hz, yawDeg, pitchDeg, rollDeg));
	}

	public Optional<BlockDecalEntry> spawnCorpse(CorpseRagdoll msg, Identifier skinTextureId, boolean slim) {
		Objects.requireNonNull(msg, "msg");
		double[] p = msg.pos();
		double px = (p != null && p.length == 3 && Double.isFinite(p[0])) ? p[0] : 0.0;
		double py = (p != null && p.length == 3 && Double.isFinite(p[1])) ? p[1] : 0.0;
		double pz = (p != null && p.length == 3 && Double.isFinite(p[2])) ? p[2] : 0.0;

		var binding = msg.binding().orElse(null);
		if (binding != null) {
			if (binding.ageMs() >= 60000 || (binding.destroyedMask() & 128) != 0) {
				corpses.removeIf(c -> c.corpseId == binding.corpseId() && c.ownerEntityId == msg.entityId());
				return Optional.empty();
			}
			for (CorpseEntry c : corpses) {
				if (c.corpseId != binding.corpseId()) continue;
				if (c.ownerEntityId == msg.entityId() && binding.ageMs() > c.rootAgeMs) {
					// The Java solver already integrates gravity and wakes when
					// support disappears. Only carry horizontal server motion.
					double dx = px - c.rootX, dz = pz - c.rootZ;
					c.rootAgeMs = binding.ageMs();
					c.rootX = px;
					c.rootZ = pz;
					if (dx != 0 || dz != 0) {
						PbdSkeleton s = c.skeleton;
						s.resting = false;
						s.lowEnergyTimerS = 0f;
						for (int i = 0; i < NODE_COUNT; i++) {
							s.x[i] += dx;
							s.z[i] += dz;
							s.prevX[i] += dx;
							s.prevZ[i] += dz;
						}
					}
				}
				return Optional.empty();
			}
		}
		CorpseEntry entry = new CorpseEntry(
			msg.entityId(), px, py, pz, msg.impulse(), msg.dismemberment(), msg.destroyedZone(), skinTextureId, slim
		);
		if (binding != null) {
			entry.corpseId = binding.corpseId();
			entry.rootAgeMs = binding.ageMs();
			entry.rootX = px;
			entry.rootZ = pz;
			entry.ageSeconds = binding.ageMs() / 1000f;
			entry.catchUp = Math.min(entry.ageSeconds, 2f);
			entry.lastEventSeq = binding.eventSeq();
			entry.destroyedZonesMask |= binding.destroyedMask();
		}
		while (corpses.size() >= MAX_CORPSES) {
			corpses.pollFirst();
		}
		corpses.addLast(entry);

		if (msg.spawnBloodPool()) {
			int bx = (int) Math.floor(px);
			int by = (int) Math.floor(py) - 1;
			int bz = (int) Math.floor(pz);
			return Optional.of(new BlockDecalEntry(new int[] {bx, by, bz}, (byte) 1, DecalKind.BLOOD_POOL));
		}
		return Optional.empty();
	}

	/**
	 * Applies a server {@code CorpsePostMortemUpdate (0x2C)} strictly to the matching corpse record
	 * (completely isolated from live player posture). Unknown/expired {@code corpseId} is a safe no-op.
	 */
	private double[] lastPostMortemHeadPopPos;

	public double[] consumeLastPostMortemHeadPopPos() {
		double[] pos = lastPostMortemHeadPopPos;
		lastPostMortemHeadPopPos = null;
		return pos;
	}

	public boolean applyPostMortemUpdate(CorpsePostMortemUpdate upd) {
		if (upd == null || upd.corpseId() <= 0) {
			return false;
		}
		CorpseEntry target = null;
		for (CorpseEntry c : corpses) {
			if (c.corpseId == upd.corpseId()) {
				target = c;
				break;
			}
		}
		boolean initialBind = false;
		if (target == null && upd.eventSeq() == 1) {
			// Initial bind immediately after CorpseRagdoll for ownerEntityId.
			Iterator<CorpseEntry> desc = corpses.descendingIterator();
			while (desc.hasNext()) {
				CorpseEntry c = desc.next();
				if (c.corpseId == 0 && c.ownerEntityId == upd.ownerEntityId()) {
					c.corpseId = upd.corpseId();
					target = c;
					initialBind = true;
					break;
				}
			}
		}
		if (target == null) {
			return false;
		}
		if (upd.eventSeq() <= target.lastEventSeq && target.lastEventSeq > 0) {
			return false;
		}
		NpcPosture prevPosture = target.posture;
		target.lastEventSeq = upd.eventSeq();
		target.posture = upd.posture();
		int newlyDestroyed = upd.destroyedZonesMask() & ~target.destroyedZonesMask;
		target.destroyedZonesMask |= upd.destroyedZonesMask();
		boolean escalatedCrush = upd.posture() == NpcPosture.DEAD_CRUSHED
			&& !(initialBind && prevPosture == NpcPosture.DEAD_CRUSHED);
		float[] imp = upd.impulse();
		boolean hasImpulse = imp != null && imp.length == 3
			&& (finite(imp[0]) * finite(imp[0]) + finite(imp[1]) * finite(imp[1]) + finite(imp[2]) * finite(imp[2])) > 1e-4f;
		if (escalatedCrush || newlyDestroyed != 0) {
			if (imp != null && imp.length == 3) {
				target.skeleton.applyImpulse(imp[0], imp[1], imp[2], upd.corpseId());
			}
			boolean headPopped = (newlyDestroyed & RagdollNpcManager.BIT_HEAD) != 0
				&& upd.posture() != NpcPosture.DEAD_CRUSHED;
			boolean headOnlyPop = headPopped && (newlyDestroyed & ~RagdollNpcManager.BIT_HEAD) == 0;
			int anchor = headOnlyPop ? N_HEAD : N_PELVIS;
			target.spawnGibs(
				target.skeleton.x[anchor],
				target.skeleton.y[anchor],
				target.skeleton.z[anchor],
				imp,
				upd.posture() == NpcPosture.DEAD_CRUSHED ? 12 : (headOnlyPop ? 16 : 14),
				upd.corpseId() + upd.eventSeq()
			);
			if (headPopped && !initialBind) {
				lastPostMortemHeadPopPos = new double[] {
					target.skeleton.x[N_HEAD],
					target.skeleton.y[N_HEAD],
					target.skeleton.z[N_HEAD]
				};
			}
		} else if (!initialBind && hasImpulse) {
			// Post-mortem bullet impact with no new dismemberment still jolts/twitches the corpse physically.
			target.skeleton.applyImpulse(imp[0], imp[1], imp[2], upd.corpseId() + upd.eventSeq());
		}
		return true;
	}

	/**
	 * Matches an incoming flesh bullet impact against active player corpses, stamps a persistent
	 * bone-local 3D blood wound on the nearest limb/torso/head, and injects a crisp kinetic twitch impulse.
	 */
	public boolean recordFleshBulletImpact(
		double wx,
		double wy,
		double wz,
		float nx,
		float ny,
		float nz,
		boolean heavy
	) {
		if (!Double.isFinite(wx) || !Double.isFinite(wy) || !Double.isFinite(wz) || corpses.isEmpty()) {
			return false;
		}
		float safeNx = finite(nx);
		float safeNy = finite(ny);
		float safeNz = finite(nz);
		float nLen = (float) Math.sqrt(safeNx * safeNx + safeNy * safeNy + safeNz * safeNz);
		if (nLen > 1e-4f) {
			safeNx /= nLen;
			safeNy /= nLen;
			safeNz /= nLen;
		} else {
			safeNx = 0.0f;
			safeNy = 1.0f;
			safeNz = 0.0f;
		}

		CorpseEntry bestCorpse = null;
		int bestBone = -1;
		double bestDist = 0.55;
		Vector3f bestLocal = new Vector3f();
		Vector3f bestLocalNorm = new Vector3f();
		float bestHx = 0.2f;
		float bestHy = 0.2f;
		float bestHz = 0.2f;

		Quaternionf boneRot = new Quaternionf();
		Quaternionf invRot = new Quaternionf();
		Vector3f tmpLocal = new Vector3f();
		Vector3f tmpNorm = new Vector3f();
		double[] center = new double[3];
		float[] sizes = new float[3];

		for (CorpseEntry c : corpses) {
			if ((c.destroyedZonesMask & RagdollNpcManager.BIT_OBLITERATED) != 0) {
				continue;
			}
			boolean crushed = c.posture == NpcPosture.DEAD_CRUSHED;
			for (int bone = 0; bone < BONE_COUNT; bone++) {
				if (!isBoneVisible(c.destroyedZonesMask, bone)) {
					continue;
				}
				resolveBoneFrame(c.skeleton, bone, crushed, c.slim, 1.0f, center, boneRot, sizes);
				double dx = wx - center[0];
				double dy = wy - center[1];
				double dz = wz - center[2];
				if (dx * dx + dy * dy + dz * dz > 1.8 * 1.8) {
					continue;
				}
				invRot.set(boneRot).conjugate().normalize();
				invRot.transform(tmpLocal.set((float) dx, (float) dy, (float) dz));
				float hx = sizes[0] * 0.5f;
				float hy = sizes[1] * 0.5f;
				float hz = sizes[2] * 0.5f;
				float ox = Math.max(0.0f, Math.abs(tmpLocal.x) - hx);
				float oy = Math.max(0.0f, Math.abs(tmpLocal.y) - hy);
				float oz = Math.max(0.0f, Math.abs(tmpLocal.z) - hz);
				double dist = Math.sqrt(ox * ox + oy * oy + oz * oz);
				if (dist < bestDist) {
					bestDist = dist;
					bestCorpse = c;
					bestBone = bone;
					bestLocal.set(tmpLocal);
					invRot.transform(tmpNorm.set(safeNx, safeNy, safeNz));
					bestLocalNorm.set(tmpNorm);
					bestHx = hx;
					bestHy = hy;
					bestHz = hz;
				}
			}
		}

		if (bestCorpse == null || bestBone < 0) {
			return false;
		}

		// Project wound onto the struck surface face in bone-local coordinates.
		float ax = Math.abs(bestLocalNorm.x);
		float ay = Math.abs(bestLocalNorm.y);
		float az = Math.abs(bestLocalNorm.z);
		float lx = clamp(bestLocal.x, -(bestHx - 0.03f), bestHx - 0.03f);
		float ly = clamp(bestLocal.y, -(bestHy - 0.03f), bestHy - 0.03f);
		float lz = clamp(bestLocal.z, -(bestHz - 0.03f), bestHz - 0.03f);
		if (az >= ax && az >= ay) {
			lz = (bestLocalNorm.z >= 0.0f ? 1.0f : -1.0f) * bestHz;
		} else if (ax >= ay) {
			lx = (bestLocalNorm.x >= 0.0f ? 1.0f : -1.0f) * bestHx;
		} else {
			ly = (bestLocalNorm.y >= 0.0f ? 1.0f : -1.0f) * bestHy;
		}
		float markSize = heavy ? 0.145f : 0.105f;
		if (bestCorpse.bloodMarks.size() >= MAX_BLOOD_MARKS) {
			bestCorpse.bloodMarks.remove(0);
		}
		bestCorpse.bloodMarks.add(new CorpseBloodMark(bestBone, lx, ly, lz, markSize, heavy));

		// Apply crisp kinetic bullet twitch along incoming travel direction (-normal) to the struck bone's nodes.
		float imp = heavy ? 2.6f : 1.85f;
		float tx = -safeNx * imp;
		float ty = -safeNy * imp;
		float tz = -safeNz * imp;
		if (Math.hypot(tx, tz) < 0.55f) {
			// Top-down shot into a flat corpse still jolts the struck limb slightly laterally on the ground.
			int h = Float.floatToIntBits((float) (wx * 31.0 + wz * 47.0)) ^ bestCorpse.ownerEntityId;
			double ang = (h & 255) * (Math.PI * 2.0 / 256.0);
			tx += (float) Math.cos(ang) * (imp * 0.55f);
			tz += (float) Math.sin(ang) * (imp * 0.55f);
		}
		ty = clamp(ty, -imp, 0.35f);
		applyBoneTwitchImpulse(bestCorpse.skeleton, bestBone, tx, ty, tz);
		return true;
	}

	private static void captureGetUpStart(LivePlayerRagdoll r, SolidBlockQuery world) {
		PbdSkeleton s = r.skeleton;
		for (int i = 0; i < NODE_COUNT; i++) {
			r.getUpStartX[i] = s.x[i];
			r.getUpStartY[i] = s.y[i];
			r.getUpStartZ[i] = s.z[i];
		}
		r.getUpAnchorX = s.x[N_PELVIS];
		r.getUpAnchorZ = s.z[N_PELVIS];
		double fallbackFloor = Math.min(s.y[N_PELVIS] - NODE_CLEARANCE[N_PELVIS],
			Math.min(s.y[N_LFOOT] - NODE_CLEARANCE[N_LFOOT], s.y[N_RFOOT] - NODE_CLEARANCE[N_RFOOT]));
		double targetFloor = r.targetY;
		if (world != null) {
			OptionalDouble floor = world.surfaceHeightBelow(r.targetX, Math.max(s.y[N_PELVIS], r.targetY) + 0.5, r.targetZ, 1.5);
			if (floor.isPresent() && Double.isFinite(floor.getAsDouble())) {
				targetFloor = floor.getAsDouble();
			} else {
				targetFloor = fallbackFloor;
			}
		} else {
			targetFloor = Math.max(fallbackFloor, r.targetY);
		}
		r.getUpFloorY = Double.isFinite(targetFloor) ? targetFloor : fallbackFloor;
		r.hasGetUpStart = true;
	}

	/**
	 * Drives all 7 ragdoll nodes along a single continuous C1 curve from ground rest -> kneeling push-up (0.45)
	 * -> crouched rise (0.80) -> upright standing (1.00, exact 1.62 m MC standing eye height at authoritative XZ)
	 * with per-node floor/voxel clearance so neither 3P body nor 1P head camera ever teleports or clips blocks.
	 */
	private static void applyGetUpChoreography(LivePlayerRagdoll r, SolidBlockQuery world) {
		PbdSkeleton s = r.skeleton;
		float a = Math.clamp(r.getUpAlpha, 0.0f, 1.0f);
		float safeYaw = Float.isFinite(r.yawRad) ? r.yawRad : 0.0f;
		// Minecraft yaw convention: forward = (-sin, +cos), right = (-cos, -sin)
		double sinY = Math.sin(safeYaw);
		double cosY = Math.cos(safeYaw);
		double fwdX = -sinY, fwdZ = cosY;
		double rightX = -cosY, rightZ = -sinY;
		// Smoothly glide horizontal anchor from knocked-back pelvis to authoritative player XZ
		float posSmooth = a * a * (3.0f - 2.0f * a);
		double ax = r.getUpAnchorX + (r.targetX - r.getUpAnchorX) * posSmooth;
		double fy = r.getUpFloorY;
		double az = r.getUpAnchorZ + (r.targetZ - r.getUpAnchorZ) * posSmooth;

		double[] kX = new double[NODE_COUNT], kY = new double[NODE_COUNT], kZ = new double[NODE_COUNT];
		double[] cX = new double[NODE_COUNT], cY = new double[NODE_COUNT], cZ = new double[NODE_COUNT];
		double[] tX = new double[NODE_COUNT], tY = new double[NODE_COUNT], tZ = new double[NODE_COUNT];
		double footY0 = fy + NODE_CLEARANCE[N_LFOOT];

		// 1) Kneeling push-up (a = 0.45): hands planted pushing chest up, feet tucked under hips
		setLocalNode(kX, kY, kZ, N_PELVIS, ax, fy + 0.56, az, rightX, rightZ, fwdX, fwdZ, 0.0, -0.06);
		setLocalNode(kX, kY, kZ, N_CHEST, ax, fy + 0.94, az, rightX, rightZ, fwdX, fwdZ, 0.0, 0.24);
		setLocalNode(kX, kY, kZ, N_HEAD, ax, fy + 1.14, az, rightX, rightZ, fwdX, fwdZ, 0.0, 0.38);
		setLocalNode(kX, kY, kZ, N_LHAND, ax, fy + 0.16, az, rightX, rightZ, fwdX, fwdZ, -0.30, 0.36);
		setLocalNode(kX, kY, kZ, N_RHAND, ax, fy + 0.16, az, rightX, rightZ, fwdX, fwdZ, 0.30, 0.36);
		setLocalNode(kX, kY, kZ, N_LFOOT, ax, footY0, az, rightX, rightZ, fwdX, fwdZ, -0.15, -0.32);
		setLocalNode(kX, kY, kZ, N_RFOOT, ax, footY0, az, rightX, rightZ, fwdX, fwdZ, 0.15, -0.18);

		// 2) Crouched rise (a = 0.80): feet planted, torso rising, hands lifting
		setLocalNode(cX, cY, cZ, N_PELVIS, ax, fy + 0.72, az, rightX, rightZ, fwdX, fwdZ, 0.0, -0.02);
		setLocalNode(cX, cY, cZ, N_CHEST, ax, fy + 1.24, az, rightX, rightZ, fwdX, fwdZ, 0.0, 0.12);
		setLocalNode(cX, cY, cZ, N_HEAD, ax, fy + 1.46, az, rightX, rightZ, fwdX, fwdZ, 0.0, 0.18);
		setLocalNode(cX, cY, cZ, N_LHAND, ax, fy + 0.74, az, rightX, rightZ, fwdX, fwdZ, -0.32, 0.18);
		setLocalNode(cX, cY, cZ, N_RHAND, ax, fy + 0.74, az, rightX, rightZ, fwdX, fwdZ, 0.32, 0.18);
		setLocalNode(cX, cY, cZ, N_LFOOT, ax, footY0, az, rightX, rightZ, fwdX, fwdZ, -0.14, -0.08);
		setLocalNode(cX, cY, cZ, N_RFOOT, ax, footY0, az, rightX, rightZ, fwdX, fwdZ, 0.14, -0.04);

		// 3) Full standing (a = 1.00): N_HEAD matches exact 1.62 m Minecraft standing eye height (ZERO camera pop on exit!)
		double standPelY = fy + 0.82;
		double standChestY = fy + 1.38;
		setLocalNode(tX, tY, tZ, N_PELVIS, ax, standPelY, az, rightX, rightZ, fwdX, fwdZ, 0.0, 0.0);
		setLocalNode(tX, tY, tZ, N_CHEST, ax, standChestY, az, rightX, rightZ, fwdX, fwdZ, 0.0, 0.02);
		setLocalNode(tX, tY, tZ, N_HEAD, ax, fy + 1.62, az, rightX, rightZ, fwdX, fwdZ, 0.0, 0.02);
		setLocalNode(tX, tY, tZ, N_LHAND, ax, standChestY - 0.56, az, rightX, rightZ, fwdX, fwdZ, -0.34, 0.02);
		setLocalNode(tX, tY, tZ, N_RHAND, ax, standChestY - 0.56, az, rightX, rightZ, fwdX, fwdZ, 0.34, 0.02);
		setLocalNode(tX, tY, tZ, N_LFOOT, ax, footY0, az, rightX, rightZ, fwdX, fwdZ, -0.14, -0.03);
		setLocalNode(tX, tY, tZ, N_RFOOT, ax, footY0, az, rightX, rightZ, fwdX, fwdZ, 0.14, -0.03);

		// Single continuous C1 Bezier/cubic blend across [start -> kneel -> crouch -> stand] (no mid-motion velocity stops!)
		double om = 1.0 - a;
		double b0 = om * om * om;
		double b1 = 3.0 * om * om * a;
		double b2 = 3.0 * om * a * a;
		double b3 = a * a * a;
		for (int i = 0; i < NODE_COUNT; i++) {
			s.prevX[i] = s.x[i];
			s.prevY[i] = s.y[i];
			s.prevZ[i] = s.z[i];
			double nx = b0 * r.getUpStartX[i] + b1 * kX[i] + b2 * cX[i] + b3 * tX[i];
			double ny = b0 * r.getUpStartY[i] + b1 * kY[i] + b2 * cY[i] + b3 * tY[i];
			double nz = b0 * r.getUpStartZ[i] + b1 * kZ[i] + b2 * cZ[i] + b3 * tZ[i];
			// Keep every node strictly above local floor and out of solid blocks during stand-up
			if (world != null) {
				OptionalDouble nodeFloor = world.surfaceHeightBelow(nx, ny + 0.35, nz, 0.8);
				if (nodeFloor.isPresent() && Double.isFinite(nodeFloor.getAsDouble())) {
					ny = Math.max(ny, nodeFloor.getAsDouble() + NODE_CLEARANCE[i]);
				}
				int bx = (int) Math.floor(nx);
				int by = (int) Math.floor(ny);
				int bz = (int) Math.floor(nz);
				if (world.isSolid(bx, by, bz)) {
					// Pull node horizontally back toward authoritative standing column if a limb enters a side wall
					nx = ax + (nx - ax) * 0.25;
					nz = az + (nz - az) * 0.25;
					if (world.isSolid((int) Math.floor(nx), by, (int) Math.floor(nz))) {
						ny = Math.max(ny, by + 1.0 + NODE_CLEARANCE[i]);
					}
				}
			}
			s.x[i] = nx;
			s.y[i] = Math.max(ny, fy + NODE_CLEARANCE[i]);
			s.z[i] = nz;
			s.vx[i] = 0.0f;
			s.vy[i] = 0.0f;
			s.vz[i] = 0.0f;
		}
		s.resting = false;
	}

	private static void setLocalNode(
		double[] ox, double[] oy, double[] oz, int idx,
		double ax, double y, double az,
		double rx, double rz, double fx, double fz,
		double rightOff, double fwdOff
	) {
		ox[idx] = ax + rx * rightOff + fx * fwdOff;
		oy[idx] = y;
		oz[idx] = az + rz * rightOff + fz * fwdOff;
	}

	private static void applyBoneTwitchImpulse(PbdSkeleton skel, int bone, float ix, float iy, float iz) {
		switch (bone) {
			case BONE_TORSO -> {
				skel.addNodeVelocity(N_CHEST, ix * 0.85f, iy * 0.65f, iz * 0.85f);
				skel.addNodeVelocity(N_PELVIS, ix * 0.70f, iy * 0.50f, iz * 0.70f);
			}
			case BONE_HEAD -> {
				skel.addNodeVelocity(N_HEAD, ix, iy * 0.75f, iz);
				skel.addNodeVelocity(N_CHEST, ix * 0.40f, iy * 0.30f, iz * 0.40f);
			}
			case BONE_LEFT_ARM -> {
				skel.addNodeVelocity(N_LHAND, ix, iy * 0.75f, iz);
				skel.addNodeVelocity(N_CHEST, ix * 0.35f, iy * 0.25f, iz * 0.35f);
			}
			case BONE_RIGHT_ARM -> {
				skel.addNodeVelocity(N_RHAND, ix, iy * 0.75f, iz);
				skel.addNodeVelocity(N_CHEST, ix * 0.35f, iy * 0.25f, iz * 0.35f);
			}
			case BONE_LEFT_LEG -> {
				skel.addNodeVelocity(N_LFOOT, ix, iy * 0.75f, iz);
				skel.addNodeVelocity(N_PELVIS, ix * 0.35f, iy * 0.25f, iz * 0.35f);
			}
			case BONE_RIGHT_LEG -> {
				skel.addNodeVelocity(N_RFOOT, ix, iy * 0.75f, iz);
				skel.addNodeVelocity(N_PELVIS, ix * 0.35f, iy * 0.25f, iz * 0.35f);
			}
			default -> {
			}
		}
	}

	public Optional<NpcPosture> corpsePosture(int corpseId) {
		for (CorpseEntry c : corpses) {
			if (c.corpseId == corpseId) {
				return Optional.of(c.posture);
			}
		}
		return Optional.empty();
	}

	public int activeCorpseCount() {
		return corpses.size();
	}

	public List<CorpseEntry> activeCorpses() {
		return List.copyOf(corpses);
	}

	public boolean isEmpty() {
		return livePlayers.isEmpty() && corpses.isEmpty();
	}

	public void clear() {
		livePlayers.clear();
		corpses.clear();
	}

	/**
	 * Collects solid oriented limb boxes for all active player ragdolls and corpses so ejected
	 * shell casings physically bounce off them.
	 */
	public void collectCollisionObbs(List<WorldObb> out) {
		Objects.requireNonNull(out, "out");
		if (isEmpty()) {
			return;
		}
		List<RenderBox> boxes = new ArrayList<>((livePlayers.size() + corpses.size()) * 6);
		collectRenderBoxes(1.0f, boxes);
		for (RenderBox b : boxes) {
			Vector3f ax = b.rotation().transform(new Vector3f(1.0f, 0.0f, 0.0f));
			Vector3f ay = b.rotation().transform(new Vector3f(0.0f, 1.0f, 0.0f));
			Vector3f az = b.rotation().transform(new Vector3f(0.0f, 0.0f, 1.0f));
			out.add(new WorldObb(
				b.x(), b.y(), b.z(),
				ax, ay, az,
				b.sizeX() * 0.5f, b.sizeY() * 0.5f, b.sizeZ() * 0.5f
			));
		}
	}

	public void step(float dt, SolidBlockQuery world, List<WorldObb> vehicleObbs) {
		if (!Float.isFinite(dt) || dt <= 0.0f) {
			return;
		}
		for (LivePlayerRagdoll r : livePlayers.values()) {
			if (r.posture == POSTURE_GETTING_UP) {
				if (!r.hasGetUpStart) {
					captureGetUpStart(r, world);
				}
				r.prevGetUpAlpha = r.getUpAlpha;
				r.getUpAlpha = Math.min(1.0f, r.getUpAlpha + dt / 1.1f);
				applyGetUpChoreography(r, world);
			} else {
				r.prevGetUpAlpha = 0.0f;
				r.getUpAlpha = 0.0f;
				r.hasGetUpStart = false;
				r.skeleton.step(dt, world, vehicleObbs);
			}
		}
		Iterator<CorpseEntry> it = corpses.iterator();
		while (it.hasNext()) {
			CorpseEntry c = it.next();
			c.ageSeconds += dt;
			if (c.ageSeconds >= CORPSE_LIFETIME_S) {
				it.remove();
				continue;
			}
			while (c.catchUp > 0f) {
				float advance = Math.min(c.catchUp, 0.05f);
				c.skeleton.step(advance, world, vehicleObbs);
				c.catchUp -= advance;
			}
			c.skeleton.step(dt, world, vehicleObbs);
			for (GibCube g : c.gibs) {
				g.step(dt, world);
			}
		}
	}

	/**
	 * Collects oriented world-space render boxes for all active live player knockdowns and player corpses
	 * so {@link Sector0VfxRenderer} renders them in the exact same batched pass as {@link RagdollNpcManager}.
	 */
	public void collectRenderBoxes(float partialTick, List<RenderBox> out) {
		float alpha = Math.clamp(Float.isFinite(partialTick) ? partialTick : 1.0f, 0.0f, 1.0f);
		for (LivePlayerRagdoll r : livePlayers.values()) {
			emitSkeletonBoxes(r.skeleton, 0, false, r.slim, true, 0.0f, alpha, null, out);
		}
		for (CorpseEntry c : corpses) {
			boolean crushed = c.posture == NpcPosture.DEAD_CRUSHED;
			if ((c.destroyedZonesMask & RagdollNpcManager.BIT_OBLITERATED) == 0) {
				emitSkeletonBoxes(c.skeleton, c.destroyedZonesMask, crushed, c.slim, false, c.ageSeconds, alpha, c.bloodMarks, out);
			}
			for (GibCube g : c.gibs) {
				double gx = InterpolationMath.lerp(g.prevX, g.x, alpha);
				double gy = InterpolationMath.lerp(g.prevY, g.y, alpha);
				double gz = InterpolationMath.lerp(g.prevZ, g.z, alpha);
				out.add(new RenderBox(gx, gy, gz, new Quaternionf(), g.sizeM, g.sizeM, g.sizeM, g.colorArgb, false, c.ageSeconds));
			}
		}
	}

	private static boolean isBoneVisible(int destroyedMask, int bone) {
		return switch (bone) {
			case BONE_TORSO -> (destroyedMask & RagdollNpcManager.MASK_TORSO_CAVITY) != RagdollNpcManager.MASK_TORSO_CAVITY;
			case BONE_HEAD -> (destroyedMask & RagdollNpcManager.BIT_HEAD) == 0;
			case BONE_LEFT_ARM -> (destroyedMask & RagdollNpcManager.BIT_LEFT_ARM) == 0;
			case BONE_RIGHT_ARM -> (destroyedMask & RagdollNpcManager.BIT_RIGHT_ARM) == 0;
			case BONE_LEFT_LEG -> (destroyedMask & RagdollNpcManager.BIT_LEFT_LEG) == 0;
			case BONE_RIGHT_LEG -> (destroyedMask & RagdollNpcManager.BIT_RIGHT_LEG) == 0;
			default -> false;
		};
	}

	private static int boneColorArgb(int bone) {
		return switch (bone) {
			case BONE_TORSO -> 0xFF4A583B;
			case BONE_HEAD -> 0xFFD4AC8B;
			case BONE_LEFT_ARM, BONE_RIGHT_ARM -> 0xFF536142;
			default -> 0xFF3E4533;
		};
	}

	private static void resolveBoneFrame(
		PbdSkeleton skel,
		int bone,
		boolean crushed,
		boolean slim,
		float alpha,
		double[] outCenter,
		Quaternionf outRot,
		float[] outSize
	) {
		float armW = slim ? 0.175f : 0.22f;
		float thickScale = crushed ? RagdollNpcManager.CRUSH_SCALE_THICK : 1.0f;
		float wideScale = crushed ? RagdollNpcManager.CRUSH_SCALE_WIDE : 1.0f;

		double px = InterpolationMath.lerp(skel.prevX[N_PELVIS], skel.x[N_PELVIS], alpha);
		double py = InterpolationMath.lerp(skel.prevY[N_PELVIS], skel.y[N_PELVIS], alpha);
		double pz = InterpolationMath.lerp(skel.prevZ[N_PELVIS], skel.z[N_PELVIS], alpha);
		double cx = InterpolationMath.lerp(skel.prevX[N_CHEST], skel.x[N_CHEST], alpha);
		double cy = InterpolationMath.lerp(skel.prevY[N_CHEST], skel.y[N_CHEST], alpha);
		double cz = InterpolationMath.lerp(skel.prevZ[N_CHEST], skel.z[N_CHEST], alpha);
		double lhx = InterpolationMath.lerp(skel.prevX[N_LHAND], skel.x[N_LHAND], alpha);
		double lhy = InterpolationMath.lerp(skel.prevY[N_LHAND], skel.y[N_LHAND], alpha);
		double lhz = InterpolationMath.lerp(skel.prevZ[N_LHAND], skel.z[N_LHAND], alpha);
		double rhx = InterpolationMath.lerp(skel.prevX[N_RHAND], skel.x[N_RHAND], alpha);
		double rhy = InterpolationMath.lerp(skel.prevY[N_RHAND], skel.y[N_RHAND], alpha);
		double rhz = InterpolationMath.lerp(skel.prevZ[N_RHAND], skel.z[N_RHAND], alpha);

		Vector3f spine = new Vector3f((float) (cx - px), (float) (cy - py), (float) (cz - pz));
		if (spine.lengthSquared() < 1e-6f) {
			spine.set(0.0f, 1.0f, 0.0f);
		} else {
			spine.normalize();
		}
		Vector3f rightHint = new Vector3f((float) (rhx - lhx), (float) (rhy - lhy), (float) (rhz - lhz));
		Quaternionf torsoRot = buildOrientedBasis(spine, rightHint);
		Vector3f rightAxis = torsoRot.transform(new Vector3f(1.0f, 0.0f, 0.0f)).normalize();

		if (bone == BONE_HEAD) {
			double hx = InterpolationMath.lerp(skel.prevX[N_HEAD], skel.x[N_HEAD], alpha);
			double hy = InterpolationMath.lerp(skel.prevY[N_HEAD], skel.y[N_HEAD], alpha);
			double hz = InterpolationMath.lerp(skel.prevZ[N_HEAD], skel.z[N_HEAD], alpha);
			outCenter[0] = hx;
			outCenter[1] = hy;
			outCenter[2] = hz;
			Vector3f neck = new Vector3f((float) (hx - cx), (float) (hy - cy), (float) (hz - cz));
			outRot.set(neck.lengthSquared() > 1e-5f ? buildOrientedBasis(neck.normalize(), rightAxis) : torsoRot);
			outSize[0] = 0.44f * wideScale;
			outSize[1] = 0.44f * thickScale;
			outSize[2] = 0.44f * wideScale;
			return;
		}
		if (bone == BONE_TORSO) {
			outCenter[0] = (px + cx) * 0.5;
			outCenter[1] = (py + cy) * 0.5;
			outCenter[2] = (pz + cz) * 0.5;
			outRot.set(torsoRot);
			outSize[0] = 0.46f * wideScale;
			outSize[1] = 0.72f;
			outSize[2] = 0.25f * thickScale;
			return;
		}

		// Anchor limbs at anatomical shoulder/hip sockets instead of torso centerline so bones never stack inside torso.
		double ax;
		double ay;
		double az;
		double bx;
		double by;
		double bz;
		switch (bone) {
			case BONE_LEFT_ARM -> {
				ax = cx - rightAxis.x * 0.28;
				ay = cy - rightAxis.y * 0.28;
				az = cz - rightAxis.z * 0.28;
				bx = lhx; by = lhy; bz = lhz;
				outSize[0] = armW * wideScale; outSize[1] = 0.68f; outSize[2] = armW * thickScale;
			}
			case BONE_RIGHT_ARM -> {
				ax = cx + rightAxis.x * 0.28;
				ay = cy + rightAxis.y * 0.28;
				az = cz + rightAxis.z * 0.28;
				bx = rhx; by = rhy; bz = rhz;
				outSize[0] = armW * wideScale; outSize[1] = 0.68f; outSize[2] = armW * thickScale;
			}
			case BONE_LEFT_LEG -> {
				ax = px - rightAxis.x * 0.12;
				ay = py - rightAxis.y * 0.12;
				az = pz - rightAxis.z * 0.12;
				bx = InterpolationMath.lerp(skel.prevX[N_LFOOT], skel.x[N_LFOOT], alpha);
				by = InterpolationMath.lerp(skel.prevY[N_LFOOT], skel.y[N_LFOOT], alpha);
				bz = InterpolationMath.lerp(skel.prevZ[N_LFOOT], skel.z[N_LFOOT], alpha);
				outSize[0] = 0.22f * wideScale; outSize[1] = 0.72f; outSize[2] = 0.22f * thickScale;
			}
			default -> {
				ax = px + rightAxis.x * 0.12;
				ay = py + rightAxis.y * 0.12;
				az = pz + rightAxis.z * 0.12;
				bx = InterpolationMath.lerp(skel.prevX[N_RFOOT], skel.x[N_RFOOT], alpha);
				by = InterpolationMath.lerp(skel.prevY[N_RFOOT], skel.y[N_RFOOT], alpha);
				bz = InterpolationMath.lerp(skel.prevZ[N_RFOOT], skel.z[N_RFOOT], alpha);
				outSize[0] = 0.22f * wideScale; outSize[1] = 0.72f; outSize[2] = 0.22f * thickScale;
			}
		}
		outCenter[0] = (ax + bx) * 0.5;
		outCenter[1] = (ay + by) * 0.5;
		outCenter[2] = (az + bz) * 0.5;
		Vector3f dir = new Vector3f((float) (bx - ax), (float) (by - ay), (float) (bz - az));
		outRot.set(dir.lengthSquared() > 1e-6f ? buildOrientedBasis(dir.normalize(), rightAxis) : torsoRot);
	}

	private static Quaternionf buildOrientedBasis(Vector3f yAxis, Vector3f xHint) {
		Vector3f y = new Vector3f(yAxis);
		if (y.lengthSquared() < 1e-6f) {
			return new Quaternionf();
		}
		y.normalize();
		Vector3f x = new Vector3f(xHint);
		x.fma(-x.dot(y), y);
		if (x.lengthSquared() < 1e-6f) {
			Vector3f ref = Math.abs(y.y) < 0.9f ? new Vector3f(0.0f, 1.0f, 0.0f) : new Vector3f(1.0f, 0.0f, 0.0f);
			x.set(ref).cross(y);
		}
		x.normalize();
		Vector3f z = new Vector3f(x).cross(y).normalize();
		return new Quaternionf().setFromNormalized(new Matrix3f(x, y, z)).normalize();
	}

	private static void emitSkeletonBoxes(
		PbdSkeleton skel,
		int destroyedMask,
		boolean crushed,
		boolean slim,
		boolean livingWarm,
		float deadAgeS,
		float alpha,
		List<CorpseBloodMark> bloodMarks,
		List<RenderBox> out
	) {
		double[] center = new double[3];
		float[] sizes = new float[3];
		Vector3f scratch = new Vector3f();
		for (int bone = 0; bone < BONE_COUNT; bone++) {
			if (!isBoneVisible(destroyedMask, bone)) {
				continue;
			}
			Quaternionf rot = new Quaternionf();
			resolveBoneFrame(skel, bone, crushed, slim, alpha, center, rot, sizes);
			out.add(new RenderBox(center[0], center[1], center[2], rot, sizes[0], sizes[1], sizes[2], boneColorArgb(bone), livingWarm, deadAgeS));
			if (bloodMarks != null && !bloodMarks.isEmpty()) {
				float hx = sizes[0] * 0.5f;
				float hy = sizes[1] * 0.5f;
				float hz = sizes[2] * 0.5f;
				for (CorpseBloodMark mark : bloodMarks) {
					if (mark.boneIdx() == bone) {
						emitBloodMarkBoxes(center, rot, hx, hy, hz, mark, livingWarm, deadAgeS, scratch, out);
					}
				}
			}
		}
	}

	private static void emitBloodMarkBoxes(
		double[] center,
		Quaternionf rot,
		float hx,
		float hy,
		float hz,
		CorpseBloodMark mark,
		boolean livingWarm,
		float deadAgeS,
		Vector3f scratch,
		List<RenderBox> out
	) {
		float rx = hx > 1e-4f ? Math.abs(mark.localX()) / hx : 0.0f;
		float ry = hy > 1e-4f ? Math.abs(mark.localY()) / hy : 0.0f;
		float rz = hz > 1e-4f ? Math.abs(mark.localZ()) / hz : 0.0f;
		float sz = mark.size();
		if (rz >= rx && rz >= ry) {
			float sign = mark.localZ() >= 0.0f ? 1.0f : -1.0f;
			float w = Math.min(sz, Math.max(0.06f, hx * 1.55f));
			float h = Math.min(sz * 1.08f, Math.max(0.06f, hy * 1.35f));
			float zBase = sign * hz;
			emitLocalDecalBox(center, rot, mark.localX(), mark.localY(), zBase + sign * 0.004f, w, h * 0.90f, 0.006f, COL_BLOOD_SOAK, livingWarm, deadAgeS, scratch, out);
			emitLocalDecalBox(center, rot, mark.localX(), mark.localY(), zBase + sign * 0.007f, w * 0.56f, h * 0.52f, 0.006f, COL_BLOOD_CORE, livingWarm, deadAgeS, scratch, out);
			emitLocalDecalBox(center, rot, mark.localX(), mark.localY(), zBase + sign * 0.010f, Math.min(0.028f, w * 0.25f), Math.min(0.028f, h * 0.25f), 0.006f, COL_BLOOD_HOLE, livingWarm, deadAgeS, scratch, out);
		} else if (rx >= ry) {
			float sign = mark.localX() >= 0.0f ? 1.0f : -1.0f;
			float w = Math.min(sz, Math.max(0.06f, hz * 1.55f));
			float h = Math.min(sz * 1.08f, Math.max(0.06f, hy * 1.35f));
			float xBase = sign * hx;
			emitLocalDecalBox(center, rot, xBase + sign * 0.004f, mark.localY(), mark.localZ(), 0.006f, h * 0.90f, w, COL_BLOOD_SOAK, livingWarm, deadAgeS, scratch, out);
			emitLocalDecalBox(center, rot, xBase + sign * 0.007f, mark.localY(), mark.localZ(), 0.006f, h * 0.52f, w * 0.56f, COL_BLOOD_CORE, livingWarm, deadAgeS, scratch, out);
			emitLocalDecalBox(center, rot, xBase + sign * 0.010f, mark.localY(), mark.localZ(), 0.006f, Math.min(0.028f, h * 0.25f), Math.min(0.028f, w * 0.25f), COL_BLOOD_HOLE, livingWarm, deadAgeS, scratch, out);
		} else {
			float sign = mark.localY() >= 0.0f ? 1.0f : -1.0f;
			float w = Math.min(sz, Math.max(0.06f, hx * 1.55f));
			float d = Math.min(sz, Math.max(0.06f, hz * 1.55f));
			float yBase = sign * hy;
			emitLocalDecalBox(center, rot, mark.localX(), yBase + sign * 0.004f, mark.localZ(), w, 0.006f, d * 0.90f, COL_BLOOD_SOAK, livingWarm, deadAgeS, scratch, out);
			emitLocalDecalBox(center, rot, mark.localX(), yBase + sign * 0.007f, mark.localZ(), w * 0.56f, 0.006f, d * 0.52f, COL_BLOOD_CORE, livingWarm, deadAgeS, scratch, out);
			emitLocalDecalBox(center, rot, mark.localX(), yBase + sign * 0.010f, mark.localZ(), Math.min(0.028f, w * 0.25f), 0.006f, Math.min(0.028f, d * 0.25f), COL_BLOOD_HOLE, livingWarm, deadAgeS, scratch, out);
		}
	}

	private static void emitLocalDecalBox(
		double[] center,
		Quaternionf rot,
		float lx, float ly, float lz,
		float sx, float sy, float sz,
		int colorArgb,
		boolean livingWarm,
		float deadAgeS,
		Vector3f scratch,
		List<RenderBox> out
	) {
		rot.transform(scratch.set(lx, ly, lz));
		out.add(new RenderBox(
			center[0] + scratch.x,
			center[1] + scratch.y,
			center[2] + scratch.z,
			rot,
			sx, sy, sz,
			colorArgb,
			livingWarm,
			deadAgeS
		));
	}

	private static double[] pushPointOutOfObb(WorldObb obb, double px, double py, double pz, float margin) {
		double rx = px - obb.cx();
		double ry = py - obb.cy();
		double rz = pz - obb.cz();
		double lx = rx * obb.axisX().x + ry * obb.axisX().y + rz * obb.axisX().z;
		double ly = rx * obb.axisY().x + ry * obb.axisY().y + rz * obb.axisY().z;
		double lz = rx * obb.axisZ().x + ry * obb.axisZ().y + rz * obb.axisZ().z;
		double ex = obb.hx() + margin;
		double ey = obb.hy() + margin;
		double ez = obb.hz() + margin;
		double penX = ex - Math.abs(lx);
		double penY = ey - Math.abs(ly);
		double penZ = ez - Math.abs(lz);
		if (penY <= penX && penY <= penZ) {
			ly = ly >= 0.0 ? ey : -ey;
		} else if (penX <= penZ) {
			lx = lx >= 0.0 ? ex : -ex;
		} else {
			lz = lz >= 0.0 ? ez : -ez;
		}
		return new double[] {
			obb.cx() + obb.axisX().x * lx + obb.axisY().x * ly + obb.axisZ().x * lz,
			obb.cy() + obb.axisX().y * lx + obb.axisY().y * ly + obb.axisZ().y * lz,
			obb.cz() + obb.axisX().z * lx + obb.axisY().z * ly + obb.axisZ().z * lz
		};
	}

	private static float finite(float v) {
		return Float.isFinite(v) ? v : 0.0f;
	}

	private static float clamp(float v, float lo, float hi) {
		return Math.max(lo, Math.min(hi, v));
	}
}
