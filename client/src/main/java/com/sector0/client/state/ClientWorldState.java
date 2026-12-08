package com.sector0.client.state;

import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.protocol.Sector0Limits;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.state.DetachedTurretSim.HullObstacleObb;
import com.sector0.client.weapon.WeaponClientState;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import com.sector0.client.protocol.Sector0Messages.BackblastEvent;
import com.sector0.client.protocol.Sector0Messages.BlastWaveEvent;
import com.sector0.client.protocol.Sector0Messages.BlockDecalBatch;
import com.sector0.client.protocol.Sector0Messages.BlockDecalEntry;
import com.sector0.client.protocol.Sector0Messages.CorpsePostMortemUpdate;
import com.sector0.client.protocol.Sector0Messages.CorpseRagdoll;
import com.sector0.client.protocol.Sector0Messages.EwJammerRadioSync;
import com.sector0.client.protocol.Sector0Messages.IndirectSolution;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MagPackSessionSync;
import com.sector0.client.protocol.Sector0Messages.MapTileChunk;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.MedicalInspectSnapshot;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionAck;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.protocol.Sector0Messages.PeerMedicalVisualSync;
import com.sector0.client.protocol.Sector0Messages.PlayerStanceSync;
import com.sector0.client.protocol.Sector0Messages.PlayerWeaponVisualSync;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.protocol.Sector0Messages.ProjectileUpdateBatch;
import com.sector0.client.protocol.Sector0Messages.ProjectileUpdateEntry;
import com.sector0.client.protocol.Sector0Messages.RadioScanResult;
import com.sector0.client.protocol.Sector0Messages.RadioSpectrumSnapshot;
import com.sector0.client.protocol.Sector0Messages.RadioStateSync;
import com.sector0.client.protocol.Sector0Messages.RadioUdpSession;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcBatch;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcDespawn;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcEntry;
import com.sector0.client.protocol.Sector0Messages.SeatOccupancy;
import com.sector0.client.protocol.Sector0Messages.SeatOccupantEntry;
import com.sector0.client.protocol.Sector0Messages.ServerMessage;
import com.sector0.client.protocol.Sector0Messages.SmokeCloud;
import com.sector0.client.protocol.Sector0Messages.SpotFeedback;
import com.sector0.client.protocol.Sector0Messages.TacticalMapSnapshot;
import com.sector0.client.protocol.Sector0Messages.TurretDetach;
import com.sector0.client.protocol.Sector0Messages.VehicleCue;
import com.sector0.client.protocol.Sector0Messages.VehicleDespawn;
import com.sector0.client.protocol.Sector0Messages.VehicleHitDecal;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.protocol.Sector0Messages.WeaponBulletBounce;
import com.sector0.client.protocol.Sector0Messages.WeaponBulletImpact;
import com.sector0.client.protocol.Sector0Messages.WeaponHitFeedback;
import com.sector0.client.protocol.Sector0Messages.WeaponShotBroadcast;
import com.sector0.client.protocol.Sector0Messages.WeaponStateSync;
import com.sector0.client.protocol.Sector0Messages.XRayHit;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.Set;
import java.util.function.Consumer;

/**
 * Authoritative client-side presentation mirror populated from {@code sector0:v1} server messages.
 */
public final class ClientWorldState {
	public static final int MAX_DECALS = 4096;
	public static final float XRAY_DISPLAY_DURATION_S = 5.5f;

	private static final float GRAVITY_MPS2 = 9.81f;
	private static final float SMOKE_DRAG_PER_S = 1.2f;
	private static final float PROJECTILE_MAX_AGE_S = 10.0f;
	private static final float LONG_FLIGHT_PROJECTILE_MAX_AGE_S = 65.0f;
	private static final int MAX_PROJECTILES = 512;
	private static final int MAX_WEAPON_BULLETS = 256;
	private static final int MAX_SMOKE_CLOUDS = 256;
	private static final int MAX_PENDING_EVENTS = 512;

	public static final class ActiveWeaponBullet {
		public static final float TRACER_IGNITION_DIST_M = 12.0f;
		private static final float MAX_FLIGHT_S = 2.4f;
		private static final float BALLISTIC_DRAG_PER_M = 0.00145f;

		private final int bulletId;
		private final int shooterEntityId;
		private final int weaponKind;
		private final int ammoId;
		private final float caliberMm;
		private final boolean tracer;
		private final int tracerRgb;
		private final double originX;
		private final double originY;
		private final double originZ;
		private double prevX;
		private double prevY;
		private double prevZ;
		private double x;
		private double y;
		private double z;
		private float vx;
		private float vy;
		private float vz;
		private double traveledM;
		private float ageS;
		private boolean bounced;
		private double bounceKinkX;
		private double bounceKinkY;
		private double bounceKinkZ;
		private float bounceKinkAgeS;
		private float preBounceDirX;
		private float preBounceDirY;
		private float preBounceDirZ;

		ActiveWeaponBullet(int bulletId, WeaponShotBroadcast shot) {
			this.bulletId = bulletId;
			this.shooterEntityId = shot.shooterEntityId();
			this.weaponKind = shot.weaponKind();
			this.ammoId = shot.ammoId();
			this.caliberMm = (ammoId >= 5 && ammoId <= 7) ? 5.56f : 5.45f;
			this.tracer = (ammoId == 3 || ammoId == 7);
			this.tracerRgb = ammoId == 3 ? 0x42FF68 : (ammoId == 7 ? 0xFF4828 : 0xDDE6EE);
			double[] orig = shot.muzzleWorld();
			float[] vel = shot.velocity();
			this.originX = orig[0];
			this.originY = orig[1];
			this.originZ = orig[2];
			this.prevX = originX;
			this.prevY = originY;
			this.prevZ = originZ;
			this.x = originX;
			this.y = originY;
			this.z = originZ;
			this.vx = Float.isFinite(vel[0]) ? vel[0] : 0.0f;
			this.vy = Float.isFinite(vel[1]) ? vel[1] : 0.0f;
			this.vz = Float.isFinite(vel[2]) ? vel[2] : 0.0f;
		}

		void step(float dtS) {
			this.prevX = this.x;
			this.prevY = this.y;
			this.prevZ = this.z;
			float speed = speedMps();
			float dragScale = Math.clamp(1.0f - BALLISTIC_DRAG_PER_M * speed * dtS, 0.35f, 1.0f);
			this.vx *= dragScale;
			this.vy = this.vy * dragScale - GRAVITY_MPS2 * dtS;
			this.vz *= dragScale;
			double dx = (double) this.vx * dtS;
			double dy = (double) this.vy * dtS;
			double dz = (double) this.vz * dtS;
			this.x += dx;
			this.y += dy;
			this.z += dz;
			this.traveledM += Math.sqrt(dx * dx + dy * dy + dz * dz);
			this.ageS += dtS;
			if (this.bounced) {
				this.bounceKinkAgeS += dtS;
			}
		}

		void applyBounce(WeaponBulletBounce bounce) {
			float sp = speedMps();
			if (sp > 1e-3f) {
				this.preBounceDirX = vx / sp;
				this.preBounceDirY = vy / sp;
				this.preBounceDirZ = vz / sp;
			}
			double[] p = bounce.pos();
			float[] nv = bounce.newVel();
			this.bounceKinkX = p[0];
			this.bounceKinkY = p[1];
			this.bounceKinkZ = p[2];
			this.bounceKinkAgeS = 0.0f;
			this.bounced = true;
			this.prevX = p[0];
			this.prevY = p[1];
			this.prevZ = p[2];
			this.x = p[0];
			this.y = p[1];
			this.z = p[2];
			this.vx = Float.isFinite(nv[0]) ? nv[0] : vx;
			this.vy = Float.isFinite(nv[1]) ? nv[1] : vy;
			this.vz = Float.isFinite(nv[2]) ? nv[2] : vz;
		}

		public int bulletId() { return bulletId; }
		public int shooterEntityId() { return shooterEntityId; }
		public int weaponKind() { return weaponKind; }
		public int ammoId() { return ammoId; }
		public float caliberMm() { return caliberMm; }
		public boolean isTracer() { return tracer; }
		public int tracerRgb() { return tracerRgb; }
		public boolean isTracerIgnited() { return tracer && traveledM >= TRACER_IGNITION_DIST_M; }
		public double originX() { return originX; }
		public double originY() { return originY; }
		public double originZ() { return originZ; }
		public double prevX() { return prevX; }
		public double prevY() { return prevY; }
		public double prevZ() { return prevZ; }
		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public float vx() { return vx; }
		public float vy() { return vy; }
		public float vz() { return vz; }
		public float speedMps() { return (float) Math.sqrt(vx * vx + vy * vy + vz * vz); }
		public double traveledM() { return traveledM; }
		public float ageS() { return ageS; }
		public float maxFlightS() { return MAX_FLIGHT_S; }
		public boolean hasBounced() { return bounced; }
		public double bounceKinkX() { return bounceKinkX; }
		public double bounceKinkY() { return bounceKinkY; }
		public double bounceKinkZ() { return bounceKinkZ; }
		public float bounceKinkAgeS() { return bounceKinkAgeS; }
		public float preBounceDirX() { return preBounceDirX; }
		public float preBounceDirY() { return preBounceDirY; }
		public float preBounceDirZ() { return preBounceDirZ; }
	}

	public record SeatBinding(int vehicleId, String seatId) {
		public SeatBinding {
			Objects.requireNonNull(seatId, "seatId");
		}
	}

	public static final class ActiveXRayHit {
		private final XRayHit hit;
		private final long receivedAtMs;
		private float ageSeconds;

		ActiveXRayHit(XRayHit hit, long receivedAtMs) {
			this.hit = hit;
			this.receivedAtMs = receivedAtMs;
		}

		public XRayHit hit() {
			return hit;
		}

		public long receivedAtMs() {
			return receivedAtMs;
		}

		public float ageSeconds() {
			return ageSeconds;
		}

		public float remainingSeconds() {
			return Math.max(0.0f, XRAY_DISPLAY_DURATION_S - ageSeconds);
		}
	}

	public static final class ActiveProjectile {
		private final int projectileId;
		private final int ownerVehicleId;
		private final String shellId;
		private final float caliberMm;
		private final double originX;
		private final double originY;
		private final double originZ;
		private final long spawnTimeNs;
		private final float dragCoeff;
		private final float motorBurnS;
		private final float motorAccelMps2;
		private final int guidanceMode;
		private final String projectileModelId;
		private final float renderScale;
		private final float maxFlightTimeS;
		private int flightPhase;
		private double prevX;
		private double prevY;
		private double prevZ;
		private double x;
		private double y;
		private double z;
		private float vx;
		private float vy;
		private float vz;
		private float ageSeconds;

		ActiveProjectile(ProjectileSpawn spawn, long spawnTimeNs) {
			this.projectileId = spawn.projectileId();
			this.ownerVehicleId = spawn.ownerVehicleId();
			this.shellId = spawn.shellId();
			this.caliberMm = spawn.caliberMm();
			double[] origin = spawn.origin();
			float[] vel = spawn.velocity();
			this.originX = origin[0];
			this.originY = origin[1];
			this.originZ = origin[2];
			this.spawnTimeNs = spawnTimeNs;
			this.dragCoeff = spawn.dragCoeff();
			this.motorBurnS = spawn.motorBurnS();
			this.motorAccelMps2 = spawn.motorAccelMps2();
			this.guidanceMode = spawn.guidanceMode();
			this.projectileModelId = spawn.projectileModelId();
			this.renderScale = spawn.renderScale();
			this.maxFlightTimeS = (this.motorBurnS > 0.0f || this.guidanceMode != 0 || this.caliberMm >= 120.0f)
				? LONG_FLIGHT_PROJECTILE_MAX_AGE_S
				: PROJECTILE_MAX_AGE_S;
			this.prevX = origin[0];
			this.prevY = origin[1];
			this.prevZ = origin[2];
			this.x = origin[0];
			this.y = origin[1];
			this.z = origin[2];
			this.vx = vel[0];
			this.vy = vel[1];
			this.vz = vel[2];
		}

		void applyUpdate(ProjectileUpdateEntry update) {
			double[] pos = update.pos();
			float[] vel = update.vel();
			prevX = x;
			prevY = y;
			prevZ = z;
			x = pos[0];
			y = pos[1];
			z = pos[2];
			vx = vel[0];
			vy = vel[1];
			vz = vel[2];
			flightPhase = update.flightPhase();
		}

		void step(float dt) {
			prevX = x;
			prevY = y;
			prevZ = z;
			float prevAge = ageSeconds;
			float prevVx = vx;
			float prevVy = vy;
			float prevVz = vz;
			float speed = (float) Math.sqrt(prevVx * prevVx + prevVy * prevVy + prevVz * prevVz);
			float nextVx = prevVx;
			float nextVy = prevVy;
			float nextVz = prevVz;
			// Match server step_guided_projectile: longitudinal rocket thrust along live velocity vector during motor burn.
			if (Float.isFinite(motorBurnS) && prevAge < motorBurnS
				&& Float.isFinite(motorAccelMps2) && motorAccelMps2 > 0.0f
				&& speed > 1e-3f) {
				float burnDt = Math.min(dt, motorBurnS - prevAge);
				if (burnDt > 0.0f) {
					float dv = motorAccelMps2 * burnDt;
					float invSpd = 1.0f / speed;
					nextVx += prevVx * invSpd * dv;
					nextVy += prevVy * invSpd * dv;
					nextVz += prevVz * invSpd * dv;
				}
			}
			if (speed > 1e-3f && Float.isFinite(dragCoeff) && dragCoeff > 0.0f) {
				float dragFactor = 1.0f / (1.0f + dragCoeff * speed * dt);
				nextVx *= dragFactor;
				nextVy *= dragFactor;
				nextVz *= dragFactor;
			}
			nextVy -= GRAVITY_MPS2 * dt;
			x += (prevVx + nextVx) * 0.5 * (double) dt;
			y += (prevVy + nextVy) * 0.5 * (double) dt;
			z += (prevVz + nextVz) * 0.5 * (double) dt;
			vx = nextVx;
			vy = nextVy;
			vz = nextVz;
			ageSeconds = prevAge + dt;
		}

		public int projectileId() {
			return projectileId;
		}

		public int ownerVehicleId() {
			return ownerVehicleId;
		}

		public String shellId() {
			return shellId;
		}

		public float caliberMm() {
			return caliberMm;
		}

		public double originX() {
			return originX;
		}

		public double originY() {
			return originY;
		}

		public double originZ() {
			return originZ;
		}

		public long spawnTimeNs() {
			return spawnTimeNs;
		}

		public float dragCoeff() {
			return dragCoeff;
		}

		public float motorBurnS() {
			return motorBurnS;
		}

		public float motorAccelMps2() {
			return motorAccelMps2;
		}

		public int guidanceMode() {
			return guidanceMode;
		}

		public String projectileModelId() {
			return projectileModelId;
		}

		public float renderScale() {
			return renderScale;
		}

		public float maxFlightTimeS() {
			return maxFlightTimeS;
		}

		public int flightPhase() {
			return flightPhase;
		}

		public boolean isMotorBurning() {
			return motorBurnS > 0.0f && ageSeconds <= motorBurnS;
		}

		public double distanceTraveledM() {
			double dx = x - originX;
			double dy = y - originY;
			double dz = z - originZ;
			return Math.sqrt(dx * dx + dy * dy + dz * dz);
		}

		public double prevX() {
			return prevX;
		}

		public double prevY() {
			return prevY;
		}

		public double prevZ() {
			return prevZ;
		}

		public double x() {
			return x;
		}

		public double y() {
			return y;
		}

		public double z() {
			return z;
		}

		public double[] pos() {
			return new double[] {x, y, z};
		}

		public float[] velocity() {
			return new float[] {vx, vy, vz};
		}

		public float ageSeconds() {
			return ageSeconds;
		}
	}

	public static final class ActiveSmokeCloud {
		private final int cloudId;
		private final int vehicleId;
		private final float radiusM;
		private final float durationS;
		private final boolean blocksThermal;
		private double x;
		private double y;
		private double z;
		private float vx;
		private float vy;
		private float vz;
		private float remainingS;

		ActiveSmokeCloud(SmokeCloud msg) {
			this.cloudId = msg.cloudId();
			this.vehicleId = msg.vehicleId();
			this.radiusM = msg.radiusM();
			this.durationS = msg.durationS();
			this.blocksThermal = msg.blocksThermal();
			double[] center = msg.center();
			float[] vel = msg.velocity();
			this.x = center[0];
			this.y = center[1];
			this.z = center[2];
			this.vx = vel[0];
			this.vy = vel[1];
			this.vz = vel[2];
			this.remainingS = msg.durationS();
		}

		void step(float dt) {
			x += vx * (double) dt;
			y += vy * (double) dt;
			z += vz * (double) dt;
			float drag = Math.clamp(1.0f - SMOKE_DRAG_PER_S * dt, 0.0f, 1.0f);
			vx *= drag;
			vy *= drag;
			vz *= drag;
			remainingS -= dt;
		}

		public int cloudId() {
			return cloudId;
		}

		public int vehicleId() {
			return vehicleId;
		}

		public float radiusM() {
			return radiusM;
		}

		public float durationS() {
			return durationS;
		}

		public boolean blocksThermal() {
			return blocksThermal;
		}

		public float remainingS() {
			return remainingS;
		}

		public float ageSeconds() {
			return Math.max(0.0f, durationS - remainingS);
		}

		public double[] center() {
			return new double[] {x, y, z};
		}

		public float[] velocity() {
			return new float[] {vx, vy, vz};
		}
	}

	public static final class RagdollNpcClientState {
		private final int npcId;
		private RagdollNpcEntry prevEntry;
		private RagdollNpcEntry currEntry;
		private long prevTimeMs;
		private long currTimeMs;
		private long prevTimeNs;
		private long currTimeNs;

		RagdollNpcClientState(RagdollNpcEntry initial, long nowMs, long nowNs) {
			this.npcId = initial.npcId();
			this.prevEntry = initial;
			this.currEntry = initial;
			this.prevTimeMs = nowMs;
			this.currTimeMs = nowMs;
			this.prevTimeNs = nowNs;
			this.currTimeNs = nowNs;
		}

		void apply(RagdollNpcEntry next, long nowMs, long nowNs) {
			this.prevEntry = this.currEntry;
			this.currEntry = next;
			this.prevTimeMs = this.currTimeMs;
			this.currTimeMs = nowMs;
			this.prevTimeNs = this.currTimeNs;
			this.currTimeNs = nowNs;
		}

		public int npcId() { return npcId; }
		public RagdollNpcEntry prevEntry() { return prevEntry; }
		public RagdollNpcEntry currEntry() { return currEntry; }
		public long prevTimeMs() { return prevTimeMs; }
		public long currTimeMs() { return currTimeMs; }
		public long prevTimeNs() { return prevTimeNs; }
		public long currTimeNs() { return currTimeNs; }
		public double[] pos() { return currEntry.pos(); }
		public float[] vel() { return currEntry.vel(); }
		public float yawRad() { return currEntry.yawRad(); }
		public NpcPosture posture() { return currEntry.posture(); }
		public float leanDirRad() { return currEntry.leanDirRad(); }
		public float animProgress() { return currEntry.animProgress(); }
		public int destroyedZonesMask() { return currEntry.destroyedZonesMask(); }
		public float[] impulse() { return currEntry.impulse(); }
		public int eventSeq() { return currEntry.eventSeq(); }
	}

	private final Map<Integer, VehicleClientEntity> vehicles = new LinkedHashMap<>();
	private final Map<Integer, RagdollNpcClientState> ragdollNpcs = new LinkedHashMap<>();
	private final Map<Integer, Map<String, Integer>> seatOccupantsByVehicle = new LinkedHashMap<>();
	private final Map<Integer, ActiveProjectile> projectiles = new LinkedHashMap<>();
	private final Map<Integer, ActiveSmokeCloud> smokeClouds = new LinkedHashMap<>();
	private final ArrayDeque<BlockDecalEntry> decals = new ArrayDeque<>();
	private final Map<Integer, MedicalState> medicalByEntity = new HashMap<>();
	private MedicalDetailedState latestDetailedMedical;
	private final Map<Integer, PeerMedicalVisualSync> peerMedicalVisuals = new HashMap<>();
	private MedicalInspectSnapshot latestInspectSnapshot;
	private final ArrayDeque<MedicalSessionAck> pendingSessionAcks = new ArrayDeque<>();
	private final ArrayDeque<CorpsePostMortemUpdate> pendingCorpseUpdates = new ArrayDeque<>();
	private final Set<Integer> deadEntitiesWithCorpse = new HashSet<>();
	private final ArrayDeque<CorpseRagdoll> pendingRagdolls = new ArrayDeque<>();
	private final ArrayDeque<ProjectileSpawn> pendingShotEvents = new ArrayDeque<>();
	private final ArrayDeque<ProjectileImpact> pendingImpactEvents = new ArrayDeque<>();
	private final ArrayDeque<WeaponShotBroadcast> pendingWeaponShots = new ArrayDeque<>();
	private final ArrayDeque<WeaponBulletImpact> pendingWeaponImpacts = new ArrayDeque<>();
	private final ArrayDeque<WeaponBulletBounce> pendingWeaponBounces = new ArrayDeque<>();
	private final Map<Integer, ActiveWeaponBullet> activeWeaponBullets = new LinkedHashMap<>();
	private int nextWeaponBulletId;
	private final ArrayDeque<VehicleCue> pendingCueEvents = new ArrayDeque<>();
	private final ArrayDeque<BackblastEvent> pendingBackblastEvents = new ArrayDeque<>();
	private final ArrayDeque<MapTileChunk> pendingMapTileChunks = new ArrayDeque<>();
	private final List<Runnable> clearListeners = new ArrayList<>();
	private final List<Consumer<ServerMessage>> applyListeners = new ArrayList<>();
	private final WeaponClientState weaponState = new WeaponClientState();

	private int localPlayerEntityId = Integer.MIN_VALUE;
	private SeatBinding localSeat;
	private ActiveXRayHit activeXRay;
	private IndirectSolution latestIndirectSolution;
	private TacticalMapSnapshot latestTacticalMapSnapshot;
	private SpotFeedback latestSpotFeedback;

	public void setLocalPlayerEntityId(int localPlayerEntityId) {
		this.localPlayerEntityId = localPlayerEntityId;
		if (localPlayerEntityId != Integer.MIN_VALUE && localSeat == null) {
			for (Map.Entry<Integer, Map<String, Integer>> vehEntry : seatOccupantsByVehicle.entrySet()) {
				for (Map.Entry<String, Integer> seatEntry : vehEntry.getValue().entrySet()) {
					if (seatEntry.getValue() == localPlayerEntityId) {
						this.localSeat = new SeatBinding(vehEntry.getKey(), seatEntry.getKey());
						return;
					}
				}
			}
		}
	}

	public int localPlayerEntityId() {
		return localPlayerEntityId;
	}

	public void apply(ServerMessage msg, long nowMs) {
		apply(msg, nowMs, nowMs * 1_000_000L);
	}

	public void apply(ServerMessage msg, long nowMs, long nowNs) {
		Objects.requireNonNull(msg, "msg");
		switch (msg) {
			case VehicleSpawn m -> vehicles.put(m.vehicleId(), new VehicleClientEntity(m, nowMs, nowNs));
			case VehicleDespawn m -> {
				vehicles.remove(m.vehicleId());
				seatOccupantsByVehicle.remove(m.vehicleId());
				if (localSeat != null && localSeat.vehicleId() == m.vehicleId()) {
					localSeat = null;
				}
			}
			case VehicleState m -> {
				VehicleClientEntity entity = vehicles.get(m.vehicleId());
				if (entity != null) {
					entity.applyState(m, nowMs, nowNs);
				}
			}
			case ProjectileSpawn m -> {
				putBounded(projectiles, m.projectileId(), new ActiveProjectile(m, nowNs), MAX_PROJECTILES);
				pushBounded(pendingShotEvents, m, MAX_PENDING_EVENTS);
				VehicleClientEntity owner = vehicles.get(m.ownerVehicleId());
				if (owner != null) {
					owner.triggerCannonRecoil(m.caliberMm(), nowNs);
				}
			}
			case ProjectileImpact m -> {
				projectiles.remove(m.projectileId());
				pushBounded(pendingImpactEvents, m, MAX_PENDING_EVENTS);
			}
			case XRayHit m -> {
				VehicleClientEntity target = vehicles.get(m.targetVehicleId());
				// Suppress X-ray popups for subsequent hits on an already knocked-out wreck.
				if (target == null || !target.isKnockedOut()) {
					activeXRay = new ActiveXRayHit(m, nowMs);
				}
			}
			case TurretDetach m -> {
				VehicleClientEntity entity = vehicles.get(m.vehicleId());
				if (entity != null) {
					entity.applyTurretDetach(m);
				}
			}
			case SmokeCloud m -> {
				if (m.durationS() > 0.0f) {
					putBounded(smokeClouds, m.cloudId(), new ActiveSmokeCloud(m), MAX_SMOKE_CLOUDS);
				}
			}
			case BlockDecalBatch m -> {
				for (BlockDecalEntry entry : m.decals()) {
					pushBounded(decals, entry, MAX_DECALS);
				}
			}
			case MedicalState m -> {
				medicalByEntity.put(m.entityId(), m);
				if (m.lifeState() == LifeStateKind.DEAD) {
					deadEntitiesWithCorpse.add(m.entityId());
				} else {
					deadEntitiesWithCorpse.remove(m.entityId());
				}
			}
			case CorpseRagdoll m -> {
				deadEntitiesWithCorpse.add(m.entityId());
				pushBounded(pendingRagdolls, m, MAX_PENDING_EVENTS);
			}
			case SeatOccupancy m -> applySeatOccupancy(m);
			case RagdollNpcBatch m -> {
				for (RagdollNpcEntry entry : m.npcs()) {
					RagdollNpcClientState existing = ragdollNpcs.get(entry.npcId());
					if (existing != null) {
						existing.apply(entry, nowMs, nowNs);
					} else {
						putBounded(
							ragdollNpcs,
							entry.npcId(),
							new RagdollNpcClientState(entry, nowMs, nowNs),
							Sector0Limits.MAX_RAGDOLL_NPCS
						);
					}
				}
			}
			case RagdollNpcDespawn m -> ragdollNpcs.remove(m.npcId());
			case VehicleHitDecal m -> {
				VehicleClientEntity entity = vehicles.get(m.vehicleId());
				if (entity != null) {
					entity.addHitDecal(m, nowNs);
				}
			}
			case VehicleCue m -> {
				pushBounded(pendingCueEvents, m, MAX_PENDING_EVENTS);
				VehicleClientEntity entity = vehicles.get(m.vehicleId());
				if (entity != null) {
					switch (m.kind()) {
						case BARREL_BLOCK_THUD -> entity.triggerBarrelThud(m.intensity());
						case CONCUSSION_NON_PEN -> entity.triggerConcussion(m.intensity());
						default -> {
						}
					}
				}
			}
			case IndirectSolution m -> latestIndirectSolution = m;
			case TacticalMapSnapshot m -> latestTacticalMapSnapshot = m;
			case ProjectileUpdateBatch m -> {
				for (ProjectileUpdateEntry update : m.updates()) {
					ActiveProjectile proj = projectiles.get(update.projectileId());
					if (proj != null) {
						proj.applyUpdate(update);
					}
				}
			}
			case BackblastEvent m -> pushBounded(pendingBackblastEvents, m, MAX_PENDING_EVENTS);
			case SpotFeedback m -> latestSpotFeedback = m;
			case MapTileChunk m -> pushBounded(pendingMapTileChunks, m, MAX_PENDING_EVENTS);
			case BlastWaveEvent ignored -> {
			}
			case RadioUdpSession ignored -> {
			}
			case RadioStateSync ignored -> {
			}
			case RadioSpectrumSnapshot ignored -> {
			}
			case RadioScanResult ignored -> {
			}
			case EwJammerRadioSync ignored -> {
			}
			case MedicalDetailedState m -> {
				latestDetailedMedical = m;
				if (localPlayerEntityId != Integer.MIN_VALUE) {
					if (m.lifeState() == LifeStateKind.DEAD) {
						deadEntitiesWithCorpse.add(localPlayerEntityId);
					} else {
						deadEntitiesWithCorpse.remove(localPlayerEntityId);
					}
				}
			}
			case MedicalInspectSnapshot m -> latestInspectSnapshot = m;
			case MedicalSessionAck m -> pushBounded(pendingSessionAcks, m, MAX_PENDING_EVENTS);
			case PeerMedicalVisualSync m -> peerMedicalVisuals.put(m.entityId(), m);
			case CorpsePostMortemUpdate m -> pushBounded(pendingCorpseUpdates, m, MAX_PENDING_EVENTS);
			case WeaponStateSync m -> weaponState.onWeaponStateSync(m, nowMs);
			case WeaponShotBroadcast m -> {
				pushBounded(pendingWeaponShots, m, MAX_PENDING_EVENTS);
				int bid = ++nextWeaponBulletId;
				putBounded(activeWeaponBullets, bid, new ActiveWeaponBullet(bid, m), MAX_WEAPON_BULLETS);
			}
			case WeaponBulletImpact m -> {
				pushBounded(pendingWeaponImpacts, m, MAX_PENDING_EVENTS);
				if (!m.penetrated()) {
					removeNearestWeaponBullet(m.pos(), m.ammoId(), 8.0);
				}
			}
			case WeaponBulletBounce m -> {
				pushBounded(pendingWeaponBounces, m, MAX_PENDING_EVENTS);
				applyWeaponBulletBounce(m);
			}
			case MagPackSessionSync m -> weaponState.onMagPackSessionSync(m, nowMs);
			case PlayerStanceSync m -> weaponState.onPlayerStanceSync(m, localPlayerEntityId, nowMs);
			case PlayerWeaponVisualSync m -> weaponState.onPlayerWeaponVisualSync(m, localPlayerEntityId);
			case WeaponHitFeedback m -> weaponState.onWeaponHitFeedback(m, nowMs);
		}
		for (Consumer<ServerMessage> listener : applyListeners) {
			listener.accept(msg);
		}
	}

	private void applySeatOccupancy(SeatOccupancy msg) {
		Map<String, Integer> map = new LinkedHashMap<>();
		String localSeatIdInMsg = null;
		for (SeatOccupantEntry entry : msg.occupants()) {
			map.put(entry.seatId(), entry.playerEntityId());
			if (localPlayerEntityId != Integer.MIN_VALUE && entry.playerEntityId() == localPlayerEntityId) {
				localSeatIdInMsg = entry.seatId();
			}
		}
		if (map.isEmpty()) {
			seatOccupantsByVehicle.remove(msg.vehicleId());
		} else {
			seatOccupantsByVehicle.put(msg.vehicleId(), Collections.unmodifiableMap(map));
		}
		if (localPlayerEntityId != Integer.MIN_VALUE) {
			if (localSeatIdInMsg != null) {
				localSeat = new SeatBinding(msg.vehicleId(), localSeatIdInMsg);
			} else if (localSeat != null && localSeat.vehicleId() == msg.vehicleId()) {
				localSeat = null;
			}
		}
	}

	public Map<String, Integer> seatOccupants(int vehicleId) {
		return seatOccupantsByVehicle.getOrDefault(vehicleId, Map.of());
	}

	public boolean isPlayerSeated(int entityId) {
		if (localPlayerEntityId != Integer.MIN_VALUE && entityId == localPlayerEntityId && localSeat != null) {
			return true;
		}
		for (Map<String, Integer> map : seatOccupantsByVehicle.values()) {
			if (map.containsValue(entityId)) {
				return true;
			}
		}
		return false;
	}

	public void tick(float dtSeconds) {
		tick(dtSeconds, null, null);
	}

	public void tick(float dtSeconds, DetachedTurretSim.SolidBlockQuery solidWorld) {
		tick(dtSeconds, solidWorld, null);
	}

	public void tick(
		float dtSeconds,
		DetachedTurretSim.SolidBlockQuery solidWorld,
		VehicleAssetRegistry assets
	) {
		if (!(dtSeconds > 0.0f && Float.isFinite(dtSeconds))) {
			return;
		}
		List<HullObstacleObb> hullObstacles = List.of();
		if (solidWorld != null) {
			boolean anyDetached = false;
			for (VehicleClientEntity v : vehicles.values()) {
				if (v.detachedTurretSim().isPresent()) {
					anyDetached = true;
					break;
				}
			}
			if (anyDetached) {
				hullObstacles = new ArrayList<>(vehicles.size());
				Vector3f upHalf = new Vector3f();
				for (VehicleClientEntity v : vehicles.values()) {
					VehicleState st = v.currState();
					float hx = 1.80f;
					float hy = 0.75f;
					float hz = 3.94f;
					if (assets != null) {
						try {
							VehicleSpec spec = assets.get(v.specId()).spec();
							float invU = 1.0f / Math.max(spec.unitsPerMeter(), 1.0f);
							float[] he = spec.mobility().hullHalfExtentsU();
							hx = Math.max(0.5f, Math.abs(he[0]) * invU);
							hy = Math.max(0.3f, Math.abs(he[1]) * invU);
							hz = Math.max(1.0f, Math.abs(he[2]) * invU);
						} catch (RuntimeException ignored) {
						}
					}
					Quaternionf rot = InterpolationMath.chassisRotationYXZ(st.yawRad(), st.pitchRad(), st.rollRad());
					rot.transform(upHalf.set(0.0f, hy, 0.0f));
					double[] pos = st.pos();
					hullObstacles.add(new HullObstacleObb(
						pos[0] + upHalf.x, pos[1] + upHalf.y, pos[2] + upHalf.z,
						rot, hx, hy, hz
					));
				}
			}
		}
		final List<HullObstacleObb> obstacles = hullObstacles;
		for (VehicleClientEntity vehicle : vehicles.values()) {
			vehicle.tickEffects(dtSeconds);
			if (solidWorld != null) {
				vehicle.detachedTurretSim().ifPresent(sim -> sim.step(dtSeconds, solidWorld, obstacles));
			}
		}
		Iterator<ActiveProjectile> projIt = projectiles.values().iterator();
		while (projIt.hasNext()) {
			ActiveProjectile p = projIt.next();
			p.step(dtSeconds);
			if (p.ageSeconds() >= p.maxFlightTimeS()) {
				projIt.remove();
			}
		}
		Iterator<ActiveWeaponBullet> bulletIt = activeWeaponBullets.values().iterator();
		while (bulletIt.hasNext()) {
			ActiveWeaponBullet b = bulletIt.next();
			b.step(dtSeconds);
			if (b.ageS() >= b.maxFlightS() || b.speedMps() < 25.0f) {
				bulletIt.remove();
			}
		}
		Iterator<ActiveSmokeCloud> smokeIt = smokeClouds.values().iterator();
		while (smokeIt.hasNext()) {
			ActiveSmokeCloud c = smokeIt.next();
			c.step(dtSeconds);
			if (c.remainingS() <= 0.0f) {
				smokeIt.remove();
			}
		}
		if (activeXRay != null) {
			activeXRay.ageSeconds += dtSeconds;
			if (activeXRay.ageSeconds >= XRAY_DISPLAY_DURATION_S) {
				activeXRay = null;
			}
		}
	}

	public void clear() {
		vehicles.clear();
		ragdollNpcs.clear();
		seatOccupantsByVehicle.clear();
		projectiles.clear();
		smokeClouds.clear();
		decals.clear();
		medicalByEntity.clear();
		latestDetailedMedical = null;
		peerMedicalVisuals.clear();
		latestInspectSnapshot = null;
		pendingSessionAcks.clear();
		pendingCorpseUpdates.clear();
		deadEntitiesWithCorpse.clear();
		pendingRagdolls.clear();
		pendingShotEvents.clear();
		pendingImpactEvents.clear();
		pendingWeaponShots.clear();
		pendingWeaponImpacts.clear();
		pendingWeaponBounces.clear();
		activeWeaponBullets.clear();
		nextWeaponBulletId = 0;
		pendingCueEvents.clear();
		pendingBackblastEvents.clear();
		pendingMapTileChunks.clear();
		localSeat = null;
		activeXRay = null;
		latestIndirectSolution = null;
		latestTacticalMapSnapshot = null;
		latestSpotFeedback = null;
		weaponState.clear();
		for (Runnable listener : clearListeners) {
			listener.run();
		}
	}

	public void addClearListener(Runnable listener) {
		clearListeners.add(Objects.requireNonNull(listener, "listener"));
	}

	public void addApplyListener(Consumer<ServerMessage> listener) {
		applyListeners.add(Objects.requireNonNull(listener, "listener"));
	}

	public Optional<VehicleClientEntity> vehicle(int id) {
		return Optional.ofNullable(vehicles.get(id));
	}

	public Collection<VehicleClientEntity> vehicles() {
		return Collections.unmodifiableCollection(vehicles.values());
	}

	public Optional<RagdollNpcClientState> ragdollNpc(int npcId) {
		return Optional.ofNullable(ragdollNpcs.get(npcId));
	}

	public Collection<RagdollNpcClientState> ragdollNpcs() {
		return Collections.unmodifiableCollection(ragdollNpcs.values());
	}

	public Map<Integer, RagdollNpcClientState> ragdollNpcMap() {
		return Collections.unmodifiableMap(ragdollNpcs);
	}

	public Optional<SeatBinding> localSeat() {
		return Optional.ofNullable(localSeat);
	}

	public void setLocalSeat(int vehicleId, String seatId) {
		this.localSeat = new SeatBinding(vehicleId, seatId);
	}

	public void clearLocalSeat() {
		this.localSeat = null;
	}

	public Optional<MedicalState> localMedical(int localPlayerEntityId) {
		return Optional.ofNullable(medicalByEntity.get(localPlayerEntityId));
	}

	public Optional<MedicalDetailedState> localDetailedMedical() {
		return Optional.ofNullable(latestDetailedMedical);
	}

	public Optional<PeerMedicalVisualSync> peerMedicalVisual(int entityId) {
		return Optional.ofNullable(peerMedicalVisuals.get(entityId));
	}

	public Map<Integer, PeerMedicalVisualSync> peerMedicalVisuals() {
		return Collections.unmodifiableMap(peerMedicalVisuals);
	}

	public Optional<MedicalInspectSnapshot> latestInspectSnapshot() {
		return Optional.ofNullable(latestInspectSnapshot);
	}

	public void clearInspectSnapshot() {
		this.latestInspectSnapshot = null;
	}

	public List<MedicalSessionAck> drainPendingSessionAcks() {
		return drainQueue(pendingSessionAcks);
	}

	public List<CorpsePostMortemUpdate> drainPendingCorpseUpdates() {
		return drainQueue(pendingCorpseUpdates);
	}

	public boolean isEntityDead(int entityId) {
		if (entityId == localPlayerEntityId && latestDetailedMedical != null) {
			return latestDetailedMedical.lifeState() == LifeStateKind.DEAD;
		}
		MedicalState med = medicalByEntity.get(entityId);
		if (med != null) {
			return med.lifeState() == LifeStateKind.DEAD;
		}
		return deadEntitiesWithCorpse.contains(entityId);
	}

	public Optional<ActiveXRayHit> activeXRay() {
		return Optional.ofNullable(activeXRay);
	}

	public List<ActiveProjectile> projectiles() {
		return List.copyOf(projectiles.values());
	}

	public List<ActiveSmokeCloud> smokeClouds() {
		return List.copyOf(smokeClouds.values());
	}

	public Collection<BlockDecalEntry> decals() {
		return Collections.unmodifiableCollection(decals);
	}

	public void addDecal(BlockDecalEntry entry) {
		pushBounded(decals, Objects.requireNonNull(entry, "entry"), MAX_DECALS);
	}

	public List<CorpseRagdoll> drainPendingRagdolls() {
		return drainQueue(pendingRagdolls);
	}

	public List<ProjectileSpawn> drainPendingShotEvents() {
		return drainQueue(pendingShotEvents);
	}

	public List<ProjectileImpact> drainPendingImpactEvents() {
		return drainQueue(pendingImpactEvents);
	}

	public List<WeaponShotBroadcast> drainPendingWeaponShots() {
		return drainQueue(pendingWeaponShots);
	}

	public List<WeaponBulletImpact> drainPendingWeaponImpacts() {
		return drainQueue(pendingWeaponImpacts);
	}

	public List<WeaponBulletBounce> drainPendingWeaponBounces() {
		return drainQueue(pendingWeaponBounces);
	}

	public List<ActiveWeaponBullet> activeWeaponBullets() {
		return List.copyOf(activeWeaponBullets.values());
	}

	private void removeNearestWeaponBullet(double[] pos, int ammoId, double maxDistM) {
		if (activeWeaponBullets.isEmpty() || pos == null || pos.length < 3) {
			return;
		}
		double bestDistSq = maxDistM * maxDistM;
		Integer bestKey = null;
		for (Map.Entry<Integer, ActiveWeaponBullet> e : activeWeaponBullets.entrySet()) {
			ActiveWeaponBullet b = e.getValue();
			if (ammoId > 0 && b.ammoId() != ammoId) {
				continue;
			}
			double dSq = pointToSegmentDistSq(pos[0], pos[1], pos[2], b.prevX(), b.prevY(), b.prevZ(), b.x(), b.y(), b.z());
			if (dSq < bestDistSq) {
				bestDistSq = dSq;
				bestKey = e.getKey();
			}
		}
		if (bestKey != null) {
			activeWeaponBullets.remove(bestKey);
		}
	}

	private void applyWeaponBulletBounce(WeaponBulletBounce bounce) {
		if (activeWeaponBullets.isEmpty()) {
			return;
		}
		double[] pos = bounce.pos();
		double bestDistSq = 12.0 * 12.0;
		ActiveWeaponBullet best = null;
		for (ActiveWeaponBullet b : activeWeaponBullets.values()) {
			if (bounce.ammoId() > 0 && b.ammoId() != bounce.ammoId()) {
				continue;
			}
			double dSq = pointToSegmentDistSq(pos[0], pos[1], pos[2], b.prevX(), b.prevY(), b.prevZ(), b.x(), b.y(), b.z());
			if (dSq < bestDistSq) {
				bestDistSq = dSq;
				best = b;
			}
		}
		if (best != null) {
			best.applyBounce(bounce);
		}
	}

	private static double pointToSegmentDistSq(
		double px, double py, double pz,
		double ax, double ay, double az,
		double bx, double by, double bz
	) {
		double abx = bx - ax;
		double aby = by - ay;
		double abz = bz - az;
		double lenSq = abx * abx + aby * aby + abz * abz;
		double t = lenSq > 1e-8 ? Math.clamp(((px - ax) * abx + (py - ay) * aby + (pz - az) * abz) / lenSq, 0.0, 1.0) : 0.0;
		double cx = ax + t * abx;
		double cy = ay + t * aby;
		double cz = az + t * abz;
		double dx = px - cx;
		double dy = py - cy;
		double dz = pz - cz;
		return dx * dx + dy * dy + dz * dz;
	}

	public List<VehicleCue> drainPendingCueEvents() {
		return drainQueue(pendingCueEvents);
	}

	public Optional<IndirectSolution> latestIndirectSolution() {
		return Optional.ofNullable(latestIndirectSolution);
	}

	public Optional<TacticalMapSnapshot> latestTacticalMapSnapshot() {
		return Optional.ofNullable(latestTacticalMapSnapshot);
	}

	public Optional<SpotFeedback> latestSpotFeedback() {
		return Optional.ofNullable(latestSpotFeedback);
	}

	public List<BackblastEvent> drainPendingBackblastEvents() {
		return drainQueue(pendingBackblastEvents);
	}

	public List<MapTileChunk> drainPendingMapTileChunks() {
		return drainQueue(pendingMapTileChunks);
	}

	public WeaponClientState weaponState() {
		return weaponState;
	}

	private static <T> void pushBounded(ArrayDeque<T> deque, T item, int max) {
		while (deque.size() >= max) {
			deque.pollFirst();
		}
		deque.addLast(item);
	}

	private static <K, V> void putBounded(Map<K, V> map, K key, V value, int max) {
		if (!map.containsKey(key)) {
			Iterator<K> it = map.keySet().iterator();
			while (map.size() >= max && it.hasNext()) {
				it.next();
				it.remove();
			}
		}
		map.put(key, value);
	}

	private static <T> List<T> drainQueue(ArrayDeque<T> deque) {
		if (deque.isEmpty()) {
			return List.of();
		}
		List<T> drained = List.copyOf(deque);
		deque.clear();
		return drained;
	}
}
