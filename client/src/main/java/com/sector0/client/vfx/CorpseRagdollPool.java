package com.sector0.client.vfx;

import com.sector0.client.input.VehicleCollisionHelper.WorldObb;
import com.sector0.client.protocol.Sector0Messages.BlockDecalEntry;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.CorpseRagdoll;
import com.sector0.client.protocol.Sector0Messages.DecalKind;
import com.sector0.client.protocol.Sector0Messages.DismembermentKind;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Iterator;
import java.util.List;
import java.util.Objects;
import java.util.Optional;
import java.util.OptionalDouble;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Client-side pool of 6-cuboid voxel ragdolls and pixel-art crimson gibs supporting
 * intact tumble, targeted zone destruction, and full blast scatter.
 */
public final class CorpseRagdollPool {
	public static final int MAX_RAGDOLLS = 64;
	public static final float LIFETIME_S = 45.0f;

	private static final int ZONE_DESTROYED_GIB_COUNT = 10;
	private static final int FULL_SCATTER_GIB_COUNT = 20;
	private static final float GRAVITY_MPS2 = 9.81f;
	private static final float AIR_DRAG_PER_S = 0.25f;
	private static final float BOUNCE_RESTITUTION = 0.22f;
	private static final float BOUNCE_MIN_VEL_MPS = 0.7f;
	private static final float GROUND_FRICTION_PER_S = 8.0f;
	private static final float ANGULAR_DAMPING_PER_S = 8.5f;
	private static final float WALL_BOUNCE_RESTITUTION = 0.30f;

	public enum LimbKind {
		HEAD(0.50f, 0.50f, 0.50f, 0.0f, 0.625f, 0.0f, 0xFF6B7352),
		TORSO(0.50f, 0.75f, 0.25f, 0.0f, 0.0f, 0.0f, 0xFF4E5B3E),
		LEFT_ARM(0.25f, 0.75f, 0.25f, -0.375f, 0.0f, 0.0f, 0xFF5D6849),
		RIGHT_ARM(0.25f, 0.75f, 0.25f, 0.375f, 0.0f, 0.0f, 0xFF5D6849),
		LEFT_LEG(0.25f, 0.75f, 0.25f, -0.125f, -0.75f, 0.0f, 0xFF454938),
		RIGHT_LEG(0.25f, 0.75f, 0.25f, 0.125f, -0.75f, 0.0f, 0xFF454938);

		final float sizeX;
		final float sizeY;
		final float sizeZ;
		final float torsoOffsetX;
		final float torsoOffsetY;
		final float torsoOffsetZ;
		final int colorArgb;

		LimbKind(
			float sizeX, float sizeY, float sizeZ,
			float torsoOffsetX, float torsoOffsetY, float torsoOffsetZ,
			int colorArgb
		) {
			this.sizeX = sizeX;
			this.sizeY = sizeY;
			this.sizeZ = sizeZ;
			this.torsoOffsetX = torsoOffsetX;
			this.torsoOffsetY = torsoOffsetY;
			this.torsoOffsetZ = torsoOffsetZ;
			this.colorArgb = colorArgb;
		}
	}

	private static final class BodyParticle {
		double prevX;
		double prevY;
		double prevZ;
		double x;
		double y;
		double z;
		float vx;
		float vy;
		float vz;
		float ax;
		float ay;
		float az;
		final Quaternionf prevRotation;
		final Quaternionf rotation;
		final float clearanceM;
		boolean resting;

		BodyParticle(
			double x, double y, double z,
			float vx, float vy, float vz,
			float ax, float ay, float az,
			float clearanceM
		) {
			this.x = Double.isFinite(x) ? x : 0.0;
			this.y = Double.isFinite(y) ? y : 0.0;
			this.z = Double.isFinite(z) ? z : 0.0;
			this.prevX = this.x;
			this.prevY = this.y;
			this.prevZ = this.z;
			this.vx = finiteOrZero(vx);
			this.vy = finiteOrZero(vy);
			this.vz = finiteOrZero(vz);
			this.ax = finiteOrZero(ax);
			this.ay = finiteOrZero(ay);
			this.az = finiteOrZero(az);
			this.clearanceM = clearanceM;
			this.rotation = new Quaternionf();
			this.prevRotation = new Quaternionf();
		}

		void step(float dt, SolidBlockQuery world) {
			this.prevX = this.x;
			this.prevY = this.y;
			this.prevZ = this.z;
			this.prevRotation.set(this.rotation);
			if (resting) {
				if (world.surfaceHeightBelow(x, y + 0.15, z, Math.max(0.35, clearanceM + 0.25)).isEmpty()) {
					resting = false;
				} else {
					return;
				}
			}

			vy -= GRAVITY_MPS2 * dt;
			float drag = Math.clamp(1.0f - AIR_DRAG_PER_S * dt, 0.0f, 1.0f);
			vx *= drag;
			vy *= drag;
			vz *= drag;
			x += (double) vx * (double) dt;
			y += (double) vy * (double) dt;
			z += (double) vz * (double) dt;
			integrateRotation(rotation, ax, ay, az, dt);

			double queryStart = Math.max(prevY, y) + 0.5;
			double queryDrop = Math.abs(prevY - y) + 1.8;
			OptionalDouble groundY = world.surfaceHeightBelow(x, queryStart, z, queryDrop);
			if (groundY.isPresent()) {
				double gy = groundY.getAsDouble();
				double minY = gy + clearanceM;
				if (y <= minY) {
					y = minY;
					if (vy < 0.0f) {
						if (Math.abs(vy) < BOUNCE_MIN_VEL_MPS) {
							vy = 0.0f;
						} else {
							vy = -vy * BOUNCE_RESTITUTION;
						}
					}
					float friction = Math.clamp(1.0f - GROUND_FRICTION_PER_S * dt, 0.0f, 1.0f);
					vx *= friction;
					vz *= friction;
					float angDamp = Math.clamp(1.0f - ANGULAR_DAMPING_PER_S * dt, 0.0f, 1.0f);
					ax *= angDamp;
					ay *= angDamp;
					az *= angDamp;

					float linSq = vx * vx + vy * vy + vz * vz;
					float angSq = ax * ax + ay * ay + az * az;
					if (vy == 0.0f && linSq < 0.02f && angSq < 0.08f) {
						vx = 0.0f;
						vy = 0.0f;
						vz = 0.0f;
						ax = 0.0f;
						ay = 0.0f;
						az = 0.0f;
						resting = true;
					}
				}
			}

			int bx = (int) Math.floor(x);
			int by = (int) Math.floor(y + 0.1);
			int bz = (int) Math.floor(z);
			boolean aboveGround = groundY.isEmpty() || (double) by >= groundY.getAsDouble();
			if (aboveGround && world.isSolid(bx, by, bz)) {
				vx *= -WALL_BOUNCE_RESTITUTION;
				vz *= -WALL_BOUNCE_RESTITUTION;
				x = prevX + (double) vx * (double) dt;
				z = prevZ + (double) vz * (double) dt;
			}
		}
	}

	public static final class LimbPart {
		private final LimbKind kind;
		private final boolean detached;
		private final BodyParticle body;

		LimbPart(LimbKind kind, boolean detached, BodyParticle body) {
			this.kind = kind;
			this.detached = detached;
			this.body = body;
		}

		public LimbKind kind() {
			return kind;
		}

		public boolean detached() {
			return detached;
		}

		public boolean resting() {
			return body.resting;
		}

		public double prevX() {
			return body.prevX;
		}

		public double prevY() {
			return body.prevY;
		}

		public double prevZ() {
			return body.prevZ;
		}

		public double x() {
			return body.x;
		}

		public double y() {
			return body.y;
		}

		public double z() {
			return body.z;
		}

		public float vx() {
			return body.vx;
		}

		public float vy() {
			return body.vy;
		}

		public float vz() {
			return body.vz;
		}

		public Quaternionf prevRotation() {
			return new Quaternionf(body.prevRotation);
		}

		public Quaternionf rotation() {
			return new Quaternionf(body.rotation);
		}

		public float sizeX() {
			return kind.sizeX;
		}

		public float sizeY() {
			return kind.sizeY;
		}

		public float sizeZ() {
			return kind.sizeZ;
		}

		public int colorArgb() {
			return kind.colorArgb;
		}
	}

	public static final class GibCube {
		private final BodyParticle body;
		private final float sizeM;
		private final int colorArgb;

		GibCube(BodyParticle body, float sizeM, int colorArgb) {
			this.body = body;
			this.sizeM = sizeM;
			this.colorArgb = colorArgb;
		}

		public double prevX() {
			return body.prevX;
		}

		public double prevY() {
			return body.prevY;
		}

		public double prevZ() {
			return body.prevZ;
		}

		public double x() {
			return body.x;
		}

		public double y() {
			return body.y;
		}

		public double z() {
			return body.z;
		}

		public Quaternionf prevRotation() {
			return new Quaternionf(body.prevRotation);
		}

		public Quaternionf rotation() {
			return new Quaternionf(body.rotation);
		}

		public float sizeM() {
			return sizeM;
		}

		public int colorArgb() {
			return colorArgb;
		}
	}

	public static final class RagdollInstance {
		private final int entityId;
		private final DismembermentKind dismemberment;
		private final BodyParticle coreBody;
		private final List<LimbPart> limbs;
		private final List<GibCube> gibs;
		private float ageSeconds;

		RagdollInstance(
			int entityId,
			DismembermentKind dismemberment,
			BodyParticle coreBody,
			List<LimbPart> limbs,
			List<GibCube> gibs
		) {
			this.entityId = entityId;
			this.dismemberment = dismemberment;
			this.coreBody = coreBody;
			this.limbs = List.copyOf(limbs);
			this.gibs = List.copyOf(gibs);
		}

		public int entityId() {
			return entityId;
		}

		public DismembermentKind dismemberment() {
			return dismemberment;
		}

		public float ageSeconds() {
			return ageSeconds;
		}

		public List<LimbPart> limbs() {
			return limbs;
		}

		public List<GibCube> gibs() {
			return gibs;
		}
	}

	private static final int[] GIB_PALETTE = { 0xFF8C0D12, 0xFFB0141A, 0xFF6B080B };
	private final ArrayDeque<RagdollInstance> ragdolls = new ArrayDeque<>(MAX_RAGDOLLS);
	private int spawnCounter;

	public Optional<BlockDecalEntry> spawn(CorpseRagdoll msg) {
		Objects.requireNonNull(msg, "msg");
		while (ragdolls.size() >= MAX_RAGDOLLS) {
			ragdolls.pollFirst();
		}

		int seed = ++spawnCounter;
		double[] feet = msg.pos();
		float[] imp = msg.impulse();
		double torsoX = feet[0];
		double torsoY = feet[1] + 1.125;
		double torsoZ = feet[2];

		List<LimbPart> limbs = new ArrayList<>(6);
		List<GibCube> gibs = new ArrayList<>();
		BodyParticle coreBody = null;

		if (msg.dismemberment() == DismembermentKind.FULL_BLAST_SCATTER) {
			for (int i = 0; i < LimbKind.values().length; i++) {
				LimbKind kind = LimbKind.values()[i];
				double angle = (2.0 * Math.PI * i) / LimbKind.values().length + (seed & 7) * 0.35;
				float speed = 3.2f + (i % 3) * 1.1f;
				float vx = imp[0] + (float) Math.cos(angle) * speed;
				float vy = Math.max(1.5f, imp[1]) + 2.2f + (i % 2) * 0.9f;
				float vz = imp[2] + (float) Math.sin(angle) * speed;
				float ax = ((i * 3 + seed) % 7 - 3) * 2.2f;
				float ay = ((i * 5 + seed) % 7 - 3) * 1.9f;
				float az = ((i * 7 + seed) % 7 - 3) * 2.4f;
				BodyParticle partBody = new BodyParticle(
					torsoX + kind.torsoOffsetX,
					torsoY + kind.torsoOffsetY,
					torsoZ + kind.torsoOffsetZ,
					vx, vy, vz, ax, ay, az,
					Math.min(kind.sizeX, Math.min(kind.sizeY, kind.sizeZ)) * 0.5f
				);
				limbs.add(new LimbPart(kind, true, partBody));
			}
			spawnGibBurst(gibs, torsoX, torsoY, torsoZ, imp, FULL_SCATTER_GIB_COUNT, 4.5f, seed);
		} else {
			LimbKind destroyed = msg.dismemberment() == DismembermentKind.ZONE_DESTROYED
				? mapDestroyedLimb(msg.destroyedZone().orElse(BodyZone.HEAD))
				: null;

			float fallAx = 4.2f + ((seed & 3) - 1) * 0.6f;
			float fallAy = ((seed % 5) - 2) * 0.8f;
			float fallAz = ((seed % 3) - 1) * 1.1f;
			coreBody = new BodyParticle(
				torsoX, torsoY, torsoZ,
				imp[0], imp[1], imp[2],
				fallAx, fallAy, fallAz,
				0.22f
			);
			for (LimbKind kind : LimbKind.values()) {
				if (kind == destroyed) {
					continue;
				}
				BodyParticle limbBody = new BodyParticle(
					torsoX + kind.torsoOffsetX,
					torsoY + kind.torsoOffsetY,
					torsoZ + kind.torsoOffsetZ,
					imp[0], imp[1], imp[2],
					0.0f, 0.0f, 0.0f,
					0.125f
				);
				limbs.add(new LimbPart(kind, false, limbBody));
			}
			if (destroyed != null) {
				spawnGibBurst(
					gibs,
					torsoX + destroyed.torsoOffsetX,
					torsoY + destroyed.torsoOffsetY,
					torsoZ + destroyed.torsoOffsetZ,
					imp,
					ZONE_DESTROYED_GIB_COUNT,
					2.8f,
					seed
				);
			}
		}

		ragdolls.addLast(new RagdollInstance(msg.entityId(), msg.dismemberment(), coreBody, limbs, gibs));

		if (!msg.spawnBloodPool()) {
			return Optional.empty();
		}
		int[] blockPos = {
			(int) Math.floor(feet[0]),
			(int) Math.floor(feet[1]) - 1,
			(int) Math.floor(feet[2])
		};
		return Optional.of(new BlockDecalEntry(blockPos, 1, DecalKind.BLOOD_POOL));
	}

	public void step(float dt, SolidBlockQuery world) {
		Objects.requireNonNull(world, "world");
		if (!Float.isFinite(dt) || dt <= 0.0f || ragdolls.isEmpty()) {
			return;
		}

		Vector3f localOff = new Vector3f();
		Vector3f worldOff = new Vector3f();
		Iterator<RagdollInstance> it = ragdolls.iterator();
		while (it.hasNext()) {
			RagdollInstance r = it.next();
			r.ageSeconds += dt;
			if (r.ageSeconds >= LIFETIME_S) {
				it.remove();
				continue;
			}
			if (r.coreBody != null) {
				r.coreBody.step(dt, world);
				for (LimbPart limb : r.limbs) {
					BodyParticle b = limb.body;
					b.prevX = b.x;
					b.prevY = b.y;
					b.prevZ = b.z;
					b.prevRotation.set(b.rotation);

					localOff.set(limb.kind.torsoOffsetX, limb.kind.torsoOffsetY, limb.kind.torsoOffsetZ);
					r.coreBody.rotation.transform(localOff, worldOff);
					b.x = r.coreBody.x + worldOff.x;
					b.y = r.coreBody.y + worldOff.y;
					b.z = r.coreBody.z + worldOff.z;
					b.vx = r.coreBody.vx;
					b.vy = r.coreBody.vy;
					b.vz = r.coreBody.vz;
					b.rotation.set(r.coreBody.rotation);

					OptionalDouble groundY = world.surfaceHeightBelow(b.x, b.y + 0.5, b.z, 1.5);
					if (groundY.isPresent()) {
						double minY = groundY.getAsDouble() + b.clearanceM;
						if (b.y < minY) {
							b.y = minY;
						}
					}
				}
			} else {
				for (LimbPart limb : r.limbs) {
					limb.body.step(dt, world);
				}
			}
			for (GibCube gib : r.gibs) {
				gib.body.step(dt, world);
			}
		}
	}

	public List<RagdollInstance> active() {
		return List.copyOf(ragdolls);
	}

	/**
	 * Collects solid oriented limb boxes for all active corpse ragdolls so ejected shell casings
	 * physically bounce off corpses as well as ragdoll NPCs and vehicles.
	 */
	public void collectCollisionObbs(List<WorldObb> out) {
		Objects.requireNonNull(out, "out");
		for (RagdollInstance r : ragdolls) {
			for (LimbPart limb : r.limbs) {
				BodyParticle b = limb.body;
				Vector3f ax = b.rotation.transform(new Vector3f(1.0f, 0.0f, 0.0f));
				Vector3f ay = b.rotation.transform(new Vector3f(0.0f, 1.0f, 0.0f));
				Vector3f az = b.rotation.transform(new Vector3f(0.0f, 0.0f, 1.0f));
				out.add(new WorldObb(
					b.x, b.y, b.z,
					ax, ay, az,
					limb.kind.sizeX * 0.5f,
					limb.kind.sizeY * 0.5f,
					limb.kind.sizeZ * 0.5f
				));
			}
		}
	}

	public void clear() {
		ragdolls.clear();
	}

	private static void spawnGibBurst(
		List<GibCube> out,
		double ox, double oy, double oz,
		float[] baseImpulse,
		int count,
		float burstSpeed,
		int seed
	) {
		for (int i = 0; i < count; i++) {
			double theta = (2.0 * Math.PI * i) / count + seed * 0.41;
			double elev = ((i % 3) - 0.5) * 0.65;
			float speed = burstSpeed * (0.65f + (i % 4) * 0.22f);
			float vx = baseImpulse[0] + (float) (Math.cos(theta) * Math.cos(elev)) * speed;
			float vy = Math.max(1.2f, baseImpulse[1]) + (float) Math.abs(Math.sin(elev)) * speed + 1.2f;
			float vz = baseImpulse[2] + (float) (Math.sin(theta) * Math.cos(elev)) * speed;
			float ax = ((i * 5 + seed) % 9 - 4) * 2.5f;
			float ay = ((i * 7 + seed) % 9 - 4) * 2.5f;
			float az = ((i * 3 + seed) % 9 - 4) * 2.5f;
			float sizeM = (i % 3 == 0) ? 0.14f : 0.11f;
			BodyParticle p = new BodyParticle(ox, oy, oz, vx, vy, vz, ax, ay, az, sizeM * 0.5f);
			out.add(new GibCube(p, sizeM, GIB_PALETTE[i % GIB_PALETTE.length]));
		}
	}

	private static LimbKind mapDestroyedLimb(BodyZone zone) {
		return switch (zone) {
			case HEAD -> LimbKind.HEAD;
			case THORAX, STOMACH -> LimbKind.TORSO;
			case LEFT_ARM -> LimbKind.LEFT_ARM;
			case RIGHT_ARM -> LimbKind.RIGHT_ARM;
			case LEFT_LEG -> LimbKind.LEFT_LEG;
			case RIGHT_LEG -> LimbKind.RIGHT_LEG;
		};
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

	private static float finiteOrZero(float v) {
		return Float.isFinite(v) ? v : 0.0f;
	}
}
