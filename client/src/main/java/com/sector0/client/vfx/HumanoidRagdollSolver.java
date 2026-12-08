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

	private static final float GRAVITY_MPS2 = 9.81f;
	private static final float MAX_NODE_SPEED_MPS = 14.0f;
	private static final float LEG_LEN = 0.72f;
	private static final float TORSO_LEN = 0.72f;
	private static final float ARM_LEN = 0.68f;
	private static final float HEAD_OFFSET_Y = 0.34f;
	private static final int PBD_SUBSTEPS = 2;
	private static final int PBD_CONSTRAINT_ITERS = 3;

	private static final float[] NODE_CLEARANCE = {
		0.14f, 0.15f, 0.23f, 0.11f, 0.11f, 0.12f, 0.12f
	};
	private static final int[] GIB_PALETTE = {0xFF8C0D12, 0xFFB0141A, 0xFF6B080B, 0xFF5A0609};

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
		boolean resting;

		public void initStanding(double footX, double footY, double footZ, float yawRad) {
			double fx = Double.isFinite(footX) ? footX : 0.0;
			double fy = Double.isFinite(footY) ? footY : 0.0;
			double fz = Double.isFinite(footZ) ? footZ : 0.0;
			float sinY = (float) Math.sin(yawRad);
			float cosY = (float) Math.cos(yawRad);
			float rightX = cosY;
			float rightZ = -sinY;

			setNode(N_PELVIS, fx, fy + LEG_LEN, fz);
			setNode(N_CHEST, fx, fy + LEG_LEN + TORSO_LEN, fz);
			setNode(N_HEAD, fx, fy + LEG_LEN + TORSO_LEN + HEAD_OFFSET_Y, fz);
			setNode(N_LHAND, fx - rightX * 0.36, fy + LEG_LEN + 0.04, fz - rightZ * 0.36);
			setNode(N_RHAND, fx + rightX * 0.36, fy + LEG_LEN + 0.04, fz + rightZ * 0.36);
			setNode(N_LFOOT, fx - rightX * 0.14, fy + 0.12, fz - rightZ * 0.14);
			setNode(N_RFOOT, fx + rightX * 0.14, fy + 0.12, fz + rightZ * 0.14);
			resting = false;
		}

		void setNode(int idx, double nx, double ny, double nz) {
			prevX[idx] = nx;
			prevY[idx] = ny;
			prevZ[idx] = nz;
			x[idx] = nx;
			y[idx] = ny;
			z[idx] = nz;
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
				vy[i] = clamp(vy[i] + sy * topScale + 0.25f, -MAX_NODE_SPEED_MPS, MAX_NODE_SPEED_MPS);
				vz[i] = clamp(vz[i] + sz * topScale - jitter * 0.8f, -MAX_NODE_SPEED_MPS, MAX_NODE_SPEED_MPS);
			}
			resting = false;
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
			if (resting && world != null) {
				OptionalDouble below = world.surfaceHeightBelow(x[N_PELVIS], y[N_PELVIS] + 0.2, z[N_PELVIS], 0.65);
				if (below.isPresent() && Math.abs(y[N_PELVIS] - (below.getAsDouble() + NODE_CLEARANCE[N_PELVIS])) < 0.20) {
					return;
				}
				resting = false;
			}

			float subDt = dt / PBD_SUBSTEPS;
			float maxSpeedSq = 0.0f;
			for (int s = 0; s < PBD_SUBSTEPS; s++) {
				for (int i = 0; i < NODE_COUNT; i++) {
					vy[i] -= GRAVITY_MPS2 * subDt;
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
				}

				for (int iter = 0; iter < PBD_CONSTRAINT_ITERS; iter++) {
					constrainDist(N_PELVIS, N_CHEST, TORSO_LEN, 0.9f);
					constrainDist(N_CHEST, N_HEAD, HEAD_OFFSET_Y, 0.95f);
					constrainDist(N_CHEST, N_LHAND, ARM_LEN, 0.85f);
					constrainDist(N_CHEST, N_RHAND, ARM_LEN, 0.85f);
					constrainDist(N_PELVIS, N_LFOOT, LEG_LEN, 0.88f);
					constrainDist(N_PELVIS, N_RFOOT, LEG_LEN, 0.88f);
					constrainMinDist(N_LFOOT, N_RFOOT, 0.20f);
					constrainMinDist(N_LHAND, N_RHAND, 0.30f);
					constrainMinDist(N_HEAD, N_PELVIS, 0.85f);
				}

				for (int i = 0; i < NODE_COUNT; i++) {
					if (world != null) {
						OptionalDouble floor = world.surfaceHeightBelow(x[i], y[i] + 0.35, z[i], 3.0);
						double minY = floor.isPresent() ? floor.getAsDouble() + NODE_CLEARANCE[i] : Double.NEGATIVE_INFINITY;
						if (y[i] < minY) {
							y[i] = minY;
							if (vy[i] < 0.0f) {
								vy[i] = -vy[i] * 0.15f;
								if (Math.abs(vy[i]) < 0.35f) {
									vy[i] = 0.0f;
								}
							}
							float fric = Math.max(0.0f, 1.0f - 7.5f * subDt);
							vx[i] *= fric;
							vz[i] *= fric;
						}
					}
					if (vehicleObbs != null && !vehicleObbs.isEmpty()) {
						for (WorldObb obb : vehicleObbs) {
							if (obb.containsPoint(x[i], y[i], z[i], NODE_CLEARANCE[i])) {
								double[] pushed = pushPointOutOfObb(obb, x[i], y[i], z[i], NODE_CLEARANCE[i]);
								x[i] = pushed[0];
								y[i] = pushed[1];
								z[i] = pushed[2];
								vx[i] *= 0.4f;
								vz[i] *= 0.4f;
							}
						}
					}
				}
			}

			for (int i = 0; i < NODE_COUNT; i++) {
				float spdSq = vx[i] * vx[i] + vy[i] * vy[i] + vz[i] * vz[i];
				if (spdSq > maxSpeedSq) {
					maxSpeedSq = spdSq;
				}
			}
			if (maxSpeedSq < 0.015f) {
				for (int i = 0; i < NODE_COUNT; i++) {
					vx[i] = 0.0f;
					vy[i] = 0.0f;
					vz[i] = 0.0f;
				}
				resting = true;
			}
		}

		private void constrainDist(int a, int b, float targetLen, float stiffness) {
			double dx = x[b] - x[a];
			double dy = y[b] - y[a];
			double dz = z[b] - z[a];
			double dist = Math.sqrt(dx * dx + dy * dy + dz * dz);
			if (dist < 1e-6) {
				return;
			}
			double diff = (dist - targetLen) / dist * 0.5 * stiffness;
			double cx = dx * diff;
			double cy = dy * diff;
			double cz = dz * diff;
			x[a] += cx;
			y[a] += cy;
			z[a] += cz;
			x[b] -= cx;
			y[b] -= cy;
			z[b] -= cz;
		}

		private void constrainMinDist(int a, int b, float minLen) {
			double dx = x[b] - x[a];
			double dy = y[b] - y[a];
			double dz = z[b] - z[a];
			double dist = Math.sqrt(dx * dx + dy * dy + dz * dz);
			if (dist >= minLen || dist < 1e-6) {
				return;
			}
			double diff = (minLen - dist) / dist * 0.4;
			double cx = dx * diff;
			double cy = dy * diff;
			double cz = dz * diff;
			x[a] -= cx;
			y[a] -= cy;
			z[a] -= cz;
			x[b] += cx;
			y[b] += cy;
			z[b] += cz;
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
		float getUpAlpha;
		Identifier skinTextureId;
		boolean slim;
		final PbdSkeleton skeleton = new PbdSkeleton();

		LivePlayerRagdoll(int entityId, double x, double y, double z, float yawRad, int posture, float[] impulse, Identifier skin, boolean slim) {
			this.entityId = entityId;
			this.posture = posture;
			this.yawRad = yawRad;
			this.skinTextureId = skin;
			this.slim = slim;
			this.skeleton.initStanding(x, y, z, yawRad);
			if (impulse != null && impulse.length == 3) {
				this.skeleton.applyImpulse(impulse[0], impulse[1], impulse[2], entityId);
			}
		}
	}

	public static final class CorpseEntry {
		int corpseId; // 0 until bound by CorpsePostMortemUpdate
		final int ownerEntityId;
		NpcPosture posture;
		int destroyedZonesMask;
		float ageSeconds;
		int lastEventSeq;
		final Identifier skinTextureId;
		final boolean slim;
		final PbdSkeleton skeleton = new PbdSkeleton();
		final List<GibCube> gibs = new ArrayList<>();

		CorpseEntry(int ownerEntityId, double x, double y, double z, float[] impulse, DismembermentKind kind, Optional<BodyZone> destroyedZone, Identifier skin, boolean slim) {
			this.ownerEntityId = ownerEntityId;
			this.skinTextureId = skin;
			this.slim = slim;
			this.skeleton.initStanding(x, y, z, 0.0f);
			if (impulse != null && impulse.length == 3) {
				this.skeleton.applyImpulse(impulse[0], impulse[1], impulse[2], ownerEntityId);
			}
			switch (kind) {
				case INTACT_RAGDOLL -> {
					this.posture = NpcPosture.DEAD_INTACT;
					this.destroyedZonesMask = 0;
				}
				case ZONE_DESTROYED -> {
					this.posture = NpcPosture.DEAD_TORN_OPEN;
					this.destroyedZonesMask = destroyedZone.map(z0 -> 1 << z0.wireTag()).orElse(RagdollNpcManager.BIT_THORAX);
					spawnGibs(x, y + 0.9, z, impulse, 10, ownerEntityId);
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
			return;
		}
		LivePlayerRagdoll existing = livePlayers.get(entityId);
		if (existing == null) {
			livePlayers.put(entityId, new LivePlayerRagdoll(entityId, x, y, z, yawRad, posture, impulse, skinTextureId, slim));
		} else {
			if (existing.posture != posture && posture == POSTURE_KNOCKED_DOWN && impulse != null && impulse.length == 3) {
				existing.skeleton.applyImpulse(impulse[0], impulse[1], impulse[2], entityId);
			}
			existing.posture = posture;
			existing.yawRad = yawRad;
			if (skinTextureId != null) {
				existing.skinTextureId = skinTextureId;
				existing.slim = slim;
			}
		}
	}

	public boolean isPlayerInRagdoll(int entityId) {
		return livePlayers.containsKey(entityId);
	}

	public Optional<HeadCameraSample> sampleHeadCamera(int entityId, float partialTick) {
		PbdSkeleton skel = null;
		float yawRad = 0.0f;
		float getUpFade = 1.0f;
		LivePlayerRagdoll r = livePlayers.get(entityId);
		if (r != null) {
			skel = r.skeleton;
			yawRad = r.yawRad;
			getUpFade = r.posture == POSTURE_GETTING_UP ? (1.0f - r.getUpAlpha) : 1.0f;
		} else {
			Iterator<CorpseEntry> desc = corpses.descendingIterator();
			while (desc.hasNext()) {
				CorpseEntry c = desc.next();
				if (c.ownerEntityId == entityId) {
					skel = c.skeleton;
					break;
				}
			}
		}
		if (skel == null) {
			return Optional.empty();
		}
		float alpha = Math.clamp(Float.isFinite(partialTick) ? partialTick : 1.0f, 0.0f, 1.0f);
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

		CorpseEntry entry = new CorpseEntry(
			msg.entityId(), px, py, pz, msg.impulse(), msg.dismemberment(), msg.destroyedZone(), skinTextureId, slim
		);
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
		if (escalatedCrush || newlyDestroyed != 0) {
			target.skeleton.applyImpulse(upd.impulse()[0], upd.impulse()[1], upd.impulse()[2], upd.corpseId());
			target.spawnGibs(
				target.skeleton.x[N_PELVIS],
				target.skeleton.y[N_PELVIS],
				target.skeleton.z[N_PELVIS],
				upd.impulse(),
				upd.posture() == NpcPosture.DEAD_CRUSHED ? 12 : 14,
				upd.corpseId() + upd.eventSeq()
			);
		}
		return true;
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
				r.getUpAlpha = Math.min(1.0f, r.getUpAlpha + dt / 1.1f);
			} else {
				r.getUpAlpha = 0.0f;
			}
			r.skeleton.step(dt, world, vehicleObbs);
		}
		Iterator<CorpseEntry> it = corpses.iterator();
		while (it.hasNext()) {
			CorpseEntry c = it.next();
			c.ageSeconds += dt;
			if (c.ageSeconds >= CORPSE_LIFETIME_S) {
				it.remove();
				continue;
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
			emitSkeletonBoxes(r.skeleton, 0, false, r.slim, true, 0.0f, alpha, out);
		}
		for (CorpseEntry c : corpses) {
			boolean crushed = c.posture == NpcPosture.DEAD_CRUSHED;
			if ((c.destroyedZonesMask & RagdollNpcManager.BIT_OBLITERATED) == 0) {
				emitSkeletonBoxes(c.skeleton, c.destroyedZonesMask, crushed, c.slim, false, c.ageSeconds, alpha, out);
			}
			for (GibCube g : c.gibs) {
				double gx = InterpolationMath.lerp(g.prevX, g.x, alpha);
				double gy = InterpolationMath.lerp(g.prevY, g.y, alpha);
				double gz = InterpolationMath.lerp(g.prevZ, g.z, alpha);
				out.add(new RenderBox(gx, gy, gz, new Quaternionf(), g.sizeM, g.sizeM, g.sizeM, g.colorArgb, false, c.ageSeconds));
			}
		}
	}

	private static void emitSkeletonBoxes(
		PbdSkeleton skel,
		int destroyedMask,
		boolean crushed,
		boolean slim,
		boolean livingWarm,
		float deadAgeS,
		float alpha,
		List<RenderBox> out
	) {
		float armW = slim ? 0.175f : 0.22f;
		float thickScale = crushed ? RagdollNpcManager.CRUSH_SCALE_THICK : 1.0f;
		float wideScale = crushed ? RagdollNpcManager.CRUSH_SCALE_WIDE : 1.0f;

		// Torso (pelvis -> chest)
		if ((destroyedMask & RagdollNpcManager.MASK_TORSO_CAVITY) != RagdollNpcManager.MASK_TORSO_CAVITY) {
			addLimbBox(skel, N_PELVIS, N_CHEST, 0.46f * wideScale, 0.72f, 0.25f * thickScale, 0xFF4A583B, livingWarm, deadAgeS, alpha, out);
		}
		// Head
		if ((destroyedMask & RagdollNpcManager.BIT_HEAD) == 0) {
			double hx = InterpolationMath.lerp(skel.prevX[N_HEAD], skel.x[N_HEAD], alpha);
			double hy = InterpolationMath.lerp(skel.prevY[N_HEAD], skel.y[N_HEAD], alpha);
			double hz = InterpolationMath.lerp(skel.prevZ[N_HEAD], skel.z[N_HEAD], alpha);
			out.add(new RenderBox(hx, hy, hz, new Quaternionf(), 0.44f * wideScale, 0.44f * thickScale, 0.44f * wideScale, 0xFFD4AC8B, livingWarm, deadAgeS));
		}
		if ((destroyedMask & RagdollNpcManager.BIT_LEFT_ARM) == 0) {
			addLimbBox(skel, N_CHEST, N_LHAND, armW * wideScale, 0.68f, armW * thickScale, 0xFF536142, livingWarm, deadAgeS, alpha, out);
		}
		if ((destroyedMask & RagdollNpcManager.BIT_RIGHT_ARM) == 0) {
			addLimbBox(skel, N_CHEST, N_RHAND, armW * wideScale, 0.68f, armW * thickScale, 0xFF536142, livingWarm, deadAgeS, alpha, out);
		}
		if ((destroyedMask & RagdollNpcManager.BIT_LEFT_LEG) == 0) {
			addLimbBox(skel, N_PELVIS, N_LFOOT, 0.22f * wideScale, 0.72f, 0.22f * thickScale, 0xFF3E4533, livingWarm, deadAgeS, alpha, out);
		}
		if ((destroyedMask & RagdollNpcManager.BIT_RIGHT_LEG) == 0) {
			addLimbBox(skel, N_PELVIS, N_RFOOT, 0.22f * wideScale, 0.72f, 0.22f * thickScale, 0xFF3E4533, livingWarm, deadAgeS, alpha, out);
		}
	}

	private static void addLimbBox(
		PbdSkeleton skel,
		int a,
		int b,
		float sx, float sy, float sz,
		int colorArgb,
		boolean livingWarm,
		float deadAgeS,
		float alpha,
		List<RenderBox> out
	) {
		double ax = InterpolationMath.lerp(skel.prevX[a], skel.x[a], alpha);
		double ay = InterpolationMath.lerp(skel.prevY[a], skel.y[a], alpha);
		double az = InterpolationMath.lerp(skel.prevZ[a], skel.z[a], alpha);
		double bx = InterpolationMath.lerp(skel.prevX[b], skel.x[b], alpha);
		double by = InterpolationMath.lerp(skel.prevY[b], skel.y[b], alpha);
		double bz = InterpolationMath.lerp(skel.prevZ[b], skel.z[b], alpha);
		double mx = (ax + bx) * 0.5;
		double my = (ay + by) * 0.5;
		double mz = (az + bz) * 0.5;
		Vector3f dir = new Vector3f((float) (bx - ax), (float) (by - ay), (float) (bz - az));
		Quaternionf rot = new Quaternionf();
		if (dir.lengthSquared() > 1e-6f) {
			dir.normalize();
			rot.rotationTo(new Vector3f(0.0f, 1.0f, 0.0f), dir);
		}
		out.add(new RenderBox(mx, my, mz, rot, sx, sy, sz, colorArgb, livingWarm, deadAgeS));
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
