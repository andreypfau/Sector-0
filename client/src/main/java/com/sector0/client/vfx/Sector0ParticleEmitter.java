package com.sector0.client.vfx;

import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec.ExhaustDef;
import com.sector0.client.model.VehicleSpec.TrackSideDef;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WeaponRole;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.CorpseRagdoll;
import com.sector0.client.protocol.Sector0Messages.ModuleStatusEntry;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.render.Sector0WorldRenderer.LevelSolidBlockQuery;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.DetachedTurretSim;
import com.sector0.client.state.VehicleClientEntity;
import java.util.List;
import java.util.Objects;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.core.BlockPos;
import net.minecraft.core.particles.BlockParticleOption;
import net.minecraft.core.particles.DustParticleOptions;
import net.minecraft.core.particles.ParticleTypes;
import net.minecraft.tags.BlockTags;
import net.minecraft.world.level.block.state.BlockState;
import org.joml.Vector3f;

/**
 * Client-tick VFX driver spawning block-aware track dust/mud/sparks, turbine exhaust smoke,
 * cannon muzzle blast rings, 3D shell casings, overheat wisps, fire/blowout flames, and ragdolls.
 */
public final class Sector0ParticleEmitter {
	private static final float TICK_DT_S = 0.05f;
	private static final DustParticleOptions SAND_DUST = new DustParticleOptions(0xFFD8C288, 1.35f);
	private static final DustParticleOptions MUD_DUST = new DustParticleOptions(0xFF5A412B, 1.25f);
	private static final DustParticleOptions STONE_DUST = new DustParticleOptions(0xFF8B8E92, 1.05f);

	private final ClientWorldState worldState;
	private final VehicleAssetRegistry assets;
	private final ShellCasingPool casingPool;
	private final CorpseRagdollPool ragdollPool;
	private final MuzzleBlastPool muzzleBlastPool;
	private final java.util.Map<Integer, Float> prevVelYByVehicle = new java.util.HashMap<>();
	private long tickCounter;

	public Sector0ParticleEmitter(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		ShellCasingPool casingPool,
		CorpseRagdollPool ragdollPool
	) {
		this(worldState, assets, casingPool, ragdollPool, new MuzzleBlastPool());
	}

	public Sector0ParticleEmitter(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		ShellCasingPool casingPool,
		CorpseRagdollPool ragdollPool,
		MuzzleBlastPool muzzleBlastPool
	) {
		this.worldState = Objects.requireNonNull(worldState, "worldState");
		this.assets = Objects.requireNonNull(assets, "assets");
		this.casingPool = Objects.requireNonNull(casingPool, "casingPool");
		this.ragdollPool = Objects.requireNonNull(ragdollPool, "ragdollPool");
		this.muzzleBlastPool = Objects.requireNonNull(muzzleBlastPool, "muzzleBlastPool");
	}

	public void tick(ClientLevel level) {
		Objects.requireNonNull(level, "level");
		tickCounter++;
		long nowMs = System.currentTimeMillis();
		LevelSolidBlockQuery solidQuery = new LevelSolidBlockQuery(level);

		// Advance existing transient flashes/sparks before spawning this tick's fresh ones so they keep full lifetime.
		muzzleBlastPool.step(TICK_DT_S);

		for (ProjectileSpawn shot : worldState.drainPendingShotEvents()) {
			handleShot(level, shot, nowMs, solidQuery);
		}
		for (ProjectileImpact impact : worldState.drainPendingImpactEvents()) {
			handleImpact(level, impact, solidQuery);
		}
		for (CorpseRagdoll ragdoll : worldState.drainPendingRagdolls()) {
			ragdollPool.spawn(ragdoll).ifPresent(worldState::addDecal);
		}

		for (VehicleClientEntity entity : worldState.vehicles()) {
			tickVehicleParticles(level, entity, nowMs);
		}
		prevVelYByVehicle.keySet().removeIf(id -> worldState.vehicle(id).isEmpty());

		casingPool.step(TICK_DT_S, solidQuery);
		ragdollPool.step(TICK_DT_S, solidQuery);
	}

	/**
	 * Resolves the bone space for casing ejection. Main cannons eject from the turret roof/bustle port
	 * ({@code turret_shell} -> {@code turret} -> {@code hull}) rather than the pitching {@code barrel} bone.
	 */
	public static String resolveCasingEjectBone(WeaponDef weapon, InterpolatedVehiclePose interp) {
		Objects.requireNonNull(weapon, "weapon");
		Objects.requireNonNull(interp, "interp");
		if (weapon.role() == WeaponRole.MAIN_CANNON) {
			if (interp.hullBones().containsKey("turret_shell")) {
				return "turret_shell";
			}
			if (interp.hullBones().containsKey("turret")) {
				return "turret";
			}
			if (interp.hullBones().containsKey("hull")) {
				return "hull";
			}
		}
		return weapon.parentBone();
	}

	private void handleShot(ClientLevel level, ProjectileSpawn shot, long nowMs, LevelSolidBlockQuery solidQuery) {
		VehicleClientEntity owner = worldState.vehicle(shot.ownerVehicleId()).orElse(null);
		WeaponDef matchedWeapon = null;
		if (owner != null) {
			VehicleAssets va = assets.get(owner.specId());
			for (WeaponDef weapon : va.spec().weapons()) {
				if (weapon.ammoIds().contains(shot.shellId())) {
					matchedWeapon = weapon;
					break;
				}
			}
			if (matchedWeapon != null && matchedWeapon.casingEjectPos() != null && matchedWeapon.casingEjectDir() != null) {
				InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePose(owner, va, nowMs);
				String ejectBone = resolveCasingEjectBone(matchedWeapon, interp);
				double[] pos = interp.toWorldPoint(ejectBone, matchedWeapon.casingEjectPos(), 2.45f);
				float[] dir = interp.toWorldDirection(ejectBone, matchedWeapon.casingEjectDir());
				float[] vel = owner.currState().vel();
				float ejectSpeed = shot.caliberMm() >= 40.0f ? 3.8f : 4.6f;
				float jitter = (((tickCounter * 31L + shot.projectileId()) % 11) - 5) * 0.08f;
				casingPool.spawn(
					pos[0], pos[1], pos[2],
					vel[0] * 0.35f + dir[0] * ejectSpeed + jitter,
					vel[1] * 0.35f + dir[1] * ejectSpeed + 0.8f,
					vel[2] * 0.35f + dir[2] * ejectSpeed - jitter,
					shot.caliberMm()
				);
			}
		}

		muzzleBlastPool.onProjectileSpawn(shot, solidQuery);

		double[] origin = shot.origin();
		float[] svel = shot.velocity();
		boolean mainCannon = shot.caliberMm() >= 100.0f
			|| (matchedWeapon != null && matchedWeapon.role() == WeaponRole.MAIN_CANNON);
		if (mainCannon) {
			emitMuzzleBlastRing(level, origin, svel);
		} else {
			level.addParticle(ParticleTypes.SMOKE, origin[0], origin[1], origin[2], 0.0, 0.04, 0.0);
			level.addParticle(ParticleTypes.SMALL_FLAME, origin[0], origin[1], origin[2], 0.0, 0.01, 0.0);
		}
	}

	private void emitMuzzleBlastRing(ClientLevel level, double[] origin, float[] svel) {
		Vector3f dir = new Vector3f(svel[0], svel[1], svel[2]);
		if (dir.lengthSquared() < 1e-4f) {
			dir.set(0.0f, 0.0f, -1.0f);
		} else {
			dir.normalize();
		}
		Vector3f refUp = Math.abs(dir.y) > 0.95f ? new Vector3f(0.0f, 0.0f, 1.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f right = dir.cross(refUp, new Vector3f()).normalize();
		Vector3f up = right.cross(dir, new Vector3f()).normalize();

		for (int i = 0; i < 14; i++) {
			double theta = (2.0 * Math.PI * i) / 14.0;
			float c = (float) Math.cos(theta);
			float s = (float) Math.sin(theta);
			double rx = (right.x * c + up.x * s) * 0.32 + dir.x * 0.14;
			double ry = (right.y * c + up.y * s) * 0.32 + dir.y * 0.14;
			double rz = (right.z * c + up.z * s) * 0.32 + dir.z * 0.14;
			level.addParticle(
				i % 3 == 0 ? ParticleTypes.CLOUD : ParticleTypes.CAMPFIRE_COSY_SMOKE,
				origin[0], origin[1], origin[2], rx, ry + 0.03, rz
			);
		}
		for (int i = 0; i < 4; i++) {
			level.addParticle(
				ParticleTypes.FLAME,
				origin[0] + dir.x * 0.25,
				origin[1] + dir.y * 0.25,
				origin[2] + dir.z * 0.25,
				dir.x * 0.22, dir.y * 0.22 + 0.02, dir.z * 0.22
			);
		}
		BlockPos.MutableBlockPos cursor = new BlockPos.MutableBlockPos();
		for (int dy = 1; dy <= 4; dy++) {
			cursor.set(Math.floor(origin[0]), Math.floor(origin[1]) - dy, Math.floor(origin[2]));
			BlockState ground = level.getBlockState(cursor);
			if (!ground.isAir()) {
				double gy = cursor.getY() + 1.05;
				DustParticleOptions blastDust = ground.is(BlockTags.SAND)
					? SAND_DUST
					: ((ground.is(BlockTags.MUD) || ground.is(BlockTags.DIRT)) ? MUD_DUST : STONE_DUST);
				// 18 radial low-hugging dust puffs + debris bursts shooting outward along ground shockwave.
				for (int i = 0; i < 18; i++) {
					double theta = (2.0 * Math.PI * i) / 18.0;
					double cos = Math.cos(theta);
					double sin = Math.sin(theta);
					double startX = origin[0] + cos * 0.85;
					double startZ = origin[2] + sin * 0.85;
					level.addParticle(
						i % 3 == 0 ? ParticleTypes.CAMPFIRE_COSY_SMOKE : blastDust,
						startX, gy + 0.05, startZ,
						cos * 0.42, 0.04 + (i % 3) * 0.02, sin * 0.42
					);
					if ((i & 1) == 0) {
						level.addParticle(
							new BlockParticleOption(ParticleTypes.BLOCK, ground),
							startX, gy + 0.06, startZ,
							cos * 0.34, 0.14, sin * 0.34
						);
					}
				}
				break;
			}
		}
	}

	private void handleImpact(ClientLevel level, ProjectileImpact impact, LevelSolidBlockQuery solidQuery) {
		muzzleBlastPool.onProjectileImpact(impact, solidQuery);
		double[] pos = impact.pos();
		float[] n = impact.normal();
		switch (impact.kind()) {
			case TERRAIN_BLAST -> {
				level.addParticle(ParticleTypes.EXPLOSION, pos[0], pos[1], pos[2], 0.0, 0.0, 0.0);
				BlockState hit = level.getBlockState(BlockPos.containing(pos[0] - n[0] * 0.3, pos[1] - n[1] * 0.3, pos[2] - n[2] * 0.3));
				for (int i = 0; i < 10; i++) {
					double theta = (2.0 * Math.PI * i) / 10.0;
					double vx = n[0] * 0.18 + Math.cos(theta) * 0.22;
					double vy = Math.max(0.08, n[1] * 0.25 + 0.15);
					double vz = n[2] * 0.18 + Math.sin(theta) * 0.22;
					if (!hit.isAir()) {
						level.addParticle(new BlockParticleOption(ParticleTypes.BLOCK, hit), pos[0], pos[1], pos[2], vx, vy, vz);
					}
					level.addParticle(ParticleTypes.LARGE_SMOKE, pos[0], pos[1], pos[2], vx * 0.5, vy * 0.6, vz * 0.5);
				}
			}
			case PENETRATION, BLOWOUT, TURRET_TOSS -> {
				for (int i = 0; i < 8; i++) {
					double theta = (2.0 * Math.PI * i) / 8.0;
					level.addParticle(
						i % 2 == 0 ? ParticleTypes.ELECTRIC_SPARK : ParticleTypes.FLAME,
						pos[0], pos[1], pos[2],
						n[0] * 0.2 + Math.cos(theta) * 0.15,
						n[1] * 0.2 + 0.12,
						n[2] * 0.2 + Math.sin(theta) * 0.15
					);
				}
				level.addParticle(ParticleTypes.LARGE_SMOKE, pos[0], pos[1], pos[2], n[0] * 0.08, 0.12, n[2] * 0.08);
			}
			case RICOCHET, NON_PENETRATION -> {
				for (int i = 0; i < 6; i++) {
					double theta = (2.0 * Math.PI * i) / 6.0;
					level.addParticle(
						ParticleTypes.ELECTRIC_SPARK,
						pos[0], pos[1], pos[2],
						n[0] * 0.24 + Math.cos(theta) * 0.18,
						n[1] * 0.24 + 0.1,
						n[2] * 0.24 + Math.sin(theta) * 0.18
					);
				}
			}
		}
	}

	private void tickVehicleParticles(ClientLevel level, VehicleClientEntity entity, long nowMs) {
		VehicleAssets va = assets.get(entity.specId());
		VehicleState curr = entity.currState();
		InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePose(entity, va, nowMs);

		float[] vel = curr.vel();
		double speedMps = Math.hypot(vel[0], vel[2]);
		float prevVy = prevVelYByVehicle.getOrDefault(entity.vehicleId(), vel[1]);
		prevVelYByVehicle.put(entity.vehicleId(), vel[1]);
		if (prevVy < -2.1f && vel[1] > -0.6f) {
			emitLandingDustBurst(level, va.spec().tracksLeft(), interp, curr.leftWheelOffsets());
			emitLandingDustBurst(level, va.spec().tracksRight(), interp, curr.rightWheelOffsets());
		}
		emitTrackSideParticles(level, va.spec().tracksLeft(), interp, curr.leftWheelOffsets(), curr.leftSlip(), speedMps);
		emitTrackSideParticles(level, va.spec().tracksRight(), interp, curr.rightWheelOffsets(), curr.rightSlip(), speedMps);

		boolean engineDisabled = (curr.flags() & Sector0Flags.FLAG_ENGINE_DISABLED) != 0
			|| findModuleHp(curr.moduleHealth(), "engine") < 0.5f;
		if (!entity.isKnockedOut()) {
			emitExhaustSmoke(level, va.spec().exhausts(), interp, curr.engineRpm(), engineDisabled);
		} else {
			emitKnockedOutWreckSmoke(level, entity, interp);
		}

		float[] heats = curr.barrelHeat();
		List<WeaponDef> weapons = va.spec().weapons();
		for (int i = 0; i < weapons.size() && i < heats.length; i++) {
			if (heats[i] > 0.55f && ((tickCounter + i) % 3 == 0)) {
				WeaponDef w = weapons.get(i);
				double[] muzzle = interp.toWorldPoint(w.parentBone(), w.muzzlePos(), 1.8f);
				level.addParticle(ParticleTypes.SMOKE, muzzle[0], muzzle[1] + 0.05, muzzle[2], 0.0, 0.045, 0.0);
			}
		}

		if ((curr.flags() & Sector0Flags.FLAG_FIRE_ACTIVE) != 0) {
			double[] deck = interp.toWorldPoint("engine_deck", new float[] {0.0f, 27.0f, 48.0f}, 1.7f);
			for (int i = 0; i < 2; i++) {
				double ox = (((tickCounter + i) % 5) - 2) * 0.25;
				double oz = (((tickCounter * 3 + i) % 5) - 2) * 0.25;
				level.addParticle(ParticleTypes.FLAME, deck[0] + ox, deck[1], deck[2] + oz, 0.0, 0.09, 0.0);
			}
			level.addParticle(ParticleTypes.LARGE_SMOKE, deck[0], deck[1] + 0.2, deck[2], 0.0, 0.14, 0.0);
		}

		if ((curr.flags() & Sector0Flags.FLAG_BLOWOUT_VENTING) != 0) {
			double[] vent = resolveBlowoutOrigin(entity, interp);
			muzzleBlastPool.refreshBlowoutJet(entity.vehicleId(), vent[0], vent[1], vent[2]);
			for (int i = 0; i < 4; i++) {
				double ox = (((tickCounter * 7 + i) % 5) - 2) * 0.18;
				double oz = (((tickCounter * 11 + i) % 5) - 2) * 0.18;
				level.addParticle(ParticleTypes.FLAME, vent[0] + ox, vent[1], vent[2] + oz, 0.0, 0.52 + i * 0.11, 0.0);
			}
			level.addParticle(ParticleTypes.CAMPFIRE_SIGNAL_SMOKE, vent[0], vent[1] + 0.4, vent[2], 0.0, 0.28, 0.0);
		}
	}

	private void emitTrackSideParticles(
		ClientLevel level,
		TrackSideDef side,
		InterpolatedVehiclePose interp,
		float[] wheelOffsets,
		float slip,
		double speedMps
	) {
		float absSlip = Math.abs(slip);
		if (speedMps < 0.65 && absSlip < 0.16f) {
			return;
		}
		List<float[]> centers = side.roadwheelCenters();
		if (centers.isEmpty()) {
			return;
		}
		float[] rearDir = interp.toWorldDirection(side.rootBone(), new float[] {0.0f, 0.25f, slip >= 0.0f ? 1.0f : -1.0f});
		boolean heavySpin = absSlip > 0.35f;
		int count = heavySpin ? 4 : (speedMps > 5.0 ? 2 : 1);
		for (int k = 0; k < count; k++) {
			int idx = (int) ((tickCounter + k * 2L) % centers.size());
			float[] c = centers.get(idx);
			float off = idx < wheelOffsets.length ? wheelOffsets[idx] : 0.0f;
			double[] pt = interp.toWorldPoint(
				side.rootBone(),
				new float[] {c[0], c[1] + off - side.roadwheelRadius(), c[2]},
				0.2f
			);
			BlockState ground = findGroundBlock(level, pt[0], pt[1], pt[2]);
			if (ground == null) {
				continue;
			}
			float kick = heavySpin ? (0.14f + Math.min(absSlip, 1.0f) * 0.22f) : 0.04f;
			double vx = rearDir[0] * kick + (((tickCounter + idx + k) % 5) - 2) * 0.035;
			double vy = 0.08 + Math.min(speedMps * 0.012, 0.18) + (heavySpin ? 0.12 : 0.0);
			double vz = rearDir[2] * kick + (((tickCounter * 3 + idx + k) % 5) - 2) * 0.035;

			if (ground.is(BlockTags.SNOW)) {
				level.addParticle(ParticleTypes.SNOWFLAKE, pt[0], pt[1] + 0.08, pt[2], vx, vy, vz);
				level.addParticle(new BlockParticleOption(ParticleTypes.BLOCK, ground), pt[0], pt[1] + 0.06, pt[2], vx, vy, vz);
			} else if (ground.is(BlockTags.SAND)) {
				level.addParticle(SAND_DUST, pt[0], pt[1] + 0.1, pt[2], vx, vy, vz);
				level.addParticle(new BlockParticleOption(ParticleTypes.BLOCK, ground), pt[0], pt[1] + 0.06, pt[2], vx, vy, vz);
			} else if (ground.is(BlockTags.MUD) || ground.is(BlockTags.DIRT)) {
				level.addParticle(MUD_DUST, pt[0], pt[1] + 0.1, pt[2], vx, vy, vz);
				level.addParticle(new BlockParticleOption(ParticleTypes.BLOCK, ground), pt[0], pt[1] + 0.06, pt[2], vx * 1.25, vy * 1.15, vz * 1.25);
				if (heavySpin && (k & 1) == 0) {
					level.addParticle(ParticleTypes.CAMPFIRE_COSY_SMOKE, pt[0], pt[1] + 0.16, pt[2], vx * 0.45, 0.06, vz * 0.45);
				}
			} else {
				level.addParticle(STONE_DUST, pt[0], pt[1] + 0.08, pt[2], vx, vy * 0.8, vz);
				if (absSlip > 0.25f) {
					level.addParticle(ParticleTypes.ELECTRIC_SPARK, pt[0], pt[1] + 0.06, pt[2], vx * 2.0, vy * 1.3, vz * 2.0);
					level.addParticle(new BlockParticleOption(ParticleTypes.BLOCK, ground), pt[0], pt[1] + 0.06, pt[2], vx * 1.1, vy, vz * 1.1);
				}
			}
		}
	}

	private void emitLandingDustBurst(
		ClientLevel level,
		TrackSideDef side,
		InterpolatedVehiclePose interp,
		float[] wheelOffsets
	) {
		List<float[]> centers = side.roadwheelCenters();
		if (centers.isEmpty()) {
			return;
		}
		for (int i = 0; i < centers.size(); i += 2) {
			float[] c = centers.get(i);
			float off = i < wheelOffsets.length ? wheelOffsets[i] : 0.0f;
			double[] pt = interp.toWorldPoint(
				side.rootBone(),
				new float[] {c[0], c[1] + off - side.roadwheelRadius(), c[2]},
				0.2f
			);
			BlockState ground = findGroundBlock(level, pt[0], pt[1], pt[2]);
			if (ground == null) {
				continue;
			}
			double sideKick = c[0] >= 0.0f ? -0.14 : 0.14;
			level.addParticle(ParticleTypes.CAMPFIRE_COSY_SMOKE, pt[0], pt[1] + 0.1, pt[2], sideKick, 0.05, 0.0);
			level.addParticle(new BlockParticleOption(ParticleTypes.BLOCK, ground), pt[0], pt[1] + 0.08, pt[2], sideKick * 1.2, 0.14, 0.0);
		}
	}

	private void emitExhaustSmoke(
		ClientLevel level,
		List<ExhaustDef> exhausts,
		InterpolatedVehiclePose interp,
		float engineRpm,
		boolean engineDamaged
	) {
		if (exhausts.isEmpty()) {
			return;
		}
		float rpmNorm = Math.clamp(engineRpm / 3000.0f, 0.1f, 1.0f);
		int interval = engineDamaged ? 1 : (rpmNorm > 0.55f ? 1 : 2);
		if ((tickCounter % interval) != 0) {
			return;
		}
		for (ExhaustDef ex : exhausts) {
			double[] pos = interp.toWorldPoint(ex.parentBone(), ex.pos(), 1.2f);
			float[] dir = interp.toWorldDirection(ex.parentBone(), ex.dir());
			float speed = 0.08f + rpmNorm * 0.14f;
			level.addParticle(
				engineDamaged ? ParticleTypes.LARGE_SMOKE : ParticleTypes.SMOKE,
				pos[0], pos[1], pos[2],
				dir[0] * speed, dir[1] * speed + 0.04, dir[2] * speed
			);
			if (!engineDamaged && rpmNorm > 0.72f && (tickCounter % 2 == 0)) {
				level.addParticle(
					ParticleTypes.WHITE_SMOKE,
					pos[0], pos[1], pos[2],
					dir[0] * speed * 1.1, dir[1] * speed + 0.05, dir[2] * speed * 1.1
				);
			}
		}
	}

	private void emitKnockedOutWreckSmoke(
		ClientLevel level,
		VehicleClientEntity entity,
		InterpolatedVehiclePose interp
	) {
		long phase = tickCounter + entity.vehicleId() * 5L;
		if ((phase % 2) == 0) {
			double[] ring = interp.toWorldPoint("hull_body", new float[] {0.0f, 25.0f, 0.0f}, 1.6f);
			double ox = (((phase * 3L) % 7) - 3) * 0.16;
			double oz = (((phase * 5L) % 7) - 3) * 0.16;
			level.addParticle(
				(phase % 4) == 0 ? ParticleTypes.CAMPFIRE_COSY_SMOKE : ParticleTypes.LARGE_SMOKE,
				ring[0] + ox, ring[1] + 0.15, ring[2] + oz,
				ox * 0.04, 0.09, oz * 0.04
			);
		}
		if ((phase % 7) == 0) {
			double[] deck = interp.toWorldPoint("hull_body", new float[] {0.0f, 25.0f, 20.0f}, 1.6f);
			double ox = (((phase * 7L) % 5) - 2) * 0.22;
			double oz = (((phase * 11L) % 5) - 2) * 0.22;
			level.addParticle(
				(phase % 14) == 0 ? ParticleTypes.LAVA : ParticleTypes.FLAME,
				deck[0] + ox, deck[1] + 0.10, deck[2] + oz,
				ox * 0.05, 0.11, oz * 0.05
			);
		}
	}

	private static double[] resolveBlowoutOrigin(VehicleClientEntity entity, InterpolatedVehiclePose interp) {
		DetachedTurretSim detached = entity.detachedTurretSim().orElse(null);
		if (detached != null) {
			return new double[] {detached.x(), detached.y() + 0.85, detached.z()};
		}
		return interp.toWorldPoint("bustle", new float[] {0.0f, 38.9f, 28.8f}, 2.45f);
	}

	private static BlockState findGroundBlock(ClientLevel level, double x, double y, double z) {
		BlockPos pos = BlockPos.containing(x, y - 0.25, z);
		BlockState state = level.getBlockState(pos);
		if (!state.isAir()) {
			return state;
		}
		BlockState below = level.getBlockState(pos.below());
		return below.isAir() ? null : below;
	}

	private static float findModuleHp(List<ModuleStatusEntry> modules, String id) {
		for (ModuleStatusEntry m : modules) {
			if (m.id().equals(id)) {
				return m.destroyed() ? 0.0f : m.hpRatio();
			}
		}
		return 1.0f;
	}
}
