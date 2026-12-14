package com.sector0.client.state;

import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.MedicalHoldController;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.protocol.Sector0Flags;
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
import com.sector0.client.protocol.Sector0Messages.DetailedZoneEntry;
import com.sector0.client.protocol.Sector0Messages.EwJammerRadioSync;
import com.sector0.client.protocol.Sector0Messages.FiberFilamentSync;
import com.sector0.client.protocol.Sector0Messages.FpvLinkTelemetry;
import com.sector0.client.protocol.Sector0Messages.FuelFirePatchEntry;
import com.sector0.client.protocol.Sector0Messages.FuelFirePatchSync;
import com.sector0.client.protocol.Sector0Messages.GrenadeEvent;
import com.sector0.client.protocol.Sector0Messages.IndirectSolution;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MagPackSessionSync;
import com.sector0.client.protocol.Sector0Messages.MapTileChunk;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.MedicalInspectSnapshot;
import com.sector0.client.protocol.Sector0Messages.MedicalHoldSync;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionAck;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.protocol.Sector0Messages.PeerMedicalVisualSync;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.PeerUavVisualEntry;
import com.sector0.client.protocol.Sector0Messages.PeerUavVisualSync;
import com.sector0.client.protocol.Sector0Messages.ArmorImpactEvent;
import com.sector0.client.protocol.Sector0Messages.BackpackContentsSync;
import com.sector0.client.protocol.Sector0Messages.PlayerBodyAnimSync;
import com.sector0.client.protocol.Sector0Messages.PlayerGearSync;
import com.sector0.client.protocol.Sector0Messages.PlayerVocalEvent;
import com.sector0.client.protocol.Sector0Messages.PlayerCombatFlinch;
import com.sector0.client.protocol.Sector0Messages.PlayerStaminaSync;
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
import com.sector0.client.protocol.Sector0Messages.EnvironmentSnapshot;
import com.sector0.client.protocol.Sector0Messages.SmokeCloud;
import com.sector0.client.protocol.Sector0Messages.SpotFeedback;
import com.sector0.client.protocol.Sector0Messages.TacticalMapSnapshot;
import com.sector0.client.protocol.Sector0Messages.TurretDetach;
import com.sector0.client.protocol.Sector0Messages.UavDespawn;
import com.sector0.client.protocol.Sector0Messages.UavDropProjectile;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.UavLauncherState;
import com.sector0.client.protocol.Sector0Messages.UavSpawn;
import com.sector0.client.protocol.Sector0Messages.UavStateBatch;
import com.sector0.client.protocol.Sector0Messages.UavStateEntry;
import com.sector0.client.protocol.Sector0Messages.UavWaypointEntry;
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
import com.sector0.client.protocol.Sector0Messages.WoundWireEntry;
import com.sector0.client.protocol.Sector0Messages.XRayHit;
import com.sector0.client.protocol.Sector0Messages.ZoneHealthEntry;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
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
	private static final int MAX_UAV_LAUNCHERS = 64;
	private static final int MAX_ACTIVE_UAVS = 64;
	private static final int MAX_ACTIVE_GRENADES = 128;
	private static final int MAX_ACTIVE_UAV_DROPS = 128;
	private static final int MAX_RATO_DEBRIS = 32;
	private static final int MAX_FIBER_FILAMENTS = 64;
	private static final float RATO_DEBRIS_LIFETIME_S = 4.0f;
	private static final float RATO_TUMBLE_RAD_S = (float) Math.toRadians(220.0);
	private static final float FIBER_SNAPPED_FADE_S = 8.0f;
	private static final float GRENADE_MAX_AGE_S = 10.0f;
	private static final float UAV_DROP_MAX_AGE_S = 20.0f;

	public static final class ActiveWeaponBullet {
		public static final float TRACER_IGNITION_DIST_M = 2.5f;
		private static final float MAX_FLIGHT_S = 2.4f;
		private static final float BALLISTIC_DRAG_PER_M = 0.00145f;

		private final int bulletId;
		private final int shooterEntityId;
		private final int weaponKind;
		private final int ammoId;
		private final float caliberMm;
		private final boolean tracer;
		private final int tracerRgb;
		private double originX;
		private double originY;
		private double originZ;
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

		void rebaseVisualOrigin(double mx, double my, double mz) {
			if (Double.isFinite(mx) && Double.isFinite(my) && Double.isFinite(mz)) {
				this.originX = mx;
				this.originY = my;
				this.originZ = mz;
				this.prevX = mx;
				this.prevY = my;
				this.prevZ = mz;
				this.x = mx;
				this.y = my;
				this.z = mz;
			}
		}

		void snapEndpointForImpact(double ix, double iy, double iz) {
			if (Double.isFinite(ix) && Double.isFinite(iy) && Double.isFinite(iz)) {
				this.x = ix;
				this.y = iy;
				this.z = iz;
			}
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
		private double originX;
		private double originY;
		private double originZ;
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

	public static final class UavLauncherClientState {
		public static final int STATE_ARMED = 0;
		public static final int STATE_FIRING = 1;
		public static final int STATE_RELOADING = 2;
		public static final int STATE_EMPTY = 3;
		public static final int STATE_DESPAWNED = 4;

		public static final float DEFAULT_SHAHED_RELOAD_DURATION_S = 6.0f;
		public static final float DEFAULT_LANCET_RELOAD_DURATION_S = 4.0f;

		private final int launcherId;
		private int teamId;
		private String specId;
		private double[] pos;
		private float prevYawRad;
		private float currYawRad;
		private int state;
		private float reloadProgress;
		private float lastSyncProgress;
		private float estimatedDurationS;
		private long lastReloadSyncNs;
		private int reserveDrones;
		private float firingElapsedS;
		private long prevTimeNs;
		private long currTimeNs;

		public static float defaultReloadDurationS(String specId) {
			return "lancet_3_catapult".equals(specId)
				? DEFAULT_LANCET_RELOAD_DURATION_S
				: DEFAULT_SHAHED_RELOAD_DURATION_S;
		}

		UavLauncherClientState(UavLauncherState msg, long nowNs) {
			this.launcherId = msg.launcherId();
			this.teamId = msg.teamId();
			this.specId = msg.specId();
			this.pos = msg.pos();
			this.prevYawRad = msg.yawRad();
			this.currYawRad = msg.yawRad();
			this.state = msg.state();
			float p = Float.isFinite(msg.reloadProgress()) ? Math.clamp(msg.reloadProgress(), 0.0f, 1.0f) : 0.0f;
			this.reloadProgress = p;
			this.lastSyncProgress = p;
			this.estimatedDurationS = defaultReloadDurationS(msg.specId());
			this.lastReloadSyncNs = nowNs;
			this.reserveDrones = msg.reserveDrones();
			this.prevTimeNs = nowNs;
			this.currTimeNs = nowNs;
		}

		void apply(UavLauncherState msg, long nowNs) {
			this.teamId = msg.teamId();
			this.specId = msg.specId();
			this.pos = msg.pos();
			this.prevYawRad = this.currYawRad;
			this.currYawRad = msg.yawRad();
			if (this.state != STATE_FIRING && msg.state() == STATE_FIRING) {
				this.firingElapsedS = 0.0f;
			} else if (msg.state() != STATE_FIRING) {
				this.firingElapsedS = 0.0f;
			}
			float incoming = Float.isFinite(msg.reloadProgress()) ? Math.clamp(msg.reloadProgress(), 0.0f, 1.0f) : 0.0f;
			if (msg.state() == STATE_RELOADING) {
				boolean newCycle = this.state != STATE_RELOADING || incoming + 0.05f < this.lastSyncProgress;
				if (newCycle) {
					this.estimatedDurationS = defaultReloadDurationS(msg.specId());
					this.reloadProgress = incoming;
					this.lastSyncProgress = incoming;
					this.lastReloadSyncNs = nowNs;
				} else {
					float deltaP = incoming - this.lastSyncProgress;
					double dtSyncS = (nowNs - this.lastReloadSyncNs) * 1e-9;
					if (deltaP >= 0.02f && dtSyncS >= 0.05 && dtSyncS <= 3.0) {
						float observedDur = (float) (dtSyncS / deltaP);
						if (Float.isFinite(observedDur)) {
							float clampedObserved = Math.clamp(observedDur, 0.5f, 30.0f);
							this.estimatedDurationS += (clampedObserved - this.estimatedDurationS) * 0.25f;
						}
						this.lastSyncProgress = incoming;
						this.lastReloadSyncNs = nowNs;
					} else if (dtSyncS > 3.0 || dtSyncS < 0.0) {
						this.lastSyncProgress = incoming;
						this.lastReloadSyncNs = nowNs;
					}
					this.reloadProgress = Math.max(this.reloadProgress, incoming);
				}
			} else {
				this.estimatedDurationS = defaultReloadDurationS(msg.specId());
				this.reloadProgress = incoming;
				this.lastSyncProgress = incoming;
				this.lastReloadSyncNs = nowNs;
			}
			this.state = msg.state();
			this.reserveDrones = msg.reserveDrones();
			this.prevTimeNs = this.currTimeNs;
			this.currTimeNs = nowNs;
		}

		public void step(float dtSeconds) {
			step(dtSeconds, estimatedDurationS);
		}

		public void step(float dtSeconds, float reloadDurationS) {
			if (!Float.isFinite(dtSeconds) || dtSeconds <= 0.0f) {
				return;
			}
			if (state == STATE_FIRING) {
				firingElapsedS += dtSeconds;
			} else if (state == STATE_RELOADING) {
				float dur = (Float.isFinite(reloadDurationS) && reloadDurationS > 0.05f)
					? reloadDurationS
					: defaultReloadDurationS(specId);
				reloadProgress = Math.clamp(reloadProgress + dtSeconds / dur, 0.0f, 1.0f);
			}
		}

		public int launcherId() { return launcherId; }
		public int teamId() { return teamId; }
		public String specId() { return specId; }
		public double[] pos() { return pos.clone(); }
		public float yawRad() { return currYawRad; }
		public int state() { return state; }
		public float reloadProgress() { return reloadProgress; }
		public float lastSyncProgress() { return lastSyncProgress; }
		public float estimatedDurationS() { return estimatedDurationS; }
		public int reserveDrones() { return reserveDrones; }
		public float firingElapsedS() { return firingElapsedS; }

		public float estimatedRemainingSeconds() {
			return estimatedRemainingSeconds(estimatedDurationS);
		}

		public float estimatedRemainingSeconds(float totalDurationS) {
			if (state != STATE_RELOADING) {
				return 0.0f;
			}
			float dur = (Float.isFinite(totalDurationS) && totalDurationS > 0.0f)
				? totalDurationS
				: defaultReloadDurationS(specId);
			float p = Float.isFinite(reloadProgress) ? Math.clamp(reloadProgress, 0.0f, 1.0f) : 0.0f;
			return Math.max(0.0f, (1.0f - p) * dur);
		}

		public String formatReloadProgressText() {
			return formatReloadProgressText(estimatedDurationS);
		}

		public String formatReloadProgressText(float totalDurationS) {
			float p = Float.isFinite(reloadProgress) ? Math.clamp(reloadProgress, 0.0f, 1.0f) : 0.0f;
			int pct = Math.round(p * 100.0f);
			float rem = estimatedRemainingSeconds(totalDurationS);
			if (rem > 0.05f && pct < 100) {
				return String.format(Locale.ROOT, "%d%% (~%.1f \u0441)", pct, rem);
			}
			return pct + "%";
		}

		public float interpolatedYawRad(long frameNs) {
			float alpha = InterpolationMath.snapshotAlphaNs(prevTimeNs, currTimeNs, frameNs - 45_000_000L);
			return InterpolationMath.lerpAngleRad(prevYawRad, currYawRad, alpha);
		}

		public float firingSlideFraction(float slideDurationS) {
			if (state != STATE_FIRING || !(slideDurationS > 0.0f) || !Float.isFinite(slideDurationS)) {
				return 0.0f;
			}
			float t = Math.clamp(firingElapsedS / slideDurationS, 0.0f, 1.0f);
			return t * t;
		}

		public boolean isFiringSlideActive(float slideDurationS) {
			return state == STATE_FIRING && Float.isFinite(slideDurationS) && slideDurationS > 0.0f && firingElapsedS < slideDurationS;
		}
	}

	public static final class UavClientEntity {
		private static final int SNAPSHOT_CAPACITY = 8;
		private static final long SERVER_TICK_NS = 50_000_000L;
		private static final long CLOCK_RESET_THRESHOLD_NS = 1_500_000_000L;
		private static final long CLOCK_FAST_SLEW_ERR_NS = 40_000_000L;
		private static final double CLOCK_SLEW_ALPHA_SLOW = 0.06;
		private static final double CLOCK_SLEW_ALPHA_FAST = 0.14;
		private static final long MIN_SNAPSHOT_STEP_NS = 1_000_000L;
		private static final float MAX_EXTRAPOLATION_S = 0.16f;
		private static final float EXTRAPOLATION_DAMPING = 0.35f;

		public record TimedUavSnapshot(UavStateEntry entry, long timelineNs) {
			public TimedUavSnapshot {
				Objects.requireNonNull(entry, "entry");
			}
		}

		public record UavSnapshotBracket(UavStateEntry prev, UavStateEntry next, float alpha) {
			public UavSnapshotBracket {
				Objects.requireNonNull(prev, "prev");
				Objects.requireNonNull(next, "next");
			}
		}

		private final int uavId;
		private final int ownerLauncherId;
		private final int ownerEntityId;
		private final int teamId;
		private final String specId;
		private final String payloadId;
		private final int terminalMode;
		private final float orbitRadiusM;
		private final List<UavWaypointEntry> waypoints;
		private final double[] targetPos;
		private final long spawnTimeNs;

		private final TimedUavSnapshot[] ring = new TimedUavSnapshot[SNAPSHOT_CAPACITY];
		private int ringHead;
		private int ringSize;
		private boolean clockAnchored;
		private long clockOffsetNs;
		private UavStateEntry prevEntry;
		private UavStateEntry currEntry;
		private int prevFlags;
		private float propAnchorPhaseRad;
		private long propAnchorTimeNs;
		private float propCurrRpm;
		private int remainingDrops;
		private String loadedPayloadId;
		private boolean hasStateBatch;
		private int lastServerTick;

		UavClientEntity(UavSpawn spawn, long nowNs) {
			this.uavId = spawn.uavId();
			this.ownerLauncherId = spawn.ownerLauncherId();
			this.ownerEntityId = spawn.ownerEntityId();
			this.teamId = spawn.teamId();
			this.specId = spawn.specId();
			this.payloadId = spawn.payloadId();
			this.terminalMode = spawn.terminalMode();
			this.orbitRadiusM = spawn.orbitRadiusM();
			this.waypoints = spawn.waypoints();
			this.targetPos = spawn.targetPos();
			this.spawnTimeNs = nowNs;
			this.loadedPayloadId = spawn.payloadId();
			this.remainingDrops = "vog_17_drop".equals(spawn.payloadId())
				? 2
				: (spawn.payloadId().isEmpty() ? 0 : 1);

			UavStateEntry initial = new UavStateEntry(
				spawn.uavId(),
				spawn.pos(),
				spawn.vel(),
				spawn.yawRad(),
				spawn.pitchRad(),
				spawn.rollRad(),
				0.0f,
				0.0f,
				spawn.yawRad(),
				spawn.pitchRad(),
				defaultInitialRpm(spawn.specId()),
				(spawn.flags() & Sector0Flags.UAV_FLAG_RATO_ATTACHED) != 0
					? UavFlightPhase.RATO_BOOST
					: UavFlightPhase.CRUISE,
				spawn.flags(),
				180.0f,
				0
			);
			this.prevEntry = initial;
			this.currEntry = initial;
			this.prevFlags = spawn.flags();
			this.propAnchorTimeNs = nowNs;
			this.propCurrRpm = initial.propRpm();
			pushRing(new TimedUavSnapshot(initial, nowNs));
		}

		private static float defaultInitialRpm(String specId) {
			return switch (specId) {
				case "shahed_136", "fpv_quad_10" -> 4200.0f;
				case "lancet_3" -> 3600.0f;
				case "mavic_3t" -> 3200.0f;
				case "rq20_puma" -> 2800.0f;
				default -> 3000.0f;
			};
		}

		public boolean applyState(int serverTick, UavStateEntry next, long arrivalNowNs) {
			Objects.requireNonNull(next, "next");
			int prevTick = this.lastServerTick;
			boolean hadBatch = this.hasStateBatch;
			this.hasStateBatch = true;
			this.lastServerTick = serverTick;
			boolean ratoJettisoned = (prevFlags & Sector0Flags.UAV_FLAG_RATO_ATTACHED) != 0
				&& (next.flags() & Sector0Flags.UAV_FLAG_RATO_ATTACHED) == 0;
			this.prevFlags = next.flags();
			this.prevEntry = this.currEntry;
			this.currEntry = next;
			this.propAnchorPhaseRad = propPhaseAtNs(arrivalNowNs);
			this.propAnchorTimeNs = arrivalNowNs;
			this.propCurrRpm = Float.isFinite(next.propRpm()) ? Math.max(0.0f, next.propRpm()) : 0.0f;

			long timelineNs;
			if (serverTick == 0) {
				timelineNs = arrivalNowNs;
			} else {
				long serverTimeNs = Integer.toUnsignedLong(serverTick) * SERVER_TICK_NS;
				long rawOffsetNs = arrivalNowNs - serverTimeNs;
				if (!clockAnchored) {
					clockOffsetNs = rawOffsetNs;
					clockAnchored = true;
				} else {
					long errNs = rawOffsetNs - clockOffsetNs;
					if (Math.abs(errNs) > CLOCK_RESET_THRESHOLD_NS) {
						clockOffsetNs = rawOffsetNs;
						ringHead = 0;
						ringSize = 0;
					} else {
						double alpha = Math.abs(errNs) > CLOCK_FAST_SLEW_ERR_NS
							? CLOCK_SLEW_ALPHA_FAST
							: CLOCK_SLEW_ALPHA_SLOW;
						clockOffsetNs += Math.round(errNs * alpha);
					}
				}
				timelineNs = serverTimeNs + clockOffsetNs;
			}

			if (ringSize > 0) {
				TimedUavSnapshot last = getRing(ringSize - 1);
				if (hadBatch && serverTick != 0 && serverTick == prevTick) {
					setRing(ringSize - 1, new TimedUavSnapshot(next, Math.max(timelineNs, last.timelineNs())));
					return ratoJettisoned;
				}
				if (hadBatch && serverTick != 0 && prevTick != 0 && Integer.compareUnsigned(serverTick, prevTick) > 0) {
					long tickDelta = Integer.toUnsignedLong(serverTick) - Integer.toUnsignedLong(prevTick);
					long minStepNs = (Math.min(tickDelta, 2L) * SERVER_TICK_NS) / 2L;
					timelineNs = Math.max(timelineNs, last.timelineNs() + minStepNs);
				} else if (timelineNs <= last.timelineNs()) {
					timelineNs = last.timelineNs() + MIN_SNAPSHOT_STEP_NS;
				}
			}
			pushRing(new TimedUavSnapshot(next, timelineNs));
			return ratoJettisoned;
		}

		void applyTelemetry(FpvLinkTelemetry telemetry) {
			this.remainingDrops = Math.max(0, telemetry.remainingDrops());
			if (!telemetry.loadedPayloadId().isEmpty()) {
				this.loadedPayloadId = telemetry.loadedPayloadId();
			} else if (this.remainingDrops == 0) {
				this.loadedPayloadId = "";
			}
		}

		void onDropReleased() {
			if (remainingDrops > 0) {
				remainingDrops--;
			}
		}

		public UavSnapshotBracket sampleAtFrameNs(long frameTimeNs) {
			return sampleAtRenderNs(frameTimeNs - VehicleClientEntity.JITTER_BUFFER_NS);
		}

		public UavSnapshotBracket sampleAtRenderNs(long renderTimeNs) {
			if (ringSize == 0) {
				return new UavSnapshotBracket(currEntry, currEntry, 1.0f);
			}
			TimedUavSnapshot first = getRing(0);
			if (ringSize == 1 || renderTimeNs <= first.timelineNs()) {
				return new UavSnapshotBracket(first.entry(), first.entry(), 1.0f);
			}
			TimedUavSnapshot last = getRing(ringSize - 1);
			if (renderTimeNs >= last.timelineNs()) {
				UavStateEntry extrapolated = extrapolateEntry(last.entry(), renderTimeNs - last.timelineNs());
				return new UavSnapshotBracket(extrapolated, extrapolated, 1.0f);
			}
			for (int i = 0; i < ringSize - 1; i++) {
				TimedUavSnapshot a = getRing(i);
				TimedUavSnapshot b = getRing(i + 1);
				if (renderTimeNs >= a.timelineNs() && renderTimeNs <= b.timelineNs()) {
					float alpha = InterpolationMath.snapshotAlphaNs(a.timelineNs(), b.timelineNs(), renderTimeNs);
					return new UavSnapshotBracket(a.entry(), b.entry(), alpha);
				}
			}
			return new UavSnapshotBracket(last.entry(), last.entry(), 1.0f);
		}

		private static UavStateEntry extrapolateEntry(UavStateEntry base, long deltaNs) {
			if (deltaNs <= 0L || base.flightPhase() == UavFlightPhase.GROUNDED_IDLE) {
				return base;
			}
			float[] vel = base.vel();
			float vx = Float.isFinite(vel[0]) ? vel[0] : 0.0f;
			float vy = Float.isFinite(vel[1]) ? vel[1] : 0.0f;
			float vz = Float.isFinite(vel[2]) ? vel[2] : 0.0f;
			if (vx == 0.0f && vy == 0.0f && vz == 0.0f) {
				return base;
			}
			float dt = (float) Math.min((double) deltaNs * 1e-9, MAX_EXTRAPOLATION_S);
			float u = dt / MAX_EXTRAPOLATION_S;
			float effDt = dt * (1.0f - EXTRAPOLATION_DAMPING * u);
			double[] pos = base.pos();
			double ex = (Double.isFinite(pos[0]) ? pos[0] : 0.0) + (double) vx * effDt;
			double ey = (Double.isFinite(pos[1]) ? pos[1] : 0.0) + (double) vy * effDt;
			double ez = (Double.isFinite(pos[2]) ? pos[2] : 0.0) + (double) vz * effDt;
			return new UavStateEntry(
				base.uavId(),
				new double[] {ex, ey, ez},
				new float[] {vx, vy, vz},
				Float.isFinite(base.yawRad()) ? base.yawRad() : 0.0f,
				Float.isFinite(base.pitchRad()) ? base.pitchRad() : 0.0f,
				Float.isFinite(base.rollRad()) ? base.rollRad() : 0.0f,
				base.elevonLeftRad(),
				base.elevonRightRad(),
				Float.isFinite(base.gimbalYawRad()) ? base.gimbalYawRad() : 0.0f,
				Float.isFinite(base.gimbalPitchRad()) ? base.gimbalPitchRad() : 0.0f,
				base.propRpm(),
				base.flightPhase(),
				base.flags(),
				base.remainingFuelS(),
				base.activeWaypointIdx()
			);
		}

		public float propPhaseAtNs(long frameNs) {
			double dtS = Math.max(0.0, (double) (frameNs - propAnchorTimeNs) * 1e-9);
			double rad = propAnchorPhaseRad + ((double) propCurrRpm / 60.0) * (Math.PI * 2.0) * dtS;
			double wrapped = rad % (Math.PI * 2.0);
			return (float) (wrapped < 0.0 ? wrapped + Math.PI * 2.0 : wrapped);
		}

		public int uavId() { return uavId; }
		public int ownerLauncherId() { return ownerLauncherId; }
		public int ownerEntityId() { return ownerEntityId; }
		public int teamId() { return teamId; }
		public String specId() { return specId; }
		public String payloadId() { return payloadId; }
		public String loadedPayloadId() { return loadedPayloadId; }
		public int remainingDrops() { return remainingDrops; }
		public int terminalMode() { return terminalMode; }
		public float orbitRadiusM() { return orbitRadiusM; }
		public List<UavWaypointEntry> waypoints() { return waypoints; }
		public double[] targetPos() { return targetPos.clone(); }
		public long spawnTimeNs() { return spawnTimeNs; }
		public UavStateEntry prevEntry() { return prevEntry; }
		public UavStateEntry currEntry() { return currEntry; }
		public boolean hasStateBatch() { return hasStateBatch; }
		public int lastServerTick() { return lastServerTick; }

		private TimedUavSnapshot getRing(int index) {
			return ring[(ringHead + index) % SNAPSHOT_CAPACITY];
		}

		private void setRing(int index, TimedUavSnapshot snap) {
			ring[(ringHead + index) % SNAPSHOT_CAPACITY] = snap;
		}

		private void pushRing(TimedUavSnapshot snap) {
			if (ringSize < SNAPSHOT_CAPACITY) {
				ring[(ringHead + ringSize) % SNAPSHOT_CAPACITY] = snap;
				ringSize++;
			} else {
				ring[ringHead] = snap;
				ringHead = (ringHead + 1) % SNAPSHOT_CAPACITY;
			}
		}
	}

	public static final class RatoJettisonDebris {
		private final float yawRad;
		private double prevX;
		private double prevY;
		private double prevZ;
		private double x;
		private double y;
		private double z;
		private float vx;
		private float vy;
		private float vz;
		private float prevRotXRad;
		private float rotXRad;
		private float ageSeconds;

		RatoJettisonDebris(UavStateEntry uav) {
			double[] p = uav.pos();
			float[] v = uav.vel();
			Quaternionf rot = InterpolationMath.chassisRotationYXZ(uav.yawRad(), uav.pitchRad(), uav.rollRad());
			Vector3f offset = rot.transform(new Vector3f(0.0f, -4.4f / 16.0f, 15.0f / 16.0f));
			Vector3f kick = rot.transform(new Vector3f(0.0f, -1.6f, 2.2f));
			this.x = p[0] + offset.x;
			this.y = p[1] + offset.y;
			this.z = p[2] + offset.z;
			this.prevX = this.x;
			this.prevY = this.y;
			this.prevZ = this.z;
			this.vx = v[0] + kick.x;
			this.vy = v[1] + kick.y;
			this.vz = v[2] + kick.z;
			this.yawRad = uav.yawRad();
			this.rotXRad = uav.pitchRad();
			this.prevRotXRad = this.rotXRad;
		}

		void step(float dtSeconds) {
			prevX = x;
			prevY = y;
			prevZ = z;
			prevRotXRad = rotXRad;
			float drag = Math.clamp(1.0f - 0.18f * dtSeconds, 0.0f, 1.0f);
			vx *= drag;
			vy = (vy - GRAVITY_MPS2 * dtSeconds) * drag;
			vz *= drag;
			x += vx * (double) dtSeconds;
			y += vy * (double) dtSeconds;
			z += vz * (double) dtSeconds;
			rotXRad += RATO_TUMBLE_RAD_S * dtSeconds;
			ageSeconds += dtSeconds;
		}

		public double prevX() { return prevX; }
		public double prevY() { return prevY; }
		public double prevZ() { return prevZ; }
		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public float yawRad() { return yawRad; }
		public float prevRotXRad() { return prevRotXRad; }
		public float rotXRad() { return rotXRad; }
		public float ageSeconds() { return ageSeconds; }
	}

	public static final class ActiveGrenade {
		private final int grenadeEntityId;
		private final int throwerEntityId;
		private final String grenadeId;
		private double prevX;
		private double prevY;
		private double prevZ;
		private double x;
		private double y;
		private double z;
		private float vx;
		private float vy;
		private float vz;
		private float remainingFuzeS;
		private float ageSeconds;

		ActiveGrenade(GrenadeEvent msg) {
			this.grenadeEntityId = msg.grenadeEntityId();
			this.throwerEntityId = msg.throwerEntityId();
			this.grenadeId = msg.grenadeId();
			double[] p = msg.pos();
			float[] v = msg.vel();
			this.prevX = p[0];
			this.prevY = p[1];
			this.prevZ = p[2];
			this.x = p[0];
			this.y = p[1];
			this.z = p[2];
			this.vx = v[0];
			this.vy = v[1];
			this.vz = v[2];
			this.remainingFuzeS = msg.remainingFuzeS();
		}

		void apply(GrenadeEvent msg) {
			double[] p = msg.pos();
			float[] v = msg.vel();
			this.prevX = this.x;
			this.prevY = this.y;
			this.prevZ = this.z;
			this.x = p[0];
			this.y = p[1];
			this.z = p[2];
			this.vx = v[0];
			this.vy = v[1];
			this.vz = v[2];
			this.remainingFuzeS = msg.remainingFuzeS();
		}

		void step(float dtSeconds, DetachedTurretSim.SolidBlockQuery solidWorld) {
			prevX = x;
			prevY = y;
			prevZ = z;
			boolean restingOnFloor = solidWorld != null && Math.abs(vy) < 0.05f
				&& solidWorld.isSolid((int) Math.floor(x), (int) Math.floor(y - 0.08), (int) Math.floor(z));
			float speed = (float) Math.sqrt(vx * vx + vy * vy + vz * vz);
			float drag = speed > 1e-3f ? 1.0f / (1.0f + 0.006f * speed * dtSeconds) : 1.0f;
			float nextVx = vx * drag;
			float nextVy = restingOnFloor ? 0.0f : (vy - GRAVITY_MPS2 * dtSeconds) * drag;
			float nextVz = vz * drag;
			if (restingOnFloor) {
				float damp = Math.clamp(1.0f - 0.32f * dtSeconds * 20.0f, 0.35f, 0.92f);
				nextVx *= damp;
				nextVz *= damp;
				float hSpd = (float) Math.hypot(nextVx, nextVz);
				float decel = 3.2f * dtSeconds;
				if (hSpd <= decel || hSpd <= 0.08f) {
					nextVx = 0.0f;
					nextVz = 0.0f;
				} else {
					float sc = (hSpd - decel) / hSpd;
					nextVx *= sc;
					nextVz *= sc;
				}
			}
			double nx = x + (vx + nextVx) * 0.5 * dtSeconds;
			double ny = y + (vy + nextVy) * 0.5 * dtSeconds;
			double nz = z + (vz + nextVz) * 0.5 * dtSeconds;
			if (solidWorld != null) {
				if (Math.abs(nextVx) > 0.05f
					&& solidWorld.isSolid((int) Math.floor(nx + Math.signum(nextVx) * 0.06), (int) Math.floor(y), (int) Math.floor(z))) {
					nx = x;
					nextVx = -nextVx * 0.22f;
					nextVz *= 0.62f;
				}
				if (Math.abs(nextVz) > 0.05f
					&& solidWorld.isSolid((int) Math.floor(nx), (int) Math.floor(y), (int) Math.floor(nz + Math.signum(nextVz) * 0.06))) {
					nz = z;
					nextVz = -nextVz * 0.22f;
					nextVx *= 0.62f;
				}
				if (nextVy < 0.0f
					&& solidWorld.isSolid((int) Math.floor(nx), (int) Math.floor(ny - 0.06), (int) Math.floor(nz))) {
					ny = Math.floor(ny - 0.06) + 1.06;
					float rebound = -nextVy * 0.17f;
					nextVy = rebound < 1.10f ? 0.0f : rebound;
					nextVx *= 0.56f;
					nextVz *= 0.56f;
				}
			}
			x = nx;
			y = ny;
			z = nz;
			vx = nextVx;
			vy = nextVy;
			vz = nextVz;
			remainingFuzeS = Math.max(0.0f, remainingFuzeS - dtSeconds);
			ageSeconds += dtSeconds;
		}

		public int grenadeEntityId() { return grenadeEntityId; }
		public int throwerEntityId() { return throwerEntityId; }
		public String grenadeId() { return grenadeId; }
		public double prevX() { return prevX; }
		public double prevY() { return prevY; }
		public double prevZ() { return prevZ; }
		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public float vx() { return vx; }
		public float vy() { return vy; }
		public float vz() { return vz; }
		public float remainingFuzeS() { return remainingFuzeS; }
		public float ageSeconds() { return ageSeconds; }
	}

	public static final class ActiveUavDrop {
		private final int dropId;
		private final int sourceUavId;
		private final String ordnanceId;
		private double prevX;
		private double prevY;
		private double prevZ;
		private double x;
		private double y;
		private double z;
		private float vx;
		private float vy;
		private float vz;
		private float remainingFuzeS;
		private float ageSeconds;

		ActiveUavDrop(UavDropProjectile msg) {
			this.dropId = msg.dropId();
			this.sourceUavId = msg.sourceUavId();
			this.ordnanceId = msg.ordnanceId();
			double[] p = msg.pos();
			float[] v = msg.vel();
			this.prevX = p[0];
			this.prevY = p[1];
			this.prevZ = p[2];
			this.x = p[0];
			this.y = p[1];
			this.z = p[2];
			this.vx = v[0];
			this.vy = v[1];
			this.vz = v[2];
			this.remainingFuzeS = msg.remainingFuzeS();
		}

		void step(float dtSeconds) {
			prevX = x;
			prevY = y;
			prevZ = z;
			float speed = (float) Math.sqrt(vx * vx + vy * vy + vz * vz);
			float drag = speed > 1e-3f ? 1.0f / (1.0f + 0.0045f * speed * dtSeconds) : 1.0f;
			float nextVx = vx * drag;
			float nextVy = (vy - GRAVITY_MPS2 * dtSeconds) * drag;
			float nextVz = vz * drag;
			x += (vx + nextVx) * 0.5 * dtSeconds;
			y += (vy + nextVy) * 0.5 * dtSeconds;
			z += (vz + nextVz) * 0.5 * dtSeconds;
			vx = nextVx;
			vy = nextVy;
			vz = nextVz;
			if (remainingFuzeS > 0.0f) {
				remainingFuzeS = Math.max(0.0f, remainingFuzeS - dtSeconds);
			}
			ageSeconds += dtSeconds;
		}

		public int dropId() { return dropId; }
		public int sourceUavId() { return sourceUavId; }
		public String ordnanceId() { return ordnanceId; }
		public double prevX() { return prevX; }
		public double prevY() { return prevY; }
		public double prevZ() { return prevZ; }
		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public float vx() { return vx; }
		public float vy() { return vy; }
		public float vz() { return vz; }
		public float remainingFuzeS() { return remainingFuzeS; }
		public float ageSeconds() { return ageSeconds; }
	}

	public static final class ActiveFuelFirePatch {
		private final int patchId;
		private final double[] pos;
		private final float radiusM;
		private float remainingS;

		ActiveFuelFirePatch(FuelFirePatchEntry entry) {
			this.patchId = entry.patchId();
			this.pos = entry.pos();
			this.radiusM = entry.radiusM();
			this.remainingS = entry.remainingS();
		}

		void step(float dtSeconds) {
			remainingS -= dtSeconds;
		}

		public int patchId() { return patchId; }
		public double[] pos() { return pos.clone(); }
		public float radiusM() { return radiusM; }
		public float remainingS() { return remainingS; }
	}

	public static final class FiberFilamentClientState {
		private final int uavId;
		private boolean snapped;
		private float totalLengthM;
		private List<float[]> nodes;
		private float fadeRemainingS;
		private int syncVersion = 1;

		FiberFilamentClientState(FiberFilamentSync msg) {
			this.uavId = msg.uavId();
			this.snapped = msg.snapped();
			this.totalLengthM = msg.totalLengthM();
			this.nodes = msg.nodes();
			this.fadeRemainingS = FIBER_SNAPPED_FADE_S;
		}

		void apply(FiberFilamentSync msg) {
			if (msg.snapped()) {
				markSnapped();
			} else {
				this.snapped = false;
				this.fadeRemainingS = FIBER_SNAPPED_FADE_S;
			}
			this.totalLengthM = msg.totalLengthM();
			this.nodes = msg.nodes();
			this.syncVersion++;
		}

		void markSnapped() {
			if (!this.snapped) {
				this.snapped = true;
				this.fadeRemainingS = FIBER_SNAPPED_FADE_S;
			}
		}

		void step(float dtSeconds) {
			if (snapped) {
				fadeRemainingS -= dtSeconds;
			}
		}

		public int uavId() { return uavId; }
		public boolean snapped() { return snapped; }
		public float totalLengthM() { return totalLengthM; }
		public List<float[]> nodes() { return nodes; }
		public float fadeRemainingS() { return fadeRemainingS; }
		public int syncVersion() { return syncVersion; }

		public float alphaMultiplier() {
			return snapped ? Math.clamp(fadeRemainingS / FIBER_SNAPPED_FADE_S, 0.0f, 1.0f) : 1.0f;
		}
	}

	private final Map<Integer, VehicleClientEntity> vehicles = new LinkedHashMap<>();
	private final Map<Integer, RagdollNpcClientState> ragdollNpcs = new LinkedHashMap<>();
	private final Map<Integer, Map<String, Integer>> seatOccupantsByVehicle = new LinkedHashMap<>();
	private final Map<Integer, ActiveProjectile> projectiles = new LinkedHashMap<>();
	private final Map<Integer, ActiveSmokeCloud> smokeClouds = new LinkedHashMap<>();
	private int environmentGeneration;
	private int environmentSequence;
	private boolean environmentJoined;
	private boolean environmentReady;

	public int beginEnvironment() {
		environmentGeneration++;
		if (environmentGeneration == 0) environmentGeneration++;
		environmentJoined = true;
		environmentReady = false;
		smokeClouds.clear();
		return environmentGeneration;
	}

	public boolean applyEnvironment(EnvironmentSnapshot snapshot) {
		if (!environmentJoined || snapshot.generation() != environmentGeneration) return false;
		// In serial arithmetic only the positive signed half-range is newer.
		if (environmentReady && snapshot.sequence() - environmentSequence <= 0) return false;
		environmentReady = true;
		environmentSequence = snapshot.sequence();
		smokeClouds.clear();
		for (var c : snapshot.clouds()) {
			ActiveSmokeCloud cloud = new ActiveSmokeCloud(c.event());
			cloud.remainingS -= c.ageTicks() * .05f;
			smokeClouds.put(c.event().cloudId(), cloud);
		}
		return true;
	}

	private final ArrayDeque<BlockDecalEntry> decals = new ArrayDeque<>();
	private final Map<Integer, MedicalState> medicalByEntity = new HashMap<>();
	private final Map<Integer, Long> medicalReceivedAtNs = new HashMap<>();
	private MedicalDetailedState latestDetailedMedical;
	private long latestDetailedMedicalReceivedAtNs;
	private final Map<Integer, PeerMedicalVisualSync> peerMedicalVisuals = new HashMap<>();
	private final Map<Integer, Long> peerMedicalVisualStartNs = new HashMap<>();
	private final Map<Integer, PlayerBodyAnimSync> playerBodyAnims = new HashMap<>();
	private PlayerStaminaSync latestStaminaSync;
	private final ArrayDeque<PlayerCombatFlinch> pendingCombatFlinches = new ArrayDeque<>();
	private final ArrayDeque<PlayerVocalEvent> pendingVocalEvents = new ArrayDeque<>();
	private final Map<Integer, PlayerGearSync> playerGearByEntity = new HashMap<>();
	private BackpackContentsSync latestBackpackContents;
	private final ArrayDeque<ArmorImpactEvent> pendingArmorImpacts = new ArrayDeque<>();
	private MedicalInspectSnapshot latestInspectSnapshot;
	private long latestInspectSnapshotReceivedAtNs;
	private final ArrayDeque<MedicalSessionAck> pendingSessionAcks = new ArrayDeque<>();
	private final MedicalHoldController medicalHold = new MedicalHoldController();
	private final ArrayDeque<CorpsePostMortemUpdate> pendingCorpseUpdates = new ArrayDeque<>();
	private final Set<Integer> deadEntitiesWithCorpse = new HashSet<>();
	private final ArrayDeque<CorpseRagdoll> pendingRagdolls = new ArrayDeque<>();
	private final ArrayDeque<ProjectileSpawn> pendingShotEvents = new ArrayDeque<>();
	private final ArrayDeque<WeaponShotBroadcast> pendingWeaponShots = new ArrayDeque<>();
	private final ArrayDeque<WeaponBulletImpact> pendingWeaponImpacts = new ArrayDeque<>();
	private final ArrayDeque<WeaponBulletBounce> pendingWeaponBounces = new ArrayDeque<>();
	private final Map<Integer, ActiveWeaponBullet> activeWeaponBullets = new LinkedHashMap<>();
	private final ArrayDeque<ActiveWeaponBullet> pendingTerminalWeaponBullets = new ArrayDeque<>();
	private int nextWeaponBulletId;
	private final ArrayDeque<VehicleCue> pendingCueEvents = new ArrayDeque<>();
	private final ArrayDeque<BackblastEvent> pendingBackblastEvents = new ArrayDeque<>();
	private final ArrayDeque<MapTileChunk> pendingMapTileChunks = new ArrayDeque<>();
	private final Map<Integer, UavLauncherClientState> uavLaunchers = new LinkedHashMap<>();
	private final Map<Integer, UavClientEntity> activeUavs = new LinkedHashMap<>();
	private final Map<Integer, ActiveGrenade> activeGrenades = new LinkedHashMap<>();
	private final Map<Integer, ActiveUavDrop> activeUavDrops = new LinkedHashMap<>();
	private final ArrayDeque<RatoJettisonDebris> ratoDebris = new ArrayDeque<>();
	private final Map<Integer, ActiveFuelFirePatch> fuelFirePatches = new LinkedHashMap<>();
	private final Map<Integer, FiberFilamentClientState> fiberFilaments = new LinkedHashMap<>();
	private final Map<Integer, PeerUavVisualEntry> peerUavVisuals = new LinkedHashMap<>();
	private static final int MAX_UAV_META = 512;
	private static final int MAX_DETONATION_MARKERS = 64;
	private static final long DETONATION_DEDUP_WINDOW_MS = 250L;
	private static final float DETONATION_DEDUP_WINDOW_S = 0.25f;
	private static final double DETONATION_DEDUP_MAX_DIST_SQ_M = 64.0; // 8.0 m

	private record UavMeta(String specId, String payloadId) {
	}

	public record RecordedImpact(ProjectileImpact event, boolean spawnedBallistic, long arrivalMs) {
	}

	private static final class PendingDetonationMarker {
		final int id;
		final double x;
		final double y;
		final double z;
		final long arrivalMs;
		float remainingS;

		PendingDetonationMarker(int id, double[] pos, long arrivalMs) {
			this.id = id;
			this.x = pos[0];
			this.y = pos[1];
			this.z = pos[2];
			this.arrivalMs = arrivalMs;
			this.remainingS = DETONATION_DEDUP_WINDOW_S;
		}
	}

	private final Map<Integer, UavMeta> uavMetaById = new LinkedHashMap<>();
	private final ArrayDeque<PendingDetonationMarker> pendingDetonationMarkers = new ArrayDeque<>();
	private final ArrayDeque<RecordedImpact> pendingImpactRecords = new ArrayDeque<>();
	private final ArrayDeque<UavSpawn> pendingUavSpawns = new ArrayDeque<>();
	private final ArrayDeque<UavDespawn> pendingUavDespawns = new ArrayDeque<>();
	private final ArrayDeque<GrenadeEvent> pendingGrenadeEvents = new ArrayDeque<>();
	private final ArrayDeque<UavDropProjectile> pendingUavDropEvents = new ArrayDeque<>();
	// Separate audio drain queues prevent VFX and audio from stealing from the same destructive deque.
	private final ArrayDeque<RecordedImpact> pendingAudioImpactRecords = new ArrayDeque<>();
	private final ArrayDeque<UavSpawn> pendingAudioUavSpawns = new ArrayDeque<>();
	private final ArrayDeque<UavDespawn> pendingAudioUavDespawns = new ArrayDeque<>();
	private final ArrayDeque<GrenadeEvent> pendingAudioGrenadeEvents = new ArrayDeque<>();
	private final ArrayDeque<UavDropProjectile> pendingAudioUavDropEvents = new ArrayDeque<>();
	private final ArrayDeque<BlastWaveEvent> pendingAudioBlastWaveEvents = new ArrayDeque<>();
	private final List<Runnable> clearListeners = new ArrayList<>();
	private final List<Consumer<ServerMessage>> applyListeners = new ArrayList<>();
	private final WeaponClientState weaponState = new WeaponClientState();

	private int localPlayerEntityId = Integer.MIN_VALUE;
	private SeatBinding localSeat;
	private ActiveXRayHit activeXRay;
	private IndirectSolution latestIndirectSolution;
	private TacticalMapSnapshot latestTacticalMapSnapshot;
	private SpotFeedback latestSpotFeedback;
	private FpvLinkTelemetry latestFpvTelemetry;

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
					owner.triggerCannonRecoil(m.projectileId(), m.caliberMm(), nowNs);
				}
			}
			case ProjectileImpact m -> {
				boolean spawnedBallistic = projectiles.remove(m.projectileId()) != null;
				RecordedImpact record = new RecordedImpact(m, spawnedBallistic, nowMs);
				pushBounded(pendingImpactRecords, record, MAX_PENDING_EVENTS);
				pushBounded(pendingAudioImpactRecords, record, MAX_PENDING_EVENTS);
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
				if (!environmentReady && m.durationS() > 0.0f) {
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
				medicalReceivedAtNs.put(m.entityId(), nowNs);
				if (m.lifeState() == LifeStateKind.DEAD) {
					deadEntitiesWithCorpse.add(m.entityId());
				} else {
					deadEntitiesWithCorpse.remove(m.entityId());
				}
			}
			case com.sector0.client.protocol.Sector0Messages.PlayerImpactCue ignored -> {}
			case com.sector0.client.protocol.Sector0Messages.PlayerFallCue ignored -> {
				// Optional presentation cue. Java keeps its own ragdoll timing.
			}
			case CorpseRagdoll m -> {
				if (m.binding().isEmpty() || m.binding().get().ageMs() == 0) {
					deadEntitiesWithCorpse.add(m.entityId());
				}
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
			case BlastWaveEvent m -> pushBounded(pendingAudioBlastWaveEvents, m, MAX_PENDING_EVENTS);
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
			case UavLauncherState m -> {
				if (m.state() == UavLauncherClientState.STATE_DESPAWNED) {
					uavLaunchers.remove(m.launcherId());
				} else {
					UavLauncherClientState existing = uavLaunchers.get(m.launcherId());
					if (existing != null) {
						existing.apply(m, nowNs);
					} else {
						putBounded(uavLaunchers, m.launcherId(), new UavLauncherClientState(m, nowNs), MAX_UAV_LAUNCHERS);
					}
				}
			}
			case UavSpawn m -> {
				putBounded(activeUavs, m.uavId(), new UavClientEntity(m, nowNs), MAX_ACTIVE_UAVS);
				putBounded(uavMetaById, m.uavId(), new UavMeta(m.specId(), m.payloadId()), MAX_UAV_META);
				pushBounded(pendingUavSpawns, m, MAX_PENDING_EVENTS);
				pushBounded(pendingAudioUavSpawns, m, MAX_PENDING_EVENTS);
			}
			case UavStateBatch m -> {
				for (UavStateEntry entry : m.entries()) {
					UavClientEntity uav = activeUavs.get(entry.uavId());
					if (uav != null && uav.applyState(m.serverTick(), entry, nowNs)) {
						pushBounded(ratoDebris, new RatoJettisonDebris(entry), MAX_RATO_DEBRIS);
					}
				}
			}
			case UavDespawn m -> {
				UavClientEntity removed = activeUavs.remove(m.uavId());
				if (removed != null) {
					String pId = !removed.loadedPayloadId().isEmpty() ? removed.loadedPayloadId() : removed.payloadId();
					putBounded(uavMetaById, m.uavId(), new UavMeta(removed.specId(), pId), MAX_UAV_META);
				}
				if (m.warheadDetonated()) {
					pushBounded(pendingDetonationMarkers, new PendingDetonationMarker(m.uavId(), m.pos(), nowMs), MAX_DETONATION_MARKERS);
				}
				FiberFilamentClientState filament = fiberFilaments.get(m.uavId());
				if (filament != null) {
					filament.markSnapped();
				}
				pushBounded(pendingUavDespawns, m, MAX_PENDING_EVENTS);
				pushBounded(pendingAudioUavDespawns, m, MAX_PENDING_EVENTS);
			}
			case GrenadeEvent m -> {
				pushBounded(pendingGrenadeEvents, m, MAX_PENDING_EVENTS);
				pushBounded(pendingAudioGrenadeEvents, m, MAX_PENDING_EVENTS);
				if (m.eventKind() == 2 || m.eventKind() == 3) {
					ActiveGrenade existing = activeGrenades.get(m.grenadeEntityId());
					if (existing != null) {
						existing.apply(m);
					} else {
						putBounded(activeGrenades, m.grenadeEntityId(), new ActiveGrenade(m), MAX_ACTIVE_GRENADES);
					}
				} else if (m.eventKind() == 4 || m.eventKind() == 5) {
					activeGrenades.remove(m.grenadeEntityId());
				}
			}
			case UavDropProjectile m -> {
				pushBounded(pendingUavDropEvents, m, MAX_PENDING_EVENTS);
				pushBounded(pendingAudioUavDropEvents, m, MAX_PENDING_EVENTS);
				if (m.eventKind() == 0) {
					putBounded(activeUavDrops, m.dropId(), new ActiveUavDrop(m), MAX_ACTIVE_UAV_DROPS);
					UavClientEntity sourceUav = activeUavs.get(m.sourceUavId());
					if (sourceUav != null) {
						sourceUav.onDropReleased();
					}
				} else {
					if (m.eventKind() == 1 || m.eventKind() == 2) {
						pushBounded(pendingDetonationMarkers, new PendingDetonationMarker(m.dropId(), m.pos(), nowMs), MAX_DETONATION_MARKERS);
					}
					activeUavDrops.remove(m.dropId());
				}
			}
			case FpvLinkTelemetry m -> {
				latestFpvTelemetry = m;
				if (m.uavId() > 0) {
					UavClientEntity uav = activeUavs.get(m.uavId());
					if (uav != null) {
						uav.applyTelemetry(m);
						String pId = !uav.loadedPayloadId().isEmpty() ? uav.loadedPayloadId() : uav.payloadId();
						putBounded(uavMetaById, m.uavId(), new UavMeta(uav.specId(), pId), MAX_UAV_META);
					}
				}
			}
			case FuelFirePatchSync m -> {
				fuelFirePatches.clear();
				for (FuelFirePatchEntry entry : m.patches()) {
					if (entry.remainingS() > 0.0f) {
						fuelFirePatches.put(entry.patchId(), new ActiveFuelFirePatch(entry));
					}
				}
			}
			case FiberFilamentSync m -> {
				FiberFilamentClientState existing = fiberFilaments.get(m.uavId());
				if (existing != null) {
					existing.apply(m);
				} else {
					putBounded(fiberFilaments, m.uavId(), new FiberFilamentClientState(m), MAX_FIBER_FILAMENTS);
				}
			}
			case Sector0Messages.BenchSnapshot ignored -> { /* Native workbench opt-in. */ }
			case PeerUavVisualSync m -> {
				peerUavVisuals.clear();
				for (PeerUavVisualEntry entry : m.peers()) {
					peerUavVisuals.put(entry.entityId(), entry);
				}
			}
			case MedicalDetailedState m -> {
				latestDetailedMedical = m;
				latestDetailedMedicalReceivedAtNs = nowNs;
				if (localPlayerEntityId != Integer.MIN_VALUE) {
					if (m.lifeState() == LifeStateKind.DEAD) {
						deadEntitiesWithCorpse.add(localPlayerEntityId);
					} else {
						deadEntitiesWithCorpse.remove(localPlayerEntityId);
					}
				}
			}
			case MedicalInspectSnapshot m -> {
				latestInspectSnapshot = m;
				latestInspectSnapshotReceivedAtNs = nowNs;
			}
			case MedicalHoldSync m -> {
				if (m.entityId() == localPlayerEntityId) medicalHold.onSync(m);
			}
			case MedicalSessionAck m -> {
				medicalHold.onAck(m);
				pushBounded(pendingSessionAcks, m, MAX_PENDING_EVENTS);
			}
			case PeerMedicalVisualSync m -> {
				PeerMedicalVisualSync prev = peerMedicalVisuals.put(m.entityId(), m);
				if (m.animKind() == 0) {
					peerMedicalVisualStartNs.remove(m.entityId());
				} else if (prev == null || prev.animKind() != m.animKind()
					|| prev.eventSeq() != m.eventSeq()
					|| !Objects.equals(prev.heldItemId(), m.heldItemId())) {
					peerMedicalVisualStartNs.put(m.entityId(), nowNs);
				}
			}
			case CorpsePostMortemUpdate m -> pushBounded(pendingCorpseUpdates, m, MAX_PENDING_EVENTS);
			case WeaponStateSync m -> weaponState.onWeaponStateSync(m, nowMs);
			case WeaponShotBroadcast m -> {
				pushBounded(pendingWeaponShots, m, MAX_PENDING_EVENTS);
				int bid = ++nextWeaponBulletId;
				ActiveWeaponBullet bullet = new ActiveWeaponBullet(bid, m);
				double[] orig = m.muzzleWorld();
				if (localPlayerEntityId != Integer.MIN_VALUE && m.shooterEntityId() == localPlayerEntityId
					&& weaponState.hasLastMuzzleTransform()) {
					double[] liveLocal = weaponState.lastMuzzleWorldPos();
					double dx = liveLocal[0] - orig[0];
					double dy = liveLocal[1] - orig[1];
					double dz = liveLocal[2] - orig[2];
					if (dx * dx + dy * dy + dz * dz < 3.24) {
						bullet.rebaseVisualOrigin(liveLocal[0], liveLocal[1], liveLocal[2]);
					}
				} else if (m.shooterEntityId() != localPlayerEntityId) {
					double[] live3p = new double[3];
					if (com.sector0.client.weapon.WeaponWorldRenderer.copyLastThirdPersonMuzzle(m.shooterEntityId(), live3p, null)) {
						double dx = live3p[0] - orig[0];
						double dy = live3p[1] - orig[1];
						double dz = live3p[2] - orig[2];
						if (dx * dx + dy * dy + dz * dz < 4.84) {
							bullet.rebaseVisualOrigin(live3p[0], live3p[1], live3p[2]);
						}
					}
				}
				putBounded(activeWeaponBullets, bid, bullet, MAX_WEAPON_BULLETS);
			}
			case WeaponBulletImpact m -> {
				pushBounded(pendingWeaponImpacts, m, MAX_PENDING_EVENTS);
				if (!m.penetrated() || m.materialClass() == 8) {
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
			case PlayerStaminaSync m -> {
				latestStaminaSync = m;
				weaponState.onPlayerStaminaSync(m);
			}
			case PlayerBodyAnimSync m -> playerBodyAnims.put(m.entityId(), m);
			case PlayerVocalEvent m -> pushBounded(pendingVocalEvents, m, MAX_PENDING_EVENTS);
			case PlayerCombatFlinch m -> pushBounded(pendingCombatFlinches, m, MAX_PENDING_EVENTS);
			case PlayerGearSync m -> playerGearByEntity.put(m.entityId(), m);
			case BackpackContentsSync m -> latestBackpackContents = m;
			case ArmorImpactEvent m -> {
				removeNearestWeaponBullet(m.pos(), -1, 8.0);
				pushBounded(pendingArmorImpacts, m, MAX_PENDING_EVENTS);
			}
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
		for (UavLauncherClientState launcher : uavLaunchers.values()) {
			launcher.step(dtSeconds);
		}
		Iterator<RatoJettisonDebris> ratoIt = ratoDebris.iterator();
		while (ratoIt.hasNext()) {
			RatoJettisonDebris d = ratoIt.next();
			d.step(dtSeconds);
			if (d.ageSeconds() >= RATO_DEBRIS_LIFETIME_S) {
				ratoIt.remove();
			}
		}
		Iterator<ActiveGrenade> grenIt = activeGrenades.values().iterator();
		while (grenIt.hasNext()) {
			ActiveGrenade g = grenIt.next();
			g.step(dtSeconds, solidWorld);
			if (g.ageSeconds() >= GRENADE_MAX_AGE_S) {
				grenIt.remove();
			}
		}
		Iterator<ActiveUavDrop> dropIt = activeUavDrops.values().iterator();
		while (dropIt.hasNext()) {
			ActiveUavDrop d = dropIt.next();
			d.step(dtSeconds);
			if (d.ageSeconds() >= UAV_DROP_MAX_AGE_S) {
				dropIt.remove();
			}
		}
		Iterator<ActiveFuelFirePatch> fireIt = fuelFirePatches.values().iterator();
		while (fireIt.hasNext()) {
			ActiveFuelFirePatch fp = fireIt.next();
			fp.step(dtSeconds);
			if (fp.remainingS() <= 0.0f) {
				fireIt.remove();
			}
		}
		Iterator<PendingDetonationMarker> markerIt = pendingDetonationMarkers.iterator();
		while (markerIt.hasNext()) {
			PendingDetonationMarker marker = markerIt.next();
			marker.remainingS -= dtSeconds;
			if (marker.remainingS <= 0.0f) {
				markerIt.remove();
			}
		}
		Iterator<FiberFilamentClientState> fiberIt = fiberFilaments.values().iterator();
		while (fiberIt.hasNext()) {
			FiberFilamentClientState ff = fiberIt.next();
			ff.step(dtSeconds);
			if (ff.snapped() && ff.fadeRemainingS() <= 0.0f) {
				fiberIt.remove();
			}
		}
	}

	public void clear() {
		environmentJoined = false;
		environmentReady = false;
		vehicles.clear();
		ragdollNpcs.clear();
		seatOccupantsByVehicle.clear();
		projectiles.clear();
		smokeClouds.clear();
		decals.clear();
		medicalByEntity.clear();
		medicalReceivedAtNs.clear();
		latestDetailedMedical = null;
		latestDetailedMedicalReceivedAtNs = 0L;
		peerMedicalVisuals.clear();
		peerMedicalVisualStartNs.clear();
		playerBodyAnims.clear();
		latestStaminaSync = null;
		pendingCombatFlinches.clear();
		pendingVocalEvents.clear();
		playerGearByEntity.clear();
		latestBackpackContents = null;
		pendingArmorImpacts.clear();
		latestInspectSnapshot = null;
		latestInspectSnapshotReceivedAtNs = 0L;
		pendingSessionAcks.clear();
		medicalHold.clear();
		pendingCorpseUpdates.clear();
		deadEntitiesWithCorpse.clear();
		pendingRagdolls.clear();
		pendingShotEvents.clear();
		pendingWeaponShots.clear();
		pendingWeaponImpacts.clear();
		pendingWeaponBounces.clear();
		activeWeaponBullets.clear();
		pendingTerminalWeaponBullets.clear();
		nextWeaponBulletId = 0;
		pendingCueEvents.clear();
		pendingBackblastEvents.clear();
		pendingMapTileChunks.clear();
		uavLaunchers.clear();
		activeUavs.clear();
		activeGrenades.clear();
		activeUavDrops.clear();
		ratoDebris.clear();
		fuelFirePatches.clear();
		fiberFilaments.clear();
		peerUavVisuals.clear();
		uavMetaById.clear();
		pendingDetonationMarkers.clear();
		pendingImpactRecords.clear();
		pendingUavSpawns.clear();
		pendingUavDespawns.clear();
		pendingGrenadeEvents.clear();
		pendingUavDropEvents.clear();
		pendingAudioImpactRecords.clear();
		pendingAudioUavSpawns.clear();
		pendingAudioUavDespawns.clear();
		pendingAudioGrenadeEvents.clear();
		pendingAudioUavDropEvents.clear();
		pendingAudioBlastWaveEvents.clear();
		localSeat = null;
		activeXRay = null;
		latestIndirectSolution = null;
		latestTacticalMapSnapshot = null;
		latestSpotFeedback = null;
		latestFpvTelemetry = null;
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

	/** Seconds elapsed since the peer started its current {@link PeerMedicalVisualSync} animation (for 144 Hz 3P sync). */
	public float peerMedicalVisualElapsedSec(int entityId, long nowNs) {
		Long started = peerMedicalVisualStartNs.get(entityId);
		if (started == null || nowNs <= started) {
			return 0.0f;
		}
		return Math.clamp((nowNs - started) * 1.0e-9f, 0.0f, 30.0f);
	}

	public Map<Integer, PeerMedicalVisualSync> peerMedicalVisuals() {
		return Collections.unmodifiableMap(peerMedicalVisuals);
	}

	public Optional<PlayerBodyAnimSync> bodyAnimState(int entityId) {
		return Optional.ofNullable(playerBodyAnims.get(entityId));
	}

	public Optional<PlayerStaminaSync> localStaminaSync() {
		return Optional.ofNullable(latestStaminaSync);
	}

	public List<PlayerCombatFlinch> drainPendingCombatFlinches() {
		return drainQueue(pendingCombatFlinches);
	}

	public List<PlayerVocalEvent> drainPendingVocalEvents() {
		return drainQueue(pendingVocalEvents);
	}

	public Optional<PlayerGearSync> playerGear(int entityId) {
		return Optional.ofNullable(playerGearByEntity.get(entityId));
	}

	public Optional<PlayerGearSync> localPlayerGear() {
		return localPlayerEntityId != Integer.MIN_VALUE
			? Optional.ofNullable(playerGearByEntity.get(localPlayerEntityId))
			: Optional.empty();
	}

	public Optional<BackpackContentsSync> localBackpackContents() {
		return Optional.ofNullable(latestBackpackContents);
	}

	public List<ArmorImpactEvent> drainPendingArmorImpacts() {
		return drainQueue(pendingArmorImpacts);
	}

	public Optional<MedicalInspectSnapshot> latestInspectSnapshot() {
		return Optional.ofNullable(latestInspectSnapshot);
	}

	public void clearInspectSnapshot() {
		this.latestInspectSnapshot = null;
		this.latestInspectSnapshotReceivedAtNs = 0L;
	}

	public long localDetailedMedicalReceivedAtNs() {
		return latestDetailedMedicalReceivedAtNs;
	}

	public long latestInspectSnapshotReceivedAtNs() {
		return latestInspectSnapshotReceivedAtNs;
	}

	public long medicalReceivedAtNs(int entityId) {
		return medicalReceivedAtNs.getOrDefault(entityId, 0L);
	}

	/**
	 * Smoothly extrapolates downed bleedout countdown between server snapshots,
	 * mirroring {@code sector0_medical::damage::step_medical} drain rates ({@code 2.0 / 1.0 / 0.35}).
	 */
	public static float extrapolatedBleedoutS(
		float baseBleedoutS,
		long receivedAtNs,
		boolean hasHeavyBleed,
		boolean hasLightBleed
	) {
		return extrapolatedBleedoutS(baseBleedoutS, receivedAtNs, System.nanoTime(), hasHeavyBleed, hasLightBleed);
	}

	public static float extrapolatedBleedoutS(
		float baseBleedoutS,
		long receivedAtNs,
		long nowNs,
		boolean hasHeavyBleed,
		boolean hasLightBleed
	) {
		if (!Float.isFinite(baseBleedoutS) || baseBleedoutS <= 0.0f) {
			return 0.0f;
		}
		if (receivedAtNs <= 0L || nowNs <= receivedAtNs) {
			return baseBleedoutS;
		}
		float elapsedS = Math.clamp((nowNs - receivedAtNs) * 1e-9f, 0.0f, 3.0f);
		float rate = hasHeavyBleed ? 2.0f : (hasLightBleed ? 1.0f : 0.35f);
		return Math.max(0.0f, baseBleedoutS - elapsedS * rate);
	}

	public float extrapolatedLocalDetailedBleedoutS(long nowNs) {
		MedicalDetailedState det = latestDetailedMedical;
		if (det == null || det.lifeState() != LifeStateKind.DOWNED) {
			return 0.0f;
		}
		return extrapolatedBleedoutForZones(det.bleedoutS(), latestDetailedMedicalReceivedAtNs, nowNs, det.zones());
	}

	public float extrapolatedInspectBleedoutS(int targetKind, int targetId, long nowNs) {
		MedicalInspectSnapshot snap = latestInspectSnapshot;
		if (snap == null || snap.targetKind() != targetKind || snap.targetId() != targetId
			|| snap.lifeState() != LifeStateKind.DOWNED) {
			return 0.0f;
		}
		return extrapolatedBleedoutForZones(snap.bleedoutS(), latestInspectSnapshotReceivedAtNs, nowNs, snap.zones());
	}

	public float extrapolatedLocalMedicalBleedoutS(int entityId, long nowNs) {
		MedicalState med = medicalByEntity.get(entityId);
		if (med == null || med.lifeState() != LifeStateKind.DOWNED) {
			return 0.0f;
		}
		boolean anyBleed = false;
		for (ZoneHealthEntry z : med.zones()) {
			if (z.bleeding()) {
				anyBleed = true;
				break;
			}
		}
		return extrapolatedBleedoutS(med.bleedoutS(), medicalReceivedAtNs(entityId), nowNs, false, anyBleed);
	}

	private static float extrapolatedBleedoutForZones(
		float baseBleedoutS,
		long receivedAtNs,
		long nowNs,
		List<DetailedZoneEntry> zones
	) {
		boolean hasHeavy = false;
		boolean hasLight = false;
		for (DetailedZoneEntry z : zones) {
			for (WoundWireEntry w : z.wounds()) {
				if (w.kind() == MedicalClientState.WOUND_HEAVY_BLEED) {
					hasHeavy = true;
				} else if (w.kind() == MedicalClientState.WOUND_LIGHT_BLEED) {
					hasLight = true;
				}
			}
		}
		return extrapolatedBleedoutS(baseBleedoutS, receivedAtNs, nowNs, hasHeavy, hasLight);
	}

	public MedicalHoldController medicalHold() {
		return medicalHold;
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
		if (pendingImpactRecords.isEmpty()) {
			return List.of();
		}
		List<ProjectileImpact> drained = new ArrayList<>(pendingImpactRecords.size());
		for (RecordedImpact record : pendingImpactRecords) {
			drained.add(record.event());
		}
		pendingImpactRecords.clear();
		return List.copyOf(drained);
	}

	public List<RecordedImpact> drainPendingImpactRecords() {
		return drainQueue(pendingImpactRecords);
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

	public List<ActiveWeaponBullet> drainPendingTerminalWeaponBullets() {
		return drainQueue(pendingTerminalWeaponBullets);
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
			ActiveWeaponBullet removed = activeWeaponBullets.remove(bestKey);
			if (removed != null) {
				removed.snapEndpointForImpact(pos[0], pos[1], pos[2]);
				pushBounded(pendingTerminalWeaponBullets, removed, MAX_PENDING_EVENTS);
			}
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

	public Optional<UavLauncherClientState> uavLauncher(int launcherId) {
		return Optional.ofNullable(uavLaunchers.get(launcherId));
	}

	public Collection<UavLauncherClientState> uavLaunchers() {
		return Collections.unmodifiableCollection(uavLaunchers.values());
	}

	public Optional<UavClientEntity> activeUav(int uavId) {
		return Optional.ofNullable(activeUavs.get(uavId));
	}

	public Collection<UavClientEntity> activeUavs() {
		return Collections.unmodifiableCollection(activeUavs.values());
	}

	public Collection<ActiveGrenade> activeGrenades() {
		return Collections.unmodifiableCollection(activeGrenades.values());
	}

	public Collection<ActiveUavDrop> activeUavDrops() {
		return Collections.unmodifiableCollection(activeUavDrops.values());
	}

	public Collection<RatoJettisonDebris> ratoDebris() {
		return Collections.unmodifiableCollection(ratoDebris);
	}

	public Collection<ActiveFuelFirePatch> fuelFirePatches() {
		return Collections.unmodifiableCollection(fuelFirePatches.values());
	}

	public Collection<FiberFilamentClientState> fiberFilaments() {
		return Collections.unmodifiableCollection(fiberFilaments.values());
	}

	public Optional<PeerUavVisualEntry> peerUavVisual(int entityId) {
		return Optional.ofNullable(peerUavVisuals.get(entityId));
	}

	public Collection<PeerUavVisualEntry> peerUavVisuals() {
		return Collections.unmodifiableCollection(peerUavVisuals.values());
	}

	public Optional<FpvLinkTelemetry> latestFpvTelemetry() {
		return Optional.ofNullable(latestFpvTelemetry);
	}

	public List<UavSpawn> drainPendingUavSpawns() {
		return drainQueue(pendingUavSpawns);
	}

	public List<UavDespawn> drainPendingUavDespawns() {
		return drainQueue(pendingUavDespawns);
	}

	public List<GrenadeEvent> drainPendingGrenadeEvents() {
		return drainQueue(pendingGrenadeEvents);
	}

	public List<UavDropProjectile> drainPendingUavDropEvents() {
		return drainQueue(pendingUavDropEvents);
	}

	public List<UavSpawn> drainPendingAudioUavSpawns() {
		return drainQueue(pendingAudioUavSpawns);
	}

	public List<UavDespawn> drainPendingAudioUavDespawns() {
		return drainQueue(pendingAudioUavDespawns);
	}

	public List<GrenadeEvent> drainPendingAudioGrenadeEvents() {
		return drainQueue(pendingAudioGrenadeEvents);
	}

	public List<UavDropProjectile> drainPendingAudioUavDropEvents() {
		return drainQueue(pendingAudioUavDropEvents);
	}

	public List<BlastWaveEvent> drainPendingAudioBlastWaveEvents() {
		return drainQueue(pendingAudioBlastWaveEvents);
	}

	public List<RecordedImpact> drainPendingAudioImpactRecords() {
		return drainQueue(pendingAudioImpactRecords);
	}

	public String uavSpecIdOrEmpty(int uavId) {
		UavMeta meta = uavMetaById.get(uavId);
		if (meta != null && meta.specId() != null) {
			return meta.specId();
		}
		UavClientEntity live = activeUavs.get(uavId);
		return live != null ? live.specId() : "";
	}

	public String uavPayloadIdOrEmpty(int uavId) {
		UavMeta meta = uavMetaById.get(uavId);
		if (meta != null && meta.payloadId() != null) {
			return meta.payloadId();
		}
		UavClientEntity live = activeUavs.get(uavId);
		if (live == null) {
			return "";
		}
		return !live.loadedPayloadId().isEmpty() ? live.loadedPayloadId() : live.payloadId();
	}

	public boolean tryConsumeMatchingUavOrDropDetonation(RecordedImpact recorded) {
		if (recorded == null || recorded.spawnedBallistic()) {
			return false;
		}
		ProjectileImpact impact = recorded.event();
		if (impact.tntEqKg() <= 0.0f || impact.hitVehicleId().isEmpty()) {
			return false;
		}
		double[] pos = impact.pos();
		Iterator<PendingDetonationMarker> it = pendingDetonationMarkers.iterator();
		while (it.hasNext()) {
			PendingDetonationMarker marker = it.next();
			if (marker.remainingS <= 0.0f) {
				it.remove();
				continue;
			}
			if (marker.id != impact.projectileId()) {
				continue;
			}
			long dtMs = Math.abs(recorded.arrivalMs() - marker.arrivalMs);
			if (dtMs > DETONATION_DEDUP_WINDOW_MS) {
				continue;
			}
			double dx = pos[0] - marker.x;
			double dy = pos[1] - marker.y;
			double dz = pos[2] - marker.z;
			double distSq = dx * dx + dy * dy + dz * dz;
			if (Double.isFinite(distSq) && distSq <= DETONATION_DEDUP_MAX_DIST_SQ_M) {
				it.remove();
				return true;
			}
		}
		return false;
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
