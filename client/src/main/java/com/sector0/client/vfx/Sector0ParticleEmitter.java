package com.sector0.client.vfx;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.OpticsState;
import com.sector0.client.input.VehicleCollisionHelper;
import com.sector0.client.input.VehicleCollisionHelper.WorldObb;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.vfx.MuzzleBlastPool.SpriteKind;
import java.util.ArrayList;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ArmorPlateDef;
import com.sector0.client.model.VehicleSpec.ChassisKind;
import com.sector0.client.model.VehicleSpec.EngineKind;
import com.sector0.client.model.VehicleSpec.ExhaustDef;
import com.sector0.client.model.VehicleSpec.ModuleDef;
import com.sector0.client.model.VehicleSpec.ModuleKind;
import com.sector0.client.model.VehicleSpec.NationId;
import com.sector0.client.model.VehicleSpec.TrackSideDef;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WeaponRole;
import com.sector0.client.model.VehicleSpec.WheelDef;
import com.sector0.client.model.VehicleSpec.WheelSide;
import com.sector0.client.model.VehicleSpec.WheeledChassisDef;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.BackblastEvent;
import com.sector0.client.protocol.Sector0Messages.CorpsePostMortemUpdate;
import com.sector0.client.protocol.Sector0Messages.CorpseRagdoll;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.GrenadeEvent;
import com.sector0.client.protocol.Sector0Messages.ModuleStatusEntry;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.protocol.Sector0Messages.UavDespawn;
import com.sector0.client.protocol.Sector0Messages.UavDropProjectile;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.UavSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleCue;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.radio.RadioInteractionResolver;
import com.sector0.client.render.Sector0AtmosphereBridge;
import com.sector0.client.render.Sector0AtmosphereState;
import com.sector0.client.render.Sector0ShaderBridge;
import com.sector0.client.render.Sector0ShaderConfig;
import com.sector0.client.render.Sector0WaterRenderer;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.render.Sector0WorldRenderer.LevelSolidBlockQuery;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.ActiveFuelFirePatch;
import com.sector0.client.state.ClientWorldState.RecordedImpact;
import com.sector0.client.state.ClientWorldState.UavClientEntity;
import com.sector0.client.state.ClientWorldState.UavLauncherClientState;
import com.sector0.client.state.DetachedTurretSim;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.PeerMedicalVisualSync;
import com.sector0.client.state.VehicleClientEntity;
import com.sector0.client.uav.UavAssetRegistry;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import java.util.Set;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.player.AbstractClientPlayer;
import net.minecraft.client.resources.DefaultPlayerSkin;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.tags.BlockTags;
import net.minecraft.tags.FluidTags;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.player.PlayerModelType;
import net.minecraft.world.entity.player.PlayerSkin;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;
import org.joml.Vector3f;

/**
 * Client-tick VFX driver spawning 100% custom GPU volumetric smoke, exhaust, fire, dust clouds,
 * tumbling 3D dirt/mud/sand clods, free-oriented diagonal fading track treads, 3D shell casings,
 * ragdolls, and dynamic off-road lower-tank dirt accumulation.
 */
public final class Sector0ParticleEmitter {
	private static final float TICK_DT_S = 0.05f;
	private static final double TRACK_STAMP_STEP_M = 0.55;
	private static final double TRACK_TELEPORT_RESET_M = 4.0;

	private record TerrainProfile(
		int treadRgb,
		float treadAlpha,
		int dustRgb,
		int clodRgb,
		int clodAltRgb,
		int dirtTintRgb,
		float dirtMult,
		boolean markable,
		boolean sparkable
	) {
	}

	private record GroundSample(BlockPos pos, BlockState state, TerrainProfile profile) {
		double surfaceY() {
			return (double) pos.getY() + 1.0;
		}
	}

	private static final TerrainProfile PROF_MUD = new TerrainProfile(
		0x281B10, 0.80f, 0x4E3824, 0x3C2A1A, 0x2F2014, 0x2B1D11, 1.75f, true, false
	);
	private static final TerrainProfile PROF_DIRT = new TerrainProfile(
		0x362617, 0.74f, 0x624A32, 0x523A24, 0x422E1C, 0x3A2816, 1.25f, true, false
	);
	private static final TerrainProfile PROF_GRASS = new TerrainProfile(
		0x362617, 0.68f, 0x604932, 0x4E3722, 0x4C6830, 0x3B2917, 1.15f, true, false
	);
	private static final TerrainProfile PROF_SAND = new TerrainProfile(
		0x9A8252, 0.72f, 0xD6BF86, 0xCBB27A, 0xB89E66, 0xC9B07A, 1.05f, true, false
	);
	private static final TerrainProfile PROF_SNOW = new TerrainProfile(
		0x9EB2C2, 0.72f, 0xE2EEF8, 0xDCE8F2, 0xC6D8E6, 0xDCE6EE, 0.95f, true, false
	);
	private static final TerrainProfile PROF_GRAVEL = new TerrainProfile(
		0x504B46, 0.62f, 0x8A857E, 0x6E6A66, 0x595652, 0x5C554C, 0.65f, true, false
	);
	private static final TerrainProfile PROF_STONE = new TerrainProfile(
		0x000000, 0.0f, 0x8C9096, 0x74787E, 0x5E6268, 0x000000, 0.0f, false, true
	);

	public record ExhaustStyle(
		int startRgb,
		int endRgb,
		float alpha,
		float startRadiusM,
		float endRadiusM,
		float lifetimeS,
		boolean hotThermal
	) {
	}

	private final ClientWorldState worldState;
	private final VehicleAssetRegistry assets;
	private final ShellCasingPool casingPool;
	private final HumanoidRagdollSolver ragdollSolver;
	private final MuzzleBlastPool muzzleBlastPool;
	private final RagdollNpcManager ragdollNpcManager;
	private final RadioClientState radioClientState;
	private final Map<Integer, Float> prevVelYByVehicle = new HashMap<>();
	private final Map<Integer, Float> prevRpmByVehicle = new HashMap<>();
	private final Map<Integer, Float> boreSmokeRemainingByVehicle = new HashMap<>();
	private final Map<Integer, Float> rcwsSmokeRemainingByVehicle = new HashMap<>();
	private final Map<Integer, Integer> prevBrokenTracksByVehicle = new HashMap<>();
	private final Map<Integer, Long> prevDestroyedDecoMaskByVehicle = new HashMap<>();
	private final Map<Long, double[]> lastTrackStampByKey = new HashMap<>();
	private final Map<Integer, Integer> prevLauncherStateById = new HashMap<>();
	private final Sector0AmbientVfxController ambientVfxController = new Sector0AmbientVfxController();
	private final List<double[]> scratchFireOrigins = new ArrayList<>(16);
	private long tickCounter;
	private int rngCounter;
	private int trackStampSeq;

	public Sector0ParticleEmitter(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		ShellCasingPool casingPool,
		HumanoidRagdollSolver ragdollSolver
	) {
		this(worldState, assets, casingPool, ragdollSolver, new MuzzleBlastPool());
	}

	public Sector0ParticleEmitter(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		ShellCasingPool casingPool,
		HumanoidRagdollSolver ragdollSolver,
		MuzzleBlastPool muzzleBlastPool
	) {
		this(worldState, assets, casingPool, ragdollSolver, muzzleBlastPool, null, null);
	}

	public Sector0ParticleEmitter(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		ShellCasingPool casingPool,
		HumanoidRagdollSolver ragdollSolver,
		MuzzleBlastPool muzzleBlastPool,
		RagdollNpcManager ragdollNpcManager
	) {
		this(worldState, assets, casingPool, ragdollSolver, muzzleBlastPool, ragdollNpcManager, null);
	}

	public Sector0ParticleEmitter(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		ShellCasingPool casingPool,
		HumanoidRagdollSolver ragdollSolver,
		MuzzleBlastPool muzzleBlastPool,
		RagdollNpcManager ragdollNpcManager,
		RadioClientState radioClientState
	) {
		this.worldState = Objects.requireNonNull(worldState, "worldState");
		this.assets = Objects.requireNonNull(assets, "assets");
		this.casingPool = Objects.requireNonNull(casingPool, "casingPool");
		this.ragdollSolver = Objects.requireNonNull(ragdollSolver, "ragdollSolver");
		this.muzzleBlastPool = Objects.requireNonNull(muzzleBlastPool, "muzzleBlastPool");
		this.ragdollNpcManager = ragdollNpcManager;
		this.radioClientState = radioClientState;
	}

	public void tick(ClientLevel level) {
		Objects.requireNonNull(level, "level");
		tickCounter++;
		long nowMs = System.currentTimeMillis();
		LevelSolidBlockQuery solidQuery = new LevelSolidBlockQuery(level);

		// Advance existing transient flashes/sparks/smoke/clods/treads and prune floating blood/treads over craters.
		muzzleBlastPool.step(TICK_DT_S, solidQuery);

		for (ProjectileSpawn shot : worldState.drainPendingShotEvents()) {
			handleShot(level, shot, nowMs, solidQuery);
		}
		Minecraft mc = Minecraft.getInstance();
		Vec3 camPos = (mc != null && mc.gameRenderer != null && mc.gameRenderer.mainCamera() != null
			&& mc.gameRenderer.mainCamera().isInitialized())
			? mc.gameRenderer.mainCamera().position()
			: null;
		processQueuedWorldEvents(level, solidQuery, camPos);
		for (VehicleCue cue : worldState.drainPendingCueEvents()) {
			handleVehicleCue(cue);
		}
		for (BackblastEvent backblast : worldState.drainPendingBackblastEvents()) {
			handleBackblast(level, backblast);
		}
		for (CorpseRagdoll ragdoll : worldState.drainPendingRagdolls()) {
			Identifier skinTex = DefaultPlayerSkin.getDefaultTexture();
			boolean slim = false;
			Entity ent = level.getEntity(ragdoll.entityId());
			if (ent instanceof AbstractClientPlayer acp) {
				PlayerSkin skin = acp.getSkin();
				if (skin != null) {
					if (skin.body() != null && skin.body().texturePath() != null) {
						skinTex = skin.body().texturePath();
					}
					slim = skin.model() == PlayerModelType.SLIM;
				}
			}
			ragdollSolver.spawnCorpse(ragdoll, skinTex, slim).ifPresent(worldState::addDecal);
			if (ragdoll.binding().isPresent() && ragdoll.binding().get().ageMs() > 0) {
				continue;
			}
			if (ragdoll.dismemberment() == com.sector0.client.protocol.Sector0Messages.DismembermentKind.ZONE_DESTROYED
				&& ragdoll.destroyedZone().orElse(null) == com.sector0.client.protocol.Sector0Messages.BodyZone.HEAD) {
				double hx = ragdoll.pos()[0];
				double hy = ragdoll.pos()[1] + 1.62;
				double hz = ragdoll.pos()[2];
				float[] imp = ragdoll.impulse();
				float ix = (imp != null && imp.length == 3) ? imp[0] : 0.0f;
				float iy = (imp != null && imp.length == 3) ? imp[1] : 0.3f;
				float iz = (imp != null && imp.length == 3) ? imp[2] : 0.0f;
				if (muzzleBlastPool != null) {
					for (int p = 0; p < 5; p++) {
						muzzleBlastPool.spawnBloodMist(
							hx + (p - 2) * 0.06, hy + (p % 2) * 0.05, hz + ((p & 1) - 0.5) * 0.06,
							ix * 0.45f, Math.max(0.8f, iy * 0.5f + 0.5f), iz * 0.45f,
							0.22f + p * 0.03f, 0.78f + p * 0.08f, 0.65f + p * 0.06f
						);
					}
					muzzleBlastPool.spawnBloodSplatter(
						hx, ragdoll.pos()[1] + 0.03, hz,
						(float) Math.atan2(ix, iz), 0.75f, 1.35f, 0.94f
					);
				}
				Sector0ClientMod.audioEngine().playHeadPopSound(mc, hx, hy, hz);
			}
		}
		for (CorpsePostMortemUpdate upd : worldState.drainPendingCorpseUpdates()) {
			ragdollSolver.applyPostMortemUpdate(upd);
			double[] popPos = ragdollSolver.consumeLastPostMortemHeadPopPos();
			if (popPos != null) {
				float[] imp = upd.impulse();
				float ix = (imp != null && imp.length == 3) ? imp[0] : 0.0f;
				float iy = (imp != null && imp.length == 3) ? imp[1] : 0.3f;
				float iz = (imp != null && imp.length == 3) ? imp[2] : 0.0f;
				if (muzzleBlastPool != null) {
					for (int p = 0; p < 5; p++) {
						muzzleBlastPool.spawnBloodMist(
							popPos[0] + (p - 2) * 0.05, popPos[1] + 0.06 + (p % 2) * 0.04, popPos[2] + ((p & 1) - 0.5) * 0.05,
							ix * 0.4f, Math.max(0.6f, iy * 0.45f + 0.35f), iz * 0.4f,
							0.20f + p * 0.025f, 0.72f + p * 0.07f, 0.62f + p * 0.05f
						);
					}
					muzzleBlastPool.spawnBloodSplatter(
						popPos[0], popPos[1] - 0.14, popPos[2],
						(float) Math.atan2(ix, iz), 0.68f, 1.18f, 0.92f
					);
				}
				Sector0ClientMod.audioEngine().playHeadPopSound(mc, popPos[0], popPos[1], popPos[2]);
			}
		}
		if ((tickCounter % 3) == 0) {
			emitMedicalVomitParticles(level, worldState);
		}
		ColdBreathController.shared().tick(level, worldState, assets, muzzleBlastPool);

		tickActiveUavsAndLaunchers(level, solidQuery);
		tickFuelFirePatches(TICK_DT_S, solidQuery);
		tickEwJammerPulses(nowMs);
		tickAmbientAtmosphereVfx(level, camPos);

		for (VehicleClientEntity entity : worldState.vehicles()) {
			tickVehicleParticles(level, entity, nowMs);
		}
		// Emit dense FLIR-hot rocket exhaust smoke columns along burning rockets,
		// and gradually settling pixel vapor wakes along active cannon shells AND MG bullets.
		for (var proj : worldState.projectiles()) {
			double dx = proj.x() - proj.prevX();
			double dy = proj.y() - proj.prevY();
			double dz = proj.z() - proj.prevZ();
			double stepDist = Math.sqrt(dx * dx + dy * dy + dz * dz);
			if (proj.isMotorBurning()) {
				// Let rocket clear the launch tube before emitting full-size exhaust smoke/fire so tick-0 never stacks on the pod.
				double odx = proj.x() - proj.originX();
				double ody = proj.y() - proj.originY();
				double odz = proj.z() - proj.originZ();
				double distFromOrigin = Math.sqrt(odx * odx + ody * ody + odz * odz);
				if (distFromOrigin < 1.6) {
					continue;
				}
				float clearRamp = Math.clamp((float) ((distFromOrigin - 1.6) / 2.2), 0.30f, 1.0f);
				float sizeScale = (proj.caliberMm() >= 200.0f ? 1.45f : 1.0f) * clearRamp;
				int puffs = stepDist >= 0.25 ? Math.clamp((int) Math.ceil(stepDist / 1.4), 3, 12) : 2;
				for (int i = 1; i <= puffs; i++) {
					double u = (double) i / (puffs + 1);
					double px = proj.prevX() + dx * u;
					double py = proj.prevY() + dy * u;
					double pz = proj.prevZ() + dz * u;
					muzzleBlastPool.spawnBillboard(
						px, py, pz,
						(nextUnit() - 0.5f) * 0.45f,
						0.18f + nextUnit() * 0.25f,
						(nextUnit() - 0.5f) * 0.45f,
						0.78f, 0.22f,
						0.32f * sizeScale,
						(2.35f + nextUnit() * 0.85f) * sizeScale,
						(nextUnit() - 0.5f) * 1.15f,
						0xF6F0E4, 0x9A9DA4,
						0.78f, false, true,
						SpriteKind.SMOKE,
						4.20f + nextUnit() * 1.80f
					);
				}
				// Blazing incandescent nozzle flare + trailing rocket exhaust sparks.
				muzzleBlastPool.spawnBillboard(
					proj.x() - dx * 0.12, proj.y() - dy * 0.12, proj.z() - dz * 0.12,
					(nextUnit() - 0.5f) * 0.4f, (nextUnit() - 0.5f) * 0.4f, (nextUnit() - 0.5f) * 0.4f,
					3.0f, 0.2f,
					0.28f * sizeScale, 0.88f * sizeScale,
					(nextUnit() - 0.5f) * 3.0f,
					0xFFF6BE, 0xF05212,
					0.92f, true, true,
					SpriteKind.FIRE,
					0.14f
				);
				if (stepDist > 1e-3) {
					double invStep = 1.0 / stepDist;
					for (int s = 0; s < 2; s++) {
						muzzleBlastPool.spawnSpark(
							proj.x() - dx * 0.15, proj.y() - dy * 0.15, proj.z() - dz * 0.15,
							(float) (-dx * invStep * (6.0 + nextUnit() * 4.0) + (nextUnit() - 0.5f) * 2.2f),
							(float) (-dy * invStep * (6.0 + nextUnit() * 4.0) + (nextUnit() - 0.5f) * 2.2f),
							(float) (-dz * invStep * (6.0 + nextUnit() * 4.0) + (nextUnit() - 0.5f) * 2.2f),
							0.24f + nextUnit() * 0.16f,
							(s == 0) ? 0xFFF0A8 : 0xFF8420
						);
					}
				}
			} else if (proj.caliberMm() >= 40.0f) {
				if (stepDist >= 0.8) {
					int puffs = Math.clamp((int) Math.round(stepDist / 4.0), 3, 10);
					for (int i = 1; i <= puffs; i++) {
						double u = (double) i / (puffs + 1);
						muzzleBlastPool.spawnBillboard(
							proj.prevX() + dx * u,
							proj.prevY() + dy * u,
							proj.prevZ() + dz * u,
							(nextUnit() - 0.5f) * 0.22f,
							0.06f + nextUnit() * 0.12f,
							(nextUnit() - 0.5f) * 0.22f,
							0.95f, -0.14f,
							0.17f, 1.35f + nextUnit() * 0.42f,
							(nextUnit() - 0.5f) * 0.85f,
							0xF0ECE0, 0x9CA2AA,
							0.45f, false, false,
							SpriteKind.SMOKE,
							2.90f + nextUnit() * 1.25f
						);
					}
					double invStep = 1.0 / stepDist;
					muzzleBlastPool.spawnSpark(
						proj.x() - dx * 0.15,
						proj.y() - dy * 0.15,
						proj.z() - dz * 0.15,
						(float) (-dx * invStep * 3.2 + (nextUnit() - 0.5f) * 1.4f),
						0.4f + nextUnit() * 0.8f,
						(float) (-dz * invStep * 3.2 + (nextUnit() - 0.5f) * 1.4f),
						0.18f, 0xFFDC78
					);
				}
			} else if (stepDist >= 1.8) {
				int puffs = Math.clamp((int) Math.round(stepDist / 7.0), 1, 4);
				for (int i = 1; i <= puffs; i++) {
					double u = (double) i / (puffs + 1);
					muzzleBlastPool.spawnBillboard(
						proj.prevX() + dx * u,
						proj.prevY() + dy * u,
						proj.prevZ() + dz * u,
						(nextUnit() - 0.5f) * 0.12f,
						0.02f + nextUnit() * 0.05f,
						(nextUnit() - 0.5f) * 0.12f,
						1.15f, -0.16f,
						0.055f, 0.34f + nextUnit() * 0.12f,
						(nextUnit() - 0.5f) * 0.70f,
						0xE6E4DC, 0x90969E,
						0.22f, false, false,
						SpriteKind.SMOKE,
						1.45f + nextUnit() * 0.70f
					);
				}
			}
		}
		prevVelYByVehicle.keySet().removeIf(id -> worldState.vehicle(id).isEmpty());
		prevRpmByVehicle.keySet().removeIf(id -> worldState.vehicle(id).isEmpty());
		boreSmokeRemainingByVehicle.keySet().removeIf(id -> worldState.vehicle(id).isEmpty());
		rcwsSmokeRemainingByVehicle.keySet().removeIf(id -> worldState.vehicle(id).isEmpty());
		prevBrokenTracksByVehicle.keySet().removeIf(id -> worldState.vehicle(id).isEmpty());
		prevDestroyedDecoMaskByVehicle.keySet().removeIf(id -> worldState.vehicle(id).isEmpty());
		lastTrackStampByKey.keySet().removeIf(key -> worldState.vehicle((int) (key >> 1)).isEmpty());

		List<WorldObb> ragdollVehicleObbs = collectVehicleSolidColliders(nowMs);
		List<WorldObb> casingColliders = collectCasingSolidColliders(nowMs);
		casingPool.step(TICK_DT_S, solidQuery, casingColliders);
		ragdollSolver.step(TICK_DT_S, solidQuery, ragdollVehicleObbs);
	}

	private List<WorldObb> collectVehicleSolidColliders(long nowMs) {
		if (ragdollSolver.isEmpty()) {
			return List.of();
		}
		List<WorldObb> out = new ArrayList<>(24);
		for (VehicleClientEntity veh : worldState.vehicles()) {
			try {
				VehicleAssets va = assets.get(veh.specId());
				InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePose(veh, va, nowMs);
				out.addAll(VehicleCollisionHelper.buildSolidCollisionObbs(
					interp, va.spec(), va.geo(), veh.isTurretDetached()
				));
			} catch (RuntimeException ignored) {
			}
		}
		return out;
	}

	private List<WorldObb> collectCasingSolidColliders(long nowMs) {
		if (casingPool.isEmpty()) {
			return List.of();
		}
		List<WorldObb> out = new ArrayList<>(32);
		for (VehicleClientEntity veh : worldState.vehicles()) {
			try {
				VehicleAssets va = assets.get(veh.specId());
				InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePose(veh, va, nowMs);
				out.addAll(VehicleCollisionHelper.buildCasingCollisionObbs(
					interp, va.spec(), va.geo(), veh.isTurretDetached()
				));
			} catch (RuntimeException ignored) {
			}
		}
		if (ragdollNpcManager != null && !ragdollNpcManager.isEmpty()) {
			ragdollNpcManager.collectCollisionObbs(out);
		}
		if (!ragdollSolver.isEmpty()) {
			ragdollSolver.collectCollisionObbs(out);
		}
		return out;
	}

	/**
	 * Resolves the bone space for casing ejection. Main cannons eject from the turret roof/bustle port
	 * ({@code turret_shell} -> {@code turret} -> {@code hull}) rather than the pitching {@code barrel} bone.
	 */
	public static String resolveCasingEjectBone(WeaponDef weapon, InterpolatedVehiclePose interp) {
		Objects.requireNonNull(weapon, "weapon");
		Objects.requireNonNull(interp, "interp");
		if (weapon.role().hasBarrelRecoil()) {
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
			if (matchedWeapon != null && matchedWeapon.role() == WeaponRole.RCWS_MG) {
				owner.triggerRcwsFire(shot.projectileId(), shot.caliberMm(), System.nanoTime());
				rcwsSmokeRemainingByVehicle.put(owner.vehicleId(), 1.6f);
			}
			if (matchedWeapon != null && matchedWeapon.casingEjectPos() != null && matchedWeapon.casingEjectDir() != null) {
				InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePose(owner, va, nowMs);
				String ejectBone = resolveCasingEjectBone(matchedWeapon, interp);
				double[] pos = interp.toWorldPoint(ejectBone, matchedWeapon.casingEjectPos(), 2.45f);
				float[] dir = interp.toWorldDirection(ejectBone, matchedWeapon.casingEjectDir());
				float dirLen = (float) Math.sqrt(dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]);
				if (dirLen > 1e-4f) {
					dir[0] /= dirLen;
					dir[1] /= dirLen;
					dir[2] /= dirLen;
				}
				float[] vel = owner.currState().vel();
				boolean heavyCasing = shot.caliberMm() >= 40.0f;
				if (heavyCasing) {
					// Clear tight turret/hull armor OBBs along ejectDir so main-gun casings never spawn embedded inside steel.
					List<WorldObb> ownObbs = VehicleCollisionHelper.buildCasingCollisionObbs(
						interp, va.spec(), va.geo(), owner.isTurretDetached()
					);
					float clearance = ShellCasingPool.resolveClearanceM(shot.caliberMm(), matchedWeapon.casingModelId()) + 0.012f;
					for (int step = 0; step < 10 && isAnyObbContaining(pos[0], pos[1], pos[2], clearance, ownObbs); step++) {
						pos[0] += dir[0] * 0.04;
						pos[1] += dir[1] * 0.04;
						pos[2] += dir[2] * 0.04;
					}
				}
				float ejectSpeed = heavyCasing
					? (dir[1] > 0.72f ? 2.85f : 2.65f)
					: 4.35f;
				float velInherit = heavyCasing ? 0.55f : 0.35f;
				float extraVy = heavyCasing ? 0.0f : 0.65f;
				float jitter = (((tickCounter * 31L + shot.projectileId()) % 11) - 5) * (heavyCasing ? 0.04f : 0.08f);
				casingPool.spawn(
					pos[0], pos[1], pos[2],
					vel[0] * velInherit + dir[0] * ejectSpeed + jitter,
					vel[1] * velInherit + dir[1] * ejectSpeed + extraVy,
					vel[2] * velInherit + dir[2] * ejectSpeed - jitter,
					shot.caliberMm(),
					matchedWeapon.casingModelId(),
					matchedWeapon.casingRenderScale()
				);
			}
		}

		boolean rocketLaunch = (matchedWeapon != null && matchedWeapon.role() == WeaponRole.MLRS_LAUNCHER)
			|| MuzzleBlastPool.isRocketShot(shot);
		muzzleBlastPool.onProjectileSpawn(shot, solidQuery, rocketLaunch);

		double[] origin = shot.origin();
		float[] svel = shot.velocity();
		boolean mainCannon = !rocketLaunch
			&& (shot.caliberMm() >= 100.0f || (matchedWeapon != null && matchedWeapon.role().isPrimary()));
		if (rocketLaunch) {
			// Compact MLRS tube-mouth ignition flash + thin smoke puff (no tank-cannon blast ring or bore-evacuator smoke).
			Vector3f rDir = new Vector3f(svel[0], svel[1], svel[2]);
			if (rDir.lengthSquared() > 1e-4f) {
				rDir.normalize();
			} else {
				rDir.set(0.0f, 0.0f, -1.0f);
			}
			float rScale = shot.caliberMm() >= 200.0f ? 1.25f : 1.0f;
			muzzleBlastPool.spawnBillboard(
				origin[0] + rDir.x * 0.16,
				origin[1] + rDir.y * 0.16,
				origin[2] + rDir.z * 0.16,
				rDir.x * 1.4f, rDir.y * 1.4f + 0.08f, rDir.z * 1.4f,
				4.2f, 0.0f,
				0.20f * rScale, 0.46f * rScale,
				(nextUnit() - 0.5f) * 2.4f,
				0xFFFCE0, 0xFF8A22,
				0.88f, true, true,
				SpriteKind.FLASH,
				0.08f
			);
			for (int i = 0; i < 2; i++) {
				muzzleBlastPool.spawnBillboard(
					origin[0] + rDir.x * (0.20 + i * 0.18),
					origin[1] + rDir.y * (0.20 + i * 0.18),
					origin[2] + rDir.z * (0.20 + i * 0.18),
					rDir.x * (1.8f + i * 0.7f) + (nextUnit() - 0.5f) * 0.55f,
					rDir.y * (1.8f + i * 0.7f) + 0.35f + nextUnit() * 0.25f,
					rDir.z * (1.8f + i * 0.7f) + (nextUnit() - 0.5f) * 0.55f,
					2.2f, 0.28f,
					0.16f * rScale, (0.64f + nextUnit() * 0.22f) * rScale,
					(nextUnit() - 0.5f) * 1.6f,
					0xD8D4CC, 0x8E9094,
					0.46f, false, true,
					SpriteKind.SMOKE,
					0.85f + nextUnit() * 0.35f
				);
			}
		} else if (mainCannon) {
			emitMuzzleBlastRing(level, origin, svel);
			Sector0AtmosphereState.shared().recordCannonShot(
				origin[0], origin[1], origin[2], shot.caliberMm(),
				Sector0ShaderBridge.frameCamX(), Sector0ShaderBridge.frameCamY(), Sector0ShaderBridge.frameCamZ()
			);
			if (owner != null) {
				boreSmokeRemainingByVehicle.put(owner.vehicleId(), 2.5f);
			}
		} else {
			// Punchy crisp roof/RCWS MG muzzle burst: pixel starburst flash + forward sparks + smoke puff.
			Vector3f mgDir = new Vector3f(svel[0], svel[1], svel[2]);
			if (mgDir.lengthSquared() > 1e-4f) {
				mgDir.normalize();
			} else {
				mgDir.set(0.0f, 0.0f, -1.0f);
			}
			float mgScale = shot.caliberMm() >= 10.0f ? 1.15f : 0.88f;
			muzzleBlastPool.spawnBillboard(
				origin[0] + mgDir.x * 0.14,
				origin[1] + mgDir.y * 0.14,
				origin[2] + mgDir.z * 0.14,
				mgDir.x * 1.1f, mgDir.y * 1.1f + 0.08f, mgDir.z * 1.1f,
				3.8f, 0.0f,
				0.26f * mgScale, 0.54f * mgScale,
				(nextUnit() - 0.5f) * 3.0f,
				0xFFF8CC, 0xFF7B1C,
				0.94f, true, true,
				SpriteKind.FLASH,
				0.10f
			);
			muzzleBlastPool.spawnBillboard(
				origin[0] + mgDir.x * 0.22,
				origin[1] + mgDir.y * 0.22,
				origin[2] + mgDir.z * 0.22,
				mgDir.x * 1.6f + (nextUnit() - 0.5f) * 0.65f,
				mgDir.y * 1.6f + 0.45f + nextUnit() * 0.35f,
				mgDir.z * 1.6f + (nextUnit() - 0.5f) * 0.65f,
				2.1f, 0.28f,
				0.18f * mgScale, 0.82f * mgScale,
				(nextUnit() - 0.5f) * 1.8f,
				0xD0CCC0, 0x8C9094,
				0.46f, false, true,
				SpriteKind.SMOKE,
				0.65f
			);
			int sparkCount = shot.caliberMm() >= 10.0f ? 3 : 2;
			for (int i = 0; i < sparkCount; i++) {
				muzzleBlastPool.spawnSpark(
					origin[0] + mgDir.x * 0.12,
					origin[1] + mgDir.y * 0.12,
					origin[2] + mgDir.z * 0.12,
					mgDir.x * (6.5f + nextUnit() * 4.5f) + (nextUnit() - 0.5f) * 2.4f,
					mgDir.y * (6.5f + nextUnit() * 4.5f) + (nextUnit() - 0.5f) * 2.4f,
					mgDir.z * (6.5f + nextUnit() * 4.5f) + (nextUnit() - 0.5f) * 2.4f,
					0.12f + nextUnit() * 0.06f,
					0xFFE898
				);
			}
		}
	}

	private static boolean isAnyObbContaining(double x, double y, double z, float marginM, List<WorldObb> obbs) {
		for (WorldObb obb : obbs) {
			if (obb.containsPoint(x, y, z, marginM)) {
				return true;
			}
		}
		return false;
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

		// Broad luminous warm golden muzzle-flash bloom halo (matching reference video cannon blast).
		muzzleBlastPool.spawnBillboard(
			origin[0] + dir.x * 0.55,
			origin[1] + dir.y * 0.55,
			origin[2] + dir.z * 0.55,
			dir.x * 1.8f, dir.y * 1.8f + 0.3f, dir.z * 1.8f,
			3.0f, 0.1f,
			1.25f, 3.10f,
			(nextUnit() - 0.5f) * 1.6f,
			0xFFF6C8, 0xFFAE3C,
			0.72f, true, true,
			0.16f
		);

		// 12 billowing radial + forward grey-tan volumetric cannon blast smoke clouds.
		for (int i = 0; i < 12; i++) {
			double theta = (2.0 * Math.PI * i) / 12.0 + nextUnit() * 0.25;
			float c = (float) Math.cos(theta);
			float s = (float) Math.sin(theta);
			float radialSpd = 3.2f + nextUnit() * 2.2f;
			float fwdSpd = 2.6f + nextUnit() * 3.8f;
			float vx = (right.x * c + up.x * s) * radialSpd + dir.x * fwdSpd;
			float vy = (right.y * c + up.y * s) * radialSpd + dir.y * fwdSpd + 0.35f;
			float vz = (right.z * c + up.z * s) * radialSpd + dir.z * fwdSpd;
			muzzleBlastPool.spawnBillboard(
				origin[0] + dir.x * 0.4,
				origin[1] + dir.y * 0.4,
				origin[2] + dir.z * 0.4,
				vx, vy, vz,
				2.35f, 0.45f,
				0.42f + nextUnit() * 0.18f,
				2.15f + nextUnit() * 0.75f,
				(nextUnit() - 0.5f) * 1.6f,
				0xCDC4B2, 0x7E7C78,
				0.72f, false, true,
				1.65f + nextUnit() * 0.85f
			);
		}

		// 4 blazing additive muzzle fireball billows expanding quickly ahead of the bore.
		for (int i = 0; i < 4; i++) {
			float fDist = 0.35f + i * 0.45f;
			muzzleBlastPool.spawnBillboard(
				origin[0] + dir.x * fDist,
				origin[1] + dir.y * fDist,
				origin[2] + dir.z * fDist,
				dir.x * (5.5f + i * 1.4f), dir.y * (5.5f + i * 1.4f) + 0.4f, dir.z * (5.5f + i * 1.4f),
				4.2f, 0.5f,
				0.34f + i * 0.08f, 1.05f + i * 0.18f,
				(nextUnit() - 0.5f) * 3.0f,
				0xFFF0A6, 0xE84A0C,
				0.82f, true, true,
				0.20f + nextUnit() * 0.08f
			);
		}

		// Ground shockwave dust ring + flying 3D dirt/mud/sand clods below muzzle.
		BlockPos.MutableBlockPos cursor = new BlockPos.MutableBlockPos();
		for (int dy = 1; dy <= 4; dy++) {
			cursor.set(Math.floor(origin[0]), Math.floor(origin[1]) - dy, Math.floor(origin[2]));
			BlockState ground = level.getBlockState(cursor);
			if (!ground.isAir()) {
				double gy = cursor.getY() + 1.0;
				TerrainProfile prof = classifyTerrain(ground);
				for (int i = 0; i < 14; i++) {
					double theta = (2.0 * Math.PI * i) / 14.0 + nextUnit() * 0.22;
					double cos = Math.cos(theta);
					double sin = Math.sin(theta);
					double startX = origin[0] + cos * 0.95;
					double startZ = origin[2] + sin * 0.95;
					float spd = 4.5f + nextUnit() * 3.2f;
					muzzleBlastPool.spawnBillboard(
						startX, gy + 0.18, startZ,
						(float) (cos * spd), 0.75f + nextUnit() * 0.65f, (float) (sin * spd),
						2.15f, 0.20f,
						0.44f, 2.05f + nextUnit() * 0.6f,
						(nextUnit() - 0.5f) * 1.4f,
						prof.dustRgb(), prof.dustRgb(),
						0.62f, false, false,
						1.45f + nextUnit() * 0.65f
					);
					int clodCol = (i & 1) == 0 ? prof.clodRgb() : prof.clodAltRgb();
					muzzleBlastPool.spawnDirtClod(
						startX, gy + 0.10, startZ,
						(float) (cos * (4.0f + nextUnit() * 3.5f)),
						2.6f + nextUnit() * 2.8f,
						(float) (sin * (4.0f + nextUnit() * 3.5f)),
						gy,
						0.06f + nextUnit() * 0.05f,
						clodCol,
						0.85f + nextUnit() * 0.45f
					);
				}
				break;
			}
		}
	}

	public static float computeBlastVisualScale(float tntEqKg) {
		if (!Float.isFinite(tntEqKg) || tntEqKg <= 0.0f) {
			return 0.55f;
		}
		return Math.clamp((float) Math.cbrt(tntEqKg / 2.5), 0.55f, 2.45f);
	}

	static void emitImpactVfxForTest(
		MuzzleBlastPool pool,
		ProjectileImpact impact,
		boolean sparkableTerrain,
		double camDistM,
		DetachedTurretSim.SolidBlockQuery solidQuery
	) {
		int[] rng = new int[] { impact.projectileId() * 31 + 17 };
		emitImpactVfx(pool, impact, sparkableTerrain ? PROF_STONE : PROF_DIRT, camDistM, solidQuery, rng);
	}

	private void handleImpact(ClientLevel level, RecordedImpact recorded, DetachedTurretSim.SolidBlockQuery solidQuery, Vec3 camPos) {
		if (worldState.tryConsumeMatchingUavOrDropDetonation(recorded)) {
			// Matching UAV / drop vehicle-hit already dispatches its specialized warhead blast profile via UavDespawn / UavDropProjectile.
			return;
		}
		ProjectileImpact impact = recorded.event();
		double[] pos = impact.pos();
		float[] n = impact.normal();
		TerrainProfile prof = sampleTerrainProfile(level, pos[0] - n[0] * 0.3, pos[1] - n[1] * 0.3, pos[2] - n[2] * 0.3);
		double camDistM = 0.0;
		if (camPos != null) {
			double dx = pos[0] - camPos.x;
			double dy = pos[1] - camPos.y;
			double dz = pos[2] - camPos.z;
			camDistM = Math.sqrt(dx * dx + dy * dy + dz * dz);
		}
		int[] rng = new int[] { ++rngCounter };
		emitImpactVfx(muzzleBlastPool, impact, prof, camDistM, solidQuery, rng);
		rngCounter = rng[0];

		// Couple explosion into living atmosphere: combat haze, air shockwave, lingering dust, and water splash/ripple.
		float effTnt = impact.kind() == com.sector0.client.protocol.Sector0Messages.ImpactKind.TURRET_TOSS
			? Math.max(impact.tntEqKg(), 12.0f)
			: impact.tntEqKg();
		if (impact.kind() != com.sector0.client.protocol.Sector0Messages.ImpactKind.RICOCHET) {
			Sector0AtmosphereState atm = Sector0AtmosphereState.shared();
			if (effTnt >= 0.4f) {
				atm.recordExplosion(
					pos[0], pos[1], pos[2], effTnt,
					Sector0ShaderBridge.frameCamX(), Sector0ShaderBridge.frameCamY(), Sector0ShaderBridge.frameCamZ()
				);
				Sector0WaterRenderer.invalidateNear(pos[0], pos[1], pos[2], Math.min(14.0, 4.0 + effTnt * 0.8));
			}
			boolean hitWater = level != null && (
				level.getFluidState(BlockPos.containing(pos[0], pos[1], pos[2])).is(FluidTags.WATER)
				|| level.getFluidState(BlockPos.containing(pos[0], pos[1] - 0.6, pos[2])).is(FluidTags.WATER)
			);
			if (hitWater) {
				Sector0AmbientVfxController.emitWaterImpactSplash(
					muzzleBlastPool, atm, pos[0], pos[1], pos[2],
					Math.max(0.55f, computeBlastVisualScale(effTnt)), ++rngCounter
				);
			} else if (effTnt >= 0.8f) {
				Sector0AmbientVfxController.emitLingeringBlastDust(
					muzzleBlastPool, atm, pos[0], pos[1], pos[2], effTnt, prof.dustRgb(), ++rngCounter
				);
			}
		}

		// Localized optical flash glare for significant detonations (LOS-gated, enclosed 3P immune).
		if (level != null && effTnt >= 1.0f && impact.kind() != com.sector0.client.protocol.Sector0Messages.ImpactKind.RICOCHET) {
			triggerImpactVisualGlare(level, pos[0], pos[1], pos[2], effTnt);
		}
	}

	public void processQueuedWorldEvents(DetachedTurretSim.SolidBlockQuery solidQuery) {
		processQueuedWorldEvents(null, solidQuery, null);
	}

	private void processQueuedWorldEvents(
		ClientLevel level,
		DetachedTurretSim.SolidBlockQuery solidQuery,
		Vec3 camPos
	) {
		Set<Integer> firedRatoLaunchers = new HashSet<>();
		for (UavSpawn spawn : worldState.drainPendingUavSpawns()) {
			if ((spawn.flags() & Sector0Flags.UAV_FLAG_RATO_ATTACHED) != 0) {
				if (spawn.ownerLauncherId() > 0) {
					firedRatoLaunchers.add(spawn.ownerLauncherId());
				}
				float[] dir = normalizeOrVel(spawn.vel(), spawn.yawRad(), spawn.pitchRad());
				emitRatoLaunchPlume(spawn.pos(), dir);
			}
		}

		for (UavLauncherClientState launcher : worldState.uavLaunchers()) {
			int curState = launcher.state();
			Integer prevState = prevLauncherStateById.put(launcher.launcherId(), curState);
			if ((prevState == null || prevState != UavLauncherClientState.STATE_FIRING)
				&& curState == UavLauncherClientState.STATE_FIRING
				&& UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL.equals(launcher.specId())
				&& !firedRatoLaunchers.contains(launcher.launcherId())) {
				float sinY = (float) Math.sin(launcher.yawRad());
				float cosY = (float) Math.cos(launcher.yawRad());
				emitRatoLaunchPlume(
					launcher.pos(),
					new float[] {-sinY * 0.90f, 0.44f, -cosY * 0.90f}
				);
			}
		}
		prevLauncherStateById.keySet().removeIf(id -> worldState.uavLauncher(id).isEmpty());

		for (UavDespawn despawn : worldState.drainPendingUavDespawns()) {
			if (!despawn.warheadDetonated()) {
				continue;
			}
			String specId = worldState.uavSpecIdOrEmpty(despawn.uavId());
			String payloadId = worldState.uavPayloadIdOrEmpty(despawn.uavId());
			boolean airburst = despawn.reason() == 1 || despawn.reason() == 4
				|| isPointAirborne(despawn.pos(), solidQuery);
			if (UavAssetRegistry.ID_SHAHED_136.equals(specId)) {
				emitShahedTwoStageExplosion(despawn.pos(), despawn.normal(), airburst);
				if (level != null) {
					triggerImpactVisualGlare(level, despawn.pos()[0], despawn.pos()[1], despawn.pos()[2], 45.0f);
				}
			} else {
				String warheadId = !payloadId.isEmpty()
					? payloadId
					: (UavAssetRegistry.ID_LANCET_3.equals(specId) ? "lancet_3_kz6" : "pg7vl_warhead");
				emitShapedChargeStrike(despawn.pos(), despawn.normal(), warheadId);
				if (level != null) {
					float glareTnt = "lancet_3_kz6".equals(warheadId) ? 3.0f : 1.1f;
					triggerImpactVisualGlare(level, despawn.pos()[0], despawn.pos()[1], despawn.pos()[2], glareTnt);
				}
			}
		}

		for (GrenadeEvent ge : worldState.drainPendingGrenadeEvents()) {
			if (ge.eventKind() != 4) {
				continue;
			}
			boolean airburst = isPointAirborne(ge.pos(), solidQuery);
			emitGrenadeDetonation(ge.pos(), ge.normal(), airburst, ge.grenadeId());
		}

		for (UavDropProjectile drop : worldState.drainPendingUavDropEvents()) {
			if (drop.eventKind() != 1 && drop.eventKind() != 2) {
				continue;
			}
			boolean airburst = drop.eventKind() == 2 || isPointAirborne(drop.pos(), solidQuery);
			if ("hedp_drop_mun".equals(drop.ordnanceId())) {
				emitShapedChargeStrike(drop.pos(), new float[] {0.0f, 1.0f, 0.0f}, "hedp_drop_mun");
			} else {
				emitGrenadeDetonation(drop.pos(), new float[] {0.0f, 1.0f, 0.0f}, airburst, drop.ordnanceId());
			}
		}

		for (RecordedImpact recorded : worldState.drainPendingImpactRecords()) {
			handleImpact(level, recorded, solidQuery, camPos);
		}
	}

	private void tickActiveUavsAndLaunchers(ClientLevel level, DetachedTurretSim.SolidBlockQuery solidQuery) {
		for (UavClientEntity uav : worldState.activeUavs()) {
			var curr = uav.currEntry();
			double[] pos = curr.pos();
			if ((curr.flags() & Sector0Flags.UAV_FLAG_RATO_ATTACHED) != 0
				&& curr.flightPhase() == UavFlightPhase.RATO_BOOST
				&& muzzleBlastPool.customBillboards().size() < (MuzzleBlastPool.MAX_BILLBOARDS * 80) / 100) {
				float[] dir = normalizeOrVel(curr.vel(), curr.yawRad(), curr.pitchRad());
				muzzleBlastPool.spawnBillboard(
					pos[0] - dir[0] * 0.65, pos[1] - dir[1] * 0.65, pos[2] - dir[2] * 0.65,
					-dir[0] * 4.5f + (nextUnit() - 0.5f) * 0.6f,
					-dir[1] * 4.5f + 0.15f,
					-dir[2] * 4.5f + (nextUnit() - 0.5f) * 0.6f,
					1.35f, 0.25f,
					0.32f, 1.55f + nextUnit() * 0.45f,
					(nextUnit() - 0.5f) * 1.6f,
					0xF8F4E8, 0xA8A6A2,
					0.72f, false, true,
					SpriteKind.RATO_PLUME,
					2.4f + nextUnit() * 0.9f
				);
			}

			String spec = uav.specId();
			boolean quadrotor = UavAssetRegistry.ID_FPV_QUAD_10.equals(spec)
				|| UavAssetRegistry.ID_MAVIC_3T.equals(spec);
			if (quadrotor && solidQuery != null && (tickCounter % 2 == (uav.uavId() & 1))) {
				var groundY = solidQuery.surfaceHeightBelow(pos[0], pos[1], pos[2], 3.8);
				if (groundY.isPresent()) {
					float aglM = (float) (pos[1] - groundY.getAsDouble());
					TerrainProfile prof = sampleTerrainProfile(level, pos[0], groundY.getAsDouble() - 0.5, pos[2]);
					emitPropwashDust(pos, aglM, prof.dustRgb());
				}
			}
		}
	}

	private void tickEwJammerPulses(long nowMs) {
		if (radioClientState == null) {
			return;
		}
		List<EwJammerEntry> jammers = radioClientState.jammers();
		if (jammers.isEmpty()) {
			return;
		}
		for (EwJammerEntry raw : jammers) {
			if (raw == null || !raw.active() || raw.justDestroyed() || raw.hpRatio() <= 0.0f
				|| raw.placementMode() == RadioClientState.PLACEMENT_CARRIED) {
				continue;
			}
			// Rate-limit subtle EW pulse rings to ~1 Hz per active jammer so pools are never flooded.
			if ((tickCounter % 20L) != Math.floorMod(raw.jammerId(), 20)) {
				continue;
			}
			EwJammerEntry resolved = RadioInteractionResolver.resolveInterpolatedJammerEntry(
				raw, worldState, assets, System.nanoTime()
			);
			emitEwPulse(resolved.pos(), resolved.radiusM());
		}
	}

	public void emitGrenadeDetonation(double[] pos, float[] normal, boolean airburst, String grenadeId) {
		if (pos == null || pos.length < 3 || !Double.isFinite(pos[0]) || !Double.isFinite(pos[1]) || !Double.isFinite(pos[2])) {
			return;
		}
		Vector3f norm = normalizeOrUp(normal);
		float nScale = "m67_frag_grenade".equals(grenadeId) ? 1.15f : 1.0f;

		// Crisp 18 m orange-amber dynamic point light.
		muzzleBlastPool.spawnBlastFlash(pos[0], pos[1] + 0.35, pos[2], 18.0f, 1.20f, 0.25f);
		submitPointLightWithActiveCamera(pos[0], pos[1] + 0.35, pos[2], 18.0f, 1.0f, 0.72f, 0.34f, 1.20f);
		Sector0AtmosphereState atm = Sector0AtmosphereState.shared();
		atm.recordExplosion(
			pos[0], pos[1], pos[2], 1.6f * nScale,
			Sector0ShaderBridge.frameCamX(), Sector0ShaderBridge.frameCamY(), Sector0ShaderBridge.frameCamZ()
		);
		if (!airburst) {
			Sector0AmbientVfxController.emitLingeringBlastDust(
				muzzleBlastPool, atm, pos[0], pos[1], pos[2], 1.4f * nScale, 0x8E8578, ++rngCounter
			);
		}

		// Tight pixel flash core.
		muzzleBlastPool.spawnBillboard(
			pos[0] + norm.x * 0.12, pos[1] + norm.y * 0.12 + 0.08, pos[2] + norm.z * 0.12,
			norm.x * 0.6f, norm.y * 0.6f + 0.2f, norm.z * 0.6f,
			3.2f, 0.1f,
			0.55f * nScale, 1.75f * nScale,
			(nextUnit() - 0.5f) * 2.5f,
			0xFFFCE2, 0xFF9428,
			0.96f, true, true,
			SpriteKind.PIXEL_FLASH,
			0.10f
		);

		int smokeCount = 5;
		for (int i = 0; i < smokeCount; i++) {
			double theta = (2.0 * Math.PI * i) / smokeCount + nextUnit() * 0.35;
			float rSpd = (1.6f + nextUnit() * 2.1f) * nScale;
			muzzleBlastPool.spawnBillboard(
				pos[0] + Math.cos(theta) * 0.22,
				pos[1] + (airburst ? 0.0 : 0.22),
				pos[2] + Math.sin(theta) * 0.22,
				(float) Math.cos(theta) * rSpd,
				airburst ? ((nextUnit() - 0.5f) * 2.2f) : (1.2f + nextUnit() * 1.4f),
				(float) Math.sin(theta) * rSpd,
				1.35f, airburst ? 0.18f : 0.35f,
				0.58f * nScale, (2.15f + nextUnit() * 0.45f) * nScale,
				(nextUnit() - 0.5f) * 1.2f,
				0x383634, 0x767470,
				0.78f, false, true,
				SpriteKind.SMOKE,
				3.0f + nextUnit() * 0.5f
			);
		}

		if (airburst) {
			muzzleBlastPool.spawnBillboard(
				pos[0], pos[1], pos[2],
				0.0f, 0.0f, 0.0f,
				2.2f, 0.0f,
				0.42f * nScale, 2.25f * nScale,
				nextUnit() * 3.14f,
				0xFFF8D8, 0xFF8C24,
				0.92f, true, true,
				SpriteKind.AIRBURST_STAR,
				0.22f
			);
			for (int i = 0; i < 4; i++) {
				double theta = (2.0 * Math.PI * i) / 4.0 + nextUnit() * 0.4;
				muzzleBlastPool.spawnBillboard(
					pos[0], pos[1], pos[2],
					(float) Math.cos(theta) * 3.8f, (nextUnit() - 0.5f) * 3.6f, (float) Math.sin(theta) * 3.8f,
					2.4f, -0.35f,
					0.28f, 0.85f,
					(nextUnit() - 0.5f) * 2.8f,
					0xFFF2AA, 0xFF7018,
					0.88f, true, true,
					SpriteKind.FRAG_SPARK,
					0.26f + nextUnit() * 0.10f
				);
			}
			for (int i = 0; i < 20; i++) {
				double phi = (2.0 * Math.PI * i) / 20.0 + nextUnit() * 0.25;
				float sy = (nextUnit() * 2.0f) - 1.0f;
				float sr = (float) Math.sqrt(Math.max(0.0f, 1.0f - sy * sy));
				float spd = 12.0f + nextUnit() * 10.0f;
				muzzleBlastPool.spawnSpark(
					pos[0], pos[1], pos[2],
					sr * (float) Math.cos(phi) * spd,
					sy * spd,
					sr * (float) Math.sin(phi) * spd,
					0.36f + nextUnit() * 0.22f,
					(i % 3 == 0) ? 0xFFF4B8 : 0xFF9224
				);
			}
			return;
		}

		muzzleBlastPool.spawnShockwaveRing(pos[0], pos[1] + 0.06, pos[2], 0.4f, 3.2f * nScale, 0.22f, 0xE2C49A);
		for (int i = 0; i < 18; i++) {
			double theta = (2.0 * Math.PI * i) / 18.0 + nextUnit() * 0.25;
			float spd = 8.0f + nextUnit() * 11.0f;
			muzzleBlastPool.spawnSpark(
				pos[0] + norm.x * 0.08, pos[1] + norm.y * 0.08, pos[2] + norm.z * 0.08,
				norm.x * 3.2f + (float) Math.cos(theta) * spd,
				norm.y * 3.8f + 2.8f + nextUnit() * 5.2f,
				norm.z * 3.2f + (float) Math.sin(theta) * spd,
				0.32f + nextUnit() * 0.24f,
				(i % 3 == 0) ? 0xFFF4B8 : 0xFF8C24
			);
		}
		double floorY = Math.floor(pos[1]);
		for (int i = 0; i < 10; i++) {
			double theta = (2.0 * Math.PI * i) / 10.0 + nextUnit() * 0.25;
			float spd = 2.6f + nextUnit() * 4.8f;
			muzzleBlastPool.spawnDirtClod(
				pos[0], pos[1] + 0.10, pos[2],
				norm.x * 1.4f + (float) Math.cos(theta) * spd,
				3.4f + nextUnit() * 4.5f,
				norm.z * 1.4f + (float) Math.sin(theta) * spd,
				floorY,
				0.045f + nextUnit() * 0.055f,
				(i & 1) == 0 ? 0x523A24 : 0x422E1C,
				0.80f + nextUnit() * 0.55f
			);
		}
	}

	public void emitShapedChargeStrike(double[] pos, float[] normal, String warheadId) {
		if (pos == null || pos.length < 3 || !Double.isFinite(pos[0]) || !Double.isFinite(pos[1]) || !Double.isFinite(pos[2])) {
			return;
		}
		Vector3f norm = normalizeOrUp(normal);
		String id = warheadId == null ? "" : warheadId.toLowerCase(Locale.ROOT);

		if (id.contains("og7v")) {
			// OG-7V fragmentation blast: 24 m light, wide spark/frag fan + dense dark smoke + 6.5 m shock ring.
			muzzleBlastPool.spawnBlastFlash(pos[0], pos[1] + 0.4, pos[2], 24.0f, 2.10f, 0.30f);
			submitPointLightWithActiveCamera(pos[0], pos[1] + 0.4, pos[2], 24.0f, 1.0f, 0.62f, 0.22f, 2.10f);
			muzzleBlastPool.spawnShockwaveRing(pos[0], pos[1] + 0.06, pos[2], 0.5f, 6.5f, 0.32f, 0xF0B87A);
			muzzleBlastPool.spawnBillboard(
				pos[0] + norm.x * 0.18, pos[1] + norm.y * 0.18, pos[2] + norm.z * 0.18,
				norm.x * 1.0f, norm.y * 1.0f + 0.2f, norm.z * 1.0f,
				3.2f, 0.1f,
				0.75f, 3.20f,
				(nextUnit() - 0.5f) * 2.2f,
				0xFFF8D0, 0xFF721C,
				0.96f, true, true,
				SpriteKind.AIRBURST_STAR,
				0.18f
			);
			muzzleBlastPool.spawnBillboard(
				pos[0] + norm.x * 0.15, pos[1] + norm.y * 0.15, pos[2] + norm.z * 0.15,
				norm.x * 0.8f, norm.y * 0.8f + 0.2f, norm.z * 0.8f,
				3.5f, 0.0f,
				0.70f, 2.60f,
				0.0f,
				0xFFFCE4, 0xFF9828,
				0.94f, true, true,
				SpriteKind.PIXEL_FLASH,
				0.12f
			);
			for (int i = 0; i < 10; i++) {
				double theta = (2.0 * Math.PI * i) / 10.0 + nextUnit() * 0.28;
				float rSpd = 2.2f + nextUnit() * 3.0f;
				muzzleBlastPool.spawnBillboard(
					pos[0] + Math.cos(theta) * 0.35, pos[1] + 0.25, pos[2] + Math.sin(theta) * 0.35,
					(float) Math.cos(theta) * rSpd + norm.x * 1.1f,
					1.6f + nextUnit() * 2.2f + norm.y * 0.8f,
					(float) Math.sin(theta) * rSpd + norm.z * 1.1f,
					1.15f, 0.40f,
					0.65f, 2.85f + nextUnit() * 0.75f,
					(nextUnit() - 0.5f) * 1.2f,
					0x2E2C2A, 0x726E6A,
					0.82f, false, true,
					SpriteKind.SMOKE,
					5.0f + nextUnit() * 1.2f
				);
			}
			for (int i = 0; i < 6; i++) {
				double theta = (2.0 * Math.PI * i) / 6.0;
				muzzleBlastPool.spawnBillboard(
					pos[0], pos[1] + 0.15, pos[2],
					(float) Math.cos(theta) * 4.5f, 1.8f + nextUnit() * 2.4f, (float) Math.sin(theta) * 4.5f,
					2.2f, -0.25f,
					0.32f, 1.05f,
					(nextUnit() - 0.5f) * 3.0f,
					0xFFF2AE, 0xFF7218,
					0.90f, true, true,
					SpriteKind.FRAG_SPARK,
					0.28f + nextUnit() * 0.10f
				);
			}
			for (int i = 0; i < 36; i++) {
				double theta = (2.0 * Math.PI * i) / 36.0 + nextUnit() * 0.18;
				float spd = 11.0f + nextUnit() * 14.0f;
				muzzleBlastPool.spawnSpark(
					pos[0] + norm.x * 0.1, pos[1] + norm.y * 0.1, pos[2] + norm.z * 0.1,
					norm.x * 4.0f + (float) Math.cos(theta) * spd,
					norm.y * 4.0f + 2.5f + nextUnit() * 6.5f,
					norm.z * 4.0f + (float) Math.sin(theta) * spd,
					0.40f + nextUnit() * 0.25f,
					(i % 3 == 0) ? 0xFFF4B8 : 0xFF8C24
				);
			}
			return;
		}

		boolean isHedp = id.contains("hedp");
		boolean isKz6 = id.contains("kz6") || id.contains("lancet");
		float lightRangeM = isHedp ? 16.0f : (isKz6 ? 34.0f : 26.0f);
		float lightIntensity = isHedp ? 1.55f : (isKz6 ? 3.40f : 2.60f);
		float lightDurationS = isHedp ? 0.20f : 0.38f;
		float scale = isHedp ? 0.65f : (isKz6 ? 1.32f : 1.0f);
		int flashCoreRgb = isHedp ? 0xE6F6FF : 0xFFFCE2;
		int flashEdgeRgb = isHedp ? 0xFFB448 : (isKz6 ? 0xFF7014 : 0xFF9028);

		muzzleBlastPool.spawnBlastFlash(pos[0], pos[1] + 0.35, pos[2], lightRangeM, lightIntensity, lightDurationS);
		submitPointLightWithActiveCamera(
			pos[0], pos[1] + 0.35, pos[2],
			lightRangeM, 1.0f, isHedp ? 0.88f : 0.72f, isHedp ? 0.62f : 0.28f, lightIntensity
		);

		muzzleBlastPool.spawnBillboard(
			pos[0] + norm.x * 0.18, pos[1] + norm.y * 0.18, pos[2] + norm.z * 0.18,
			norm.x * 1.4f, norm.y * 1.4f + 0.2f, norm.z * 1.4f,
			3.2f, 0.0f,
			0.65f * scale, (isHedp ? 1.35f : 3.4f) * scale,
			(nextUnit() - 0.5f) * 1.8f,
			flashCoreRgb, flashEdgeRgb,
			0.96f, true, true,
			SpriteKind.PIXEL_FLASH,
			isHedp ? 0.12f : 0.16f
		);
		muzzleBlastPool.spawnBillboard(
			pos[0] + norm.x * 0.24, pos[1] + norm.y * 0.24, pos[2] + norm.z * 0.24,
			norm.x * 3.8f * scale, norm.y * 3.8f * scale, norm.z * 3.8f * scale,
			2.6f, 0.15f,
			0.45f * scale, (isHedp ? 1.25f : 2.95f) * scale,
			0.0f,
			flashCoreRgb, flashEdgeRgb,
			0.94f, true, true,
			SpriteKind.SHAPED_JET,
			isHedp ? 0.14f : 0.20f
		);

		int smokeCount = isHedp ? 4 : (isKz6 ? 9 : 7);
		float smokeLifeS = isHedp ? 2.5f : 7.0f;
		for (int i = 0; i < smokeCount; i++) {
			double theta = (2.0 * Math.PI * i) / smokeCount + nextUnit() * 0.3;
			float rSpd = (0.9f + nextUnit() * 1.8f) * scale;
			muzzleBlastPool.spawnBillboard(
				pos[0] + norm.x * (0.2 + i * 0.12),
				pos[1] + norm.y * (0.2 + i * 0.12),
				pos[2] + norm.z * (0.2 + i * 0.12),
				norm.x * (1.8f + nextUnit() * 1.5f) + (float) Math.cos(theta) * rSpd,
				norm.y * 1.6f + 1.8f + nextUnit() * 2.4f,
				norm.z * (1.8f + nextUnit() * 1.5f) + (float) Math.sin(theta) * rSpd,
				0.95f, 0.52f,
				(isHedp ? 0.45f : 1.35f) * scale, (isHedp ? 1.65f : 4.65f) * scale,
				(nextUnit() - 0.5f) * 1.1f,
				0x1E1C1A, 0x565450,
				0.84f, false, true,
				SpriteKind.SMOKE,
				smokeLifeS + nextUnit() * 1.5f
			);
		}

		int fragSprites = isHedp ? 2 : (isKz6 ? 6 : 4);
		for (int i = 0; i < fragSprites; i++) {
			double theta = (2.0 * Math.PI * i) / fragSprites + nextUnit() * 0.4;
			muzzleBlastPool.spawnBillboard(
				pos[0] + norm.x * 0.12, pos[1] + norm.y * 0.12, pos[2] + norm.z * 0.12,
				norm.x * 4.0f + (float) Math.cos(theta) * 3.2f,
				norm.y * 4.0f + 1.4f + nextUnit() * 2.2f,
				norm.z * 4.0f + (float) Math.sin(theta) * 3.2f,
				2.4f, -0.25f,
				0.26f * scale, 0.85f * scale,
				(nextUnit() - 0.5f) * 2.6f,
				0xFFF6C8, 0xFF7C1C,
				0.88f, true, true,
				SpriteKind.FRAG_SPARK,
				0.24f + nextUnit() * 0.10f
			);
		}

		int sparkCount = isHedp ? 18 : (isKz6 ? 42 : 32);
		Vector3f refUp = Math.abs(norm.y) > 0.9f ? new Vector3f(1, 0, 0) : new Vector3f(0, 1, 0);
		Vector3f tanA = norm.cross(refUp, new Vector3f()).normalize();
		Vector3f tanB = norm.cross(tanA, new Vector3f()).normalize();
		for (int i = 0; i < sparkCount; i++) {
			double phi = (2.0 * Math.PI * i) / sparkCount + nextUnit() * 0.25;
			float spread = 0.25f + nextUnit() * 0.72f;
			float spd = (11.0f + nextUnit() * 15.0f) * Math.min(scale, 1.3f);
			float vx = (norm.x + tanA.x * (float) Math.cos(phi) * spread + tanB.x * (float) Math.sin(phi) * spread) * spd;
			float vy = (norm.y + tanA.y * (float) Math.cos(phi) * spread + tanB.y * (float) Math.sin(phi) * spread) * spd + 1.5f;
			float vz = (norm.z + tanA.z * (float) Math.cos(phi) * spread + tanB.z * (float) Math.sin(phi) * spread) * spd;
			muzzleBlastPool.spawnSpark(
				pos[0] + norm.x * 0.08, pos[1] + norm.y * 0.08, pos[2] + norm.z * 0.08,
				vx, vy, vz,
				0.34f + nextUnit() * 0.30f,
				(i % 4 == 0) ? flashCoreRgb : 0xFF8C22
			);
		}

		if (!isHedp) {
			muzzleBlastPool.spawnShockwaveRing(pos[0], pos[1] + 0.08, pos[2], 0.5f, isKz6 ? 5.8f : 4.2f, 0.30f, 0xFFC278);
			double floorY = Math.floor(pos[1]);
			int clodCount = isKz6 ? 18 : 14;
			for (int i = 0; i < clodCount; i++) {
				double theta = (2.0 * Math.PI * i) / clodCount + nextUnit() * 0.3;
				float spd = (3.4f + nextUnit() * 5.8f) * Math.min(scale, 1.25f);
				muzzleBlastPool.spawnDirtClod(
					pos[0] + norm.x * 0.12, pos[1] + norm.y * 0.12, pos[2] + norm.z * 0.12,
					norm.x * 2.2f + (float) Math.cos(theta) * spd,
					3.8f + nextUnit() * 5.2f,
					norm.z * 2.2f + (float) Math.sin(theta) * spd,
					floorY,
					0.055f + nextUnit() * 0.065f,
					(i & 1) == 0 ? 0x3D3A36 : 0x564A3E,
					0.95f + nextUnit() * 0.65f
				);
			}
		}
	}

	public void emitShahedTwoStageExplosion(double[] pos, float[] normal, boolean airburst) {
		if (pos == null || pos.length < 3 || !Double.isFinite(pos[0]) || !Double.isFinite(pos[1]) || !Double.isFinite(pos[2])) {
			return;
		}
		Vector3f norm = normalizeOrUp(normal);

		// Stage 1: Blinding neighborhood-scale flash (75 m range, peak 6.50, 0.95 s) + ~13 m fireball + 32 m shockwave.
		muzzleBlastPool.spawnBlastFlash(pos[0], pos[1] + 1.8, pos[2], 75.0f, 6.50f, 0.95f);
		submitPointLightWithActiveCamera(pos[0], pos[1] + 1.8, pos[2], 75.0f, 1.0f, 0.46f, 0.10f, 6.50f);

		muzzleBlastPool.spawnBillboard(
			pos[0], pos[1] + 1.2, pos[2],
			0.0f, 0.8f, 0.0f,
			2.2f, 0.1f,
			2.4f, 8.2f,
			0.0f,
			0xFFFFF0, 0xFF8C1C,
			0.98f, true, true,
			SpriteKind.PIXEL_FLASH,
			0.22f
		);
		muzzleBlastPool.spawnBillboard(
			pos[0], pos[1] + 1.4, pos[2],
			0.0f, 0.4f, 0.0f,
			0.9f, 0.0f,
			1.6f, 9.2f,
			0.0f,
			0xDCE6F0, 0x9AA6B4,
			0.54f, false, false,
			SpriteKind.SHOCK_DOME,
			0.34f
		);

		for (int i = 0; i < 12; i++) {
			double theta = (2.0 * Math.PI * i) / 12.0 + nextUnit() * 0.25;
			float rSpd = 3.5f + nextUnit() * 5.2f;
			muzzleBlastPool.spawnBillboard(
				pos[0] + Math.cos(theta) * 1.4,
				pos[1] + 0.8 + nextUnit() * 1.6,
				pos[2] + Math.sin(theta) * 1.4,
				(float) Math.cos(theta) * rSpd,
				4.2f + nextUnit() * 5.4f,
				(float) Math.sin(theta) * rSpd,
				1.35f, 1.65f,
				1.8f + nextUnit() * 0.7f,
				5.8f + nextUnit() * 1.6f,
				(nextUnit() - 0.5f) * 2.2f,
				(i % 3 == 0) ? 0xFFFCE2 : 0xFFAE34,
				0xD82C08,
				0.95f, true, true,
				SpriteKind.VOXEL_FLAME,
				0.65f + nextUnit() * 0.35f
			);
		}
		for (int i = 0; i < 10; i++) {
			double theta = (2.0 * Math.PI * i) / 10.0;
			float rSpd = 3.2f + nextUnit() * 3.8f;
			muzzleBlastPool.spawnBillboard(
				pos[0] + Math.cos(theta) * 1.8, pos[1] + 1.0, pos[2] + Math.sin(theta) * 1.8,
				(float) Math.cos(theta) * rSpd,
				2.8f + nextUnit() * 3.4f,
				(float) Math.sin(theta) * rSpd,
				0.72f, 0.55f,
				2.2f, 6.8f + nextUnit() * 2.4f,
				(nextUnit() - 0.5f) * 1.0f,
				0x24211E, 0x5E5A56,
				0.84f, false, true,
				SpriteKind.SMOKE,
				14.0f + nextUnit() * 4.5f
			);
		}

		for (int i = 0; i < 36; i++) {
			double phi = (2.0 * Math.PI * i) / 36.0 + nextUnit() * 0.25;
			float spd = 12.0f + nextUnit() * 18.0f;
			float vy = airburst ? ((nextUnit() * 2.0f - 1.0f) * spd) : (5.5f + nextUnit() * 12.0f);
			muzzleBlastPool.spawnSpark(
				pos[0] + norm.x * 0.3, pos[1] + 0.6, pos[2] + norm.z * 0.3,
				(float) Math.cos(phi) * spd,
				vy,
				(float) Math.sin(phi) * spd,
				0.65f + nextUnit() * 0.55f,
				(i % 3 == 0) ? 0xFFF4C0 : 0xFF7B1C
			);
		}

		if (airburst) {
			muzzleBlastPool.spawnBillboard(
				pos[0], pos[1], pos[2],
				0.0f, 0.0f, 0.0f,
				1.4f, 0.0f,
				1.4f, 6.5f,
				0.0f,
				0xFFF8D0, 0xFF821C,
				0.92f, true, true,
				SpriteKind.AIRBURST_STAR,
				0.28f
			);
		} else {
			muzzleBlastPool.spawnShockwaveRing(pos[0], pos[1] + 0.12, pos[2], 1.2f, 32.0f, 0.68f, 0xFFD29A);
			double floorY = Math.floor(pos[1]);
			for (int i = 0; i < 56; i++) {
				double theta = (2.0 * Math.PI * i) / 56.0 + nextUnit() * 0.2;
				float spd = 6.5f + nextUnit() * 14.5f;
				muzzleBlastPool.spawnDirtClod(
					pos[0] + Math.cos(theta) * 0.8, pos[1] + 0.25, pos[2] + Math.sin(theta) * 0.8,
					norm.x * 3.0f + (float) Math.cos(theta) * spd,
					7.5f + nextUnit() * 11.5f,
					norm.z * 3.0f + (float) Math.sin(theta) * spd,
					floorY,
					0.08f + nextUnit() * 0.08f,
					(i % 3 == 0) ? 0xFF7B1C : ((i & 1) == 0 ? 0x3A2A1C : 0x262422),
					1.35f + nextUnit() * 0.95f
				);
			}
		}

		// Stage 2: delayed (~0.25 s) ~30 m billowing mushroom & ember crown expansion.
		muzzleBlastPool.scheduleShahedStage2(pos[0], pos[1], pos[2], airburst, 0.25f);
	}

	public void emitRatoLaunchPlume(double[] pos, float[] dir) {
		if (pos == null || pos.length < 3 || !Double.isFinite(pos[0]) || !Double.isFinite(pos[1]) || !Double.isFinite(pos[2])) {
			return;
		}
		Vector3f fwd = normalizeOrDir(dir, 0.0f, 0.35f, -0.94f);
		muzzleBlastPool.spawnBillboard(
			pos[0] - fwd.x * 0.4, pos[1] - fwd.y * 0.4, pos[2] - fwd.z * 0.4,
			-fwd.x * 3.2f, -fwd.y * 3.2f + 0.3f, -fwd.z * 3.2f,
			2.6f, 0.2f,
			0.45f, 1.35f,
			0.0f,
			0xFFFCE2, 0xFF8C20,
			0.94f, true, true,
			SpriteKind.PIXEL_FLASH,
			0.14f
		);
		for (int i = 0; i < 8; i++) {
			float d = 0.35f + i * 0.42f;
			float spd = 5.5f + nextUnit() * 5.0f;
			muzzleBlastPool.spawnBillboard(
				pos[0] - fwd.x * d + (nextUnit() - 0.5f) * 0.35,
				pos[1] - fwd.y * d + (nextUnit() - 0.5f) * 0.25,
				pos[2] - fwd.z * d + (nextUnit() - 0.5f) * 0.35,
				-fwd.x * spd + (nextUnit() - 0.5f) * 1.4f,
				-fwd.y * spd + 0.45f + nextUnit() * 0.6f,
				-fwd.z * spd + (nextUnit() - 0.5f) * 1.4f,
				1.35f, 0.32f,
				0.42f, 1.95f + nextUnit() * 0.65f,
				(nextUnit() - 0.5f) * 1.4f,
				(i < 2) ? 0xFFF2D4 : 0xE6E2D8, 0x8E8B84,
				0.78f, false, true,
				SpriteKind.RATO_PLUME,
				2.8f + nextUnit() * 1.2f
			);
		}
		for (int i = 0; i < 12; i++) {
			muzzleBlastPool.spawnSpark(
				pos[0] - fwd.x * 0.45, pos[1] - fwd.y * 0.45, pos[2] - fwd.z * 0.45,
				-fwd.x * (8.0f + nextUnit() * 7.0f) + (nextUnit() - 0.5f) * 3.0f,
				-fwd.y * (8.0f + nextUnit() * 7.0f) + (nextUnit() - 0.5f) * 2.5f,
				-fwd.z * (8.0f + nextUnit() * 7.0f) + (nextUnit() - 0.5f) * 3.0f,
				0.28f + nextUnit() * 0.20f,
				(i & 1) == 0 ? 0xFFF4B8 : 0xFF8820
			);
		}
	}

	public void emitPropwashDust(double[] pos, float aglM) {
		emitPropwashDust(pos, aglM, PROF_DIRT.dustRgb());
	}

	private void emitPropwashDust(double[] pos, float aglM, int dustRgb) {
		if (pos == null || pos.length < 3 || !Double.isFinite(pos[0]) || !Double.isFinite(pos[1]) || !Double.isFinite(pos[2])
			|| !Float.isFinite(aglM) || aglM <= 0.02f || aglM >= 3.5f) {
			return;
		}
		if (muzzleBlastPool.customBillboards().size() >= (MuzzleBlastPool.MAX_BILLBOARDS * 75) / 100) {
			return;
		}
		float washStrength = 1.0f - (aglM / 3.5f);
		double groundY = pos[1] - aglM + 0.14;
		for (int i = 0; i < 3; i++) {
			double theta = (2.0 * Math.PI * i) / 3.0 + nextUnit() * 0.6;
			float rSpd = (1.6f + nextUnit() * 1.8f) * (0.45f + 0.55f * washStrength);
			muzzleBlastPool.spawnBillboard(
				pos[0] + Math.cos(theta) * 0.28, groundY, pos[2] + Math.sin(theta) * 0.28,
				(float) Math.cos(theta) * rSpd,
				0.28f + 0.35f * washStrength,
				(float) Math.sin(theta) * rSpd,
				1.9f, 0.06f,
				0.24f, 0.95f + 0.65f * washStrength,
				(nextUnit() - 0.5f) * 1.4f,
				dustRgb, 0x8E8A84,
				0.48f * (0.5f + 0.5f * washStrength), false, false,
				SpriteKind.PROP_DUST,
				1.05f + nextUnit() * 0.45f
			);
		}
	}

	public void emitEwPulse(double[] pos, float radiusM) {
		if (pos == null || pos.length < 3 || !Double.isFinite(pos[0]) || !Double.isFinite(pos[1]) || !Double.isFinite(pos[2])) {
			return;
		}
		if (muzzleBlastPool.customBillboards().size() >= (MuzzleBlastPool.MAX_BILLBOARDS * 75) / 100) {
			return;
		}
		float safeRad = Float.isFinite(radiusM) ? Math.clamp(radiusM * 0.18f, 2.2f, 7.5f) : 3.5f;
		muzzleBlastPool.spawnBillboard(
			pos[0], pos[1] + 0.35, pos[2],
			0.0f, 0.05f, 0.0f,
			0.5f, 0.0f,
			0.45f, safeRad,
			0.15f,
			0x8AD8FF, 0x3D82C4,
			0.24f, false, false,
			SpriteKind.EW_PULSE,
			0.90f
		);
	}

	public void tickFuelFirePatches(float dtS) {
		tickFuelFirePatches(dtS, null);
	}

	public void tickFuelFirePatches(float dtS, DetachedTurretSim.SolidBlockQuery solidQuery) {
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		var patches = worldState.fuelFirePatches();
		if (patches.isEmpty()) {
			return;
		}
		float timeS = (tickCounter * TICK_DT_S);
		for (ActiveFuelFirePatch patch : patches) {
			if (patch.remainingS() <= 0.0f) {
				continue;
			}
			double[] p = patch.pos();
			float r = Math.clamp(patch.radiusM(), 0.8f, 6.0f);
			// Spec: 12 m warm flickering point light per active fuel fire patch.
			float flicker = 1.50f + 0.35f * (float) Math.sin(timeS * 14.0f + patch.patchId() * 1.9f);
			submitPointLightWithActiveCamera(p[0], p[1] + 0.65, p[2], 12.0f, 1.0f, 0.52f, 0.14f, flicker);

			if (muzzleBlastPool.customBillboards().size() >= (MuzzleBlastPool.MAX_BILLBOARDS * 80) / 100) {
				continue;
			}
			double ang = nextUnit() * Math.PI * 2.0;
			double dist = nextUnit() * r * 0.72;
			double fx = p[0] + Math.cos(ang) * dist;
			double fz = p[2] + Math.sin(ang) * dist;
			double fy = p[1] + 0.20;
			if (solidQuery != null) {
				var surf = solidQuery.surfaceHeightBelow(fx, p[1] + 1.0, fz, 2.5);
				if (surf.isPresent()) {
					fy = surf.getAsDouble() + 0.16;
				}
			}
			muzzleBlastPool.spawnBillboard(
				fx, fy, fz,
				(nextUnit() - 0.5f) * 0.45f,
				1.6f + nextUnit() * 1.8f,
				(nextUnit() - 0.5f) * 0.45f,
				1.2f, 1.25f,
				0.42f + nextUnit() * 0.22f,
				1.05f + nextUnit() * 0.45f,
				(nextUnit() - 0.5f) * 1.2f,
				0xFFF4AA, 0xDC3408,
				0.90f, true, true,
				SpriteKind.VOXEL_FLAME,
				0.42f + nextUnit() * 0.24f
			);
			if ((tickCounter & 1L) == 0L) {
				muzzleBlastPool.spawnBillboard(
					fx, fy + 0.45, fz,
					(nextUnit() - 0.5f) * 0.6f,
					1.9f + nextUnit() * 1.4f,
					(nextUnit() - 0.5f) * 0.6f,
					0.65f, 0.48f,
					0.48f, 1.85f + nextUnit() * 0.65f,
					(nextUnit() - 0.5f) * 1.0f,
					0x262422, 0x5A5652,
					0.74f, false, true,
					SpriteKind.SMOKE,
					2.8f + nextUnit() * 1.2f
				);
			}
		}
	}

	private static void submitPointLightWithActiveCamera(
		double x, double y, double z,
		float rangeM,
		float r, float g, float b,
		float intensity
	) {
		Minecraft mc = Minecraft.getInstance();
		double camX;
		double camY;
		double camZ;
		if (mc != null && mc.gameRenderer != null && mc.gameRenderer.mainCamera() != null
			&& mc.gameRenderer.mainCamera().isInitialized()) {
			Vec3 cam = mc.gameRenderer.mainCamera().position();
			camX = cam.x;
			camY = cam.y;
			camZ = cam.z;
		} else {
			camX = Sector0ShaderBridge.frameCamX();
			camY = Sector0ShaderBridge.frameCamY();
			camZ = Sector0ShaderBridge.frameCamZ();
		}
		Sector0ShaderBridge.addPointLight(x, y, z, camX, camY, camZ, rangeM, r, g, b, intensity);
	}

	private static TerrainProfile sampleTerrainProfile(ClientLevel level, double x, double y, double z) {
		if (level == null || !Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) {
			return PROF_DIRT;
		}
		BlockPos hitPos = BlockPos.containing(x, y, z);
		BlockState hitState = level.getBlockState(hitPos);
		return hitState.isAir() ? PROF_DIRT : classifyTerrain(hitState);
	}

	private static boolean isPointAirborne(double[] pos, DetachedTurretSim.SolidBlockQuery solidQuery) {
		if (pos == null || pos.length < 3 || solidQuery == null) {
			return false;
		}
		return solidQuery.surfaceHeightBelow(pos[0], pos[1], pos[2], 0.45).isEmpty();
	}

	private static Vector3f normalizeOrUp(float[] v) {
		return normalizeOrDir(v, 0.0f, 1.0f, 0.0f);
	}

	private static Vector3f normalizeOrDir(float[] v, float dx, float dy, float dz) {
		if (v != null && v.length >= 3 && Float.isFinite(v[0]) && Float.isFinite(v[1]) && Float.isFinite(v[2])) {
			float lenSq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
			if (lenSq > 1e-6f) {
				float inv = 1.0f / (float) Math.sqrt(lenSq);
				return new Vector3f(v[0] * inv, v[1] * inv, v[2] * inv);
			}
		}
		return new Vector3f(dx, dy, dz).normalize();
	}

	private static float[] normalizeOrVel(float[] vel, float yawRad, float pitchRad) {
		if (vel != null && vel.length >= 3 && Float.isFinite(vel[0]) && Float.isFinite(vel[1]) && Float.isFinite(vel[2])) {
			float lenSq = vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2];
			if (lenSq > 1e-4f) {
				float inv = 1.0f / (float) Math.sqrt(lenSq);
				return new float[] {vel[0] * inv, vel[1] * inv, vel[2] * inv};
			}
		}
		float cp = (float) Math.cos(pitchRad);
		return new float[] {
			(float) -Math.sin(yawRad) * cp,
			(float) Math.sin(pitchRad),
			(float) -Math.cos(yawRad) * cp
		};
	}

	private void triggerImpactVisualGlare(ClientLevel level, double bx, double by, double bz, float tntEqKg) {
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.gameRenderer == null || mc.gameRenderer.mainCamera() == null
			|| !mc.gameRenderer.mainCamera().isInitialized()) {
			return;
		}
		Camera cam = mc.gameRenderer.mainCamera();
		float scale = computeBlastVisualScale(tntEqKg);
		double flashY = by + 0.65 * scale;
		Vec3 eye = cam.position();
		double dx = bx - eye.x;
		double dy = flashY - eye.y;
		double dz = bz - eye.z;
		double dist = Math.sqrt(dx * dx + dy * dy + dz * dz);
		double maxRange = 55.0 * scale;
		if (!Double.isFinite(dist) || dist > maxRange) {
			return;
		}
		boolean closeWash = dist < 8.5 * scale;
		if (!closeWash && dist > 1e-3) {
			var fwd = cam.forwardVector();
			double dot = (dx * fwd.x() + dy * fwd.y() + dz * fwd.z()) / dist;
			if (dot <= -0.15) {
				return;
			}
		}
		if (dist > 1.8 && mc.player != null) {
			BlockHitResult hit = level.clip(new ClipContext(
				eye, new Vec3(bx, flashY, bz), ClipContext.Block.VISUAL, ClipContext.Fluid.NONE, mc.player
			));
			if (hit.getType() != HitResult.Type.MISS && hit.getLocation().distanceTo(eye) < dist - 1.5) {
				return;
			}
		}
		float prox = Math.clamp(1.0f - (float) (dist / maxRange), 0.0f, 1.0f);
		float strength = Math.clamp((float) Math.pow(prox, 1.35) * (0.45f + 0.35f * Math.clamp(scale, 0.5f, 2.0f)), 0.08f, 0.85f);
		float durationS = Math.clamp(0.14f + 0.05f * scale, 0.14f, 0.28f);
		boolean seatEnclosed = ConcussionController.isLocalPlayerEnclosed(worldState, assets);
		OpticsState optics = Sector0ClientMod.opticsState();
		boolean firstPersonDayOptic = optics.firstPersonOptics() && !optics.isFlirActive() && !optics.isNvgActive();
		ConcussionController.shared().triggerVisualGlare(
			bx, flashY, bz, strength, durationS, closeWash, seatEnclosed, firstPersonDayOptic
		);
	}

	private static float nextUnit(int[] state) {
		int h = (++state[0]) * 747796405 + 289133645;
		h = ((h >>> ((h >>> 28) + 4)) ^ h) * 277803737;
		h = h ^ (h >>> 22);
		return (h & 0xFFFF) / 65535.0f;
	}

	private static void emitImpactVfx(
		MuzzleBlastPool pool,
		ProjectileImpact impact,
		TerrainProfile prof,
		double camDistM,
		DetachedTurretSim.SolidBlockQuery solidQuery,
		int[] rng
	) {
		float budgetScale = pool.computeAdaptiveBudgetScale(camDistM);
		pool.onProjectileImpact(impact, solidQuery, budgetScale, camDistM, prof.sparkable());

		double[] pos = impact.pos();
		float[] n = impact.normal();
		float[] inDirRaw = impact.inDir();
		float tnt = Float.isFinite(impact.tntEqKg()) ? Math.max(0.0f, impact.tntEqKg()) : 0.0f;
		float caliber = Float.isFinite(impact.caliberMm()) ? Math.max(0.0f, impact.caliberMm()) : 0.0f;
		boolean hitVehicle = impact.hitVehicleId().isPresent();
		double floorY = Math.floor(pos[1]);
		if (solidQuery != null) {
			var surf = solidQuery.surfaceHeightBelow(pos[0], pos[1] + 0.6, pos[2], 6.0);
			if (surf.isPresent()) {
				floorY = surf.getAsDouble();
			}
		}

		Vector3f normal = new Vector3f(
			Float.isFinite(n[0]) ? n[0] : 0.0f,
			Float.isFinite(n[1]) ? n[1] : 1.0f,
			Float.isFinite(n[2]) ? n[2] : 0.0f
		);
		if (normal.lengthSquared() < 1e-6f) {
			normal.set(0.0f, 1.0f, 0.0f);
		} else {
			normal.normalize();
		}
		Vector3f inDir = new Vector3f(
			Float.isFinite(inDirRaw[0]) ? inDirRaw[0] : 0.0f,
			Float.isFinite(inDirRaw[1]) ? inDirRaw[1] : -1.0f,
			Float.isFinite(inDirRaw[2]) ? inDirRaw[2] : 0.0f
		);
		if (inDir.lengthSquared() < 1e-6f) {
			inDir.set(-normal.x, -normal.y, -normal.z);
		} else {
			inDir.normalize();
		}

		// Route 1: Catastrophic ammo cookoff / turret toss.
		if (impact.kind() == com.sector0.client.protocol.Sector0Messages.ImpactKind.TURRET_TOSS) {
			float tossScale = computeBlastVisualScale(Math.max(tnt, 12.0f));
			pool.spawnBlastFlash(pos[0], pos[1] + 0.8, pos[2], 78.0f, 4.8f, 0.28f);
			pool.spawnBillboard(
				pos[0], pos[1] + 0.7, pos[2],
				0.0f, 0.3f, 0.0f,
				1.2f, 0.0f,
				0.9f * tossScale, 4.2f * tossScale,
				0.0f,
				0xD8E2EC, 0x9AA8B6,
				0.48f, false, false,
				SpriteKind.SHOCK_DOME,
				0.24f
			);
			int fireCount = Math.max(6, Math.round(16 * budgetScale));
			for (int i = 0; i < fireCount; i++) {
				double theta = (2.0 * Math.PI * i) / fireCount + nextUnit(rng) * 0.3;
				float rSpd = 0.8f + nextUnit(rng) * 3.4f;
				pool.spawnBillboard(
					pos[0] + Math.cos(theta) * 0.45,
					pos[1] + 0.15 + nextUnit(rng) * 0.7,
					pos[2] + Math.sin(theta) * 0.45,
					(float) Math.cos(theta) * rSpd,
					4.5f + nextUnit(rng) * 6.8f,
					(float) Math.sin(theta) * rSpd,
					1.8f, 1.6f,
					0.65f + nextUnit(rng) * 0.25f,
					2.45f + nextUnit(rng) * 1.10f,
					(nextUnit(rng) - 0.5f) * 3.2f,
					(i % 3 == 0) ? 0xFFFFE0 : 0xFFCC38,
					0xDC2608,
					0.94f, true, true,
					SpriteKind.FIRE,
					0.58f + nextUnit(rng) * 0.34f
				);
			}
			int smokeCount = Math.max(6, Math.round(16 * budgetScale));
			for (int i = 0; i < smokeCount; i++) {
				double theta = (2.0 * Math.PI * i) / smokeCount;
				float rSpd = 1.6f + nextUnit(rng) * 3.2f;
				int startCol = (i < 3) ? 0x5A3624 : 0x1E1C1A;
				pool.spawnBillboard(
					pos[0] + Math.cos(theta) * 0.5,
					pos[1] + 0.45,
					pos[2] + Math.sin(theta) * 0.5,
					(float) Math.cos(theta) * rSpd,
					3.2f + nextUnit(rng) * 4.0f,
					(float) Math.sin(theta) * rSpd,
					0.85f, 0.75f,
					0.85f * tossScale,
					(3.2f + nextUnit(rng) * 1.3f) * tossScale,
					(nextUnit(rng) - 0.5f) * 1.2f,
					startCol, 0x66625E,
					0.86f, false, true,
					SpriteKind.SMOKE,
					10.0f + nextUnit(rng) * 5.0f
				);
			}
			if (camDistM <= 120.0) {
				int debrisCount = Math.max(6, Math.round(24 * budgetScale));
				for (int i = 0; i < debrisCount; i++) {
					double theta = (2.0 * Math.PI * i) / debrisCount + nextUnit(rng) * 0.2;
					float spd = 4.0f + nextUnit(rng) * 7.5f;
					int debrisCol = (i % 4 == 0) ? 0xFF7B1C : ((i & 1) == 0 ? 0x262422 : 0x4A4640);
					pool.spawnDirtClod(
						pos[0], pos[1] + 0.45, pos[2],
						(float) Math.cos(theta) * spd,
						5.5f + nextUnit(rng) * 7.2f,
						(float) Math.sin(theta) * spd,
						floorY,
						0.07f + nextUnit(rng) * 0.08f,
						debrisCol,
						1.25f + nextUnit(rng) * 0.85f
					);
				}
			}
			return;
		}

		// Route 2: Roof blowout panel flame jet.
		if (impact.kind() == com.sector0.client.protocol.Sector0Messages.ImpactKind.BLOWOUT) {
			pool.spawnBlastFlash(pos[0], pos[1] + 0.8, pos[2], 36.0f, 2.8f, 0.20f);
			int fireCount = Math.max(4, Math.round(10 * budgetScale));
			for (int i = 0; i < fireCount; i++) {
				pool.spawnBillboard(
					pos[0] + (nextUnit(rng) - 0.5f) * 0.5,
					pos[1] + 0.25 + nextUnit(rng) * 0.6,
					pos[2] + (nextUnit(rng) - 0.5f) * 0.5,
					(nextUnit(rng) - 0.5f) * 1.4f,
					6.5f + nextUnit(rng) * 5.2f,
					(nextUnit(rng) - 0.5f) * 1.4f,
					1.4f, 2.2f,
					0.42f, 1.45f + nextUnit(rng) * 0.35f,
					(nextUnit(rng) - 0.5f) * 3.0f,
					0xFFF8C0, 0xF05212,
					0.92f, true, true,
					SpriteKind.FIRE,
					0.44f + nextUnit(rng) * 0.20f
				);
			}
			int smokeCount = Math.max(3, Math.round(8 * budgetScale));
			for (int i = 0; i < smokeCount; i++) {
				pool.spawnBillboard(
					pos[0] + (nextUnit(rng) - 0.5f) * 0.45,
					pos[1] + 0.6,
					pos[2] + (nextUnit(rng) - 0.5f) * 0.45,
					(nextUnit(rng) - 0.5f) * 1.2f,
					4.8f + nextUnit(rng) * 3.0f,
					(nextUnit(rng) - 0.5f) * 1.2f,
					0.95f, 1.1f,
					0.50f, 2.40f + nextUnit(rng) * 0.6f,
					(nextUnit(rng) - 0.5f) * 1.5f,
					0xDCD8CE, 0x6A6864,
					0.76f, false, true,
					SpriteKind.SMOKE,
					2.6f + nextUnit(rng) * 1.2f
				);
			}
			return;
		}

		// Route 3: Glancing ricochet (directional tangent spray + brief flash + metallic chips + wisps).
		if (impact.kind() == com.sector0.client.protocol.Sector0Messages.ImpactKind.RICOCHET) {
			float inDotN = inDir.dot(normal);
			Vector3f tangent = new Vector3f(
				inDir.x - normal.x * inDotN,
				inDir.y - normal.y * inDotN,
				inDir.z - normal.z * inDotN
			);
			if (tangent.lengthSquared() < 1e-4f) {
				Vector3f refUp = Math.abs(normal.y) > 0.9f
					? new Vector3f(1.0f, 0.0f, 0.0f)
					: new Vector3f(0.0f, 1.0f, 0.0f);
				normal.cross(refUp, tangent).normalize();
			} else {
				tangent.normalize();
			}
			pool.spawnBlastFlash(
				pos[0] + normal.x * 0.2, pos[1] + normal.y * 0.2, pos[2] + normal.z * 0.2,
				caliber >= 40.0f ? 15.0f : 10.5f,
				caliber >= 40.0f ? 1.8f : 1.1f,
				0.09f
			);
			pool.spawnBillboard(
				pos[0] + normal.x * 0.10, pos[1] + normal.y * 0.10, pos[2] + normal.z * 0.10,
				tangent.x * 2.2f + normal.x * 1.0f,
				tangent.y * 2.2f + normal.y * 1.0f + 0.35f,
				tangent.z * 2.2f + normal.z * 1.0f,
				3.4f, 0.2f,
				0.26f, 0.92f,
				(nextUnit(rng) - 0.5f) * 2.5f,
				0xFFFFE4, 0xFF9624,
				0.94f, true, true,
				SpriteKind.FLASH,
				0.12f
			);
			int wisps = Math.max(2, Math.round(4 * budgetScale));
			for (int i = 0; i < wisps; i++) {
				float spd = 1.6f + nextUnit(rng) * 2.4f;
				pool.spawnBillboard(
					pos[0] + tangent.x * (i * 0.18), pos[1] + tangent.y * (i * 0.18), pos[2] + tangent.z * (i * 0.18),
					tangent.x * spd + normal.x * 0.8f + (nextUnit(rng) - 0.5f) * 0.6f,
					tangent.y * spd + normal.y * 0.8f + 0.45f,
					tangent.z * spd + normal.z * 0.8f + (nextUnit(rng) - 0.5f) * 0.6f,
					1.6f, 0.28f,
					0.16f, 0.85f + nextUnit(rng) * 0.35f,
					(nextUnit(rng) - 0.5f) * 1.2f,
					0xD6D8DC, 0x7A7D82,
					0.54f, false, true,
					SpriteKind.WISP,
					1.2f + nextUnit(rng) * 1.0f
				);
			}
			if (camDistM <= 96.0) {
				int chips = Math.max(3, Math.round(8 * budgetScale));
				for (int i = 0; i < chips; i++) {
					float spd = 5.0f + nextUnit(rng) * 7.5f;
					pool.spawnDirtClod(
						pos[0] + normal.x * 0.08, pos[1] + normal.y * 0.08, pos[2] + normal.z * 0.08,
						tangent.x * spd + normal.x * (1.2f + nextUnit(rng) * 2.2f) + (nextUnit(rng) - 0.5f) * 2.4f,
						tangent.y * spd + normal.y * 1.8f + 1.4f + nextUnit(rng) * 2.5f,
						tangent.z * spd + normal.z * (1.2f + nextUnit(rng) * 2.2f) + (nextUnit(rng) - 0.5f) * 2.4f,
						floorY,
						0.035f + nextUnit(rng) * 0.035f,
						(i & 1) == 0 ? 0x9AA0A8 : 0x363A40,
						0.65f + nextUnit(rng) * 0.45f
					);
				}
			}
			return;
		}

		// Route 4: Explosive Terrain / Infantry Detonation (full 4-phase proving-ground blast).
		boolean terrainBlast = (tnt > 0.0f && !hitVehicle)
			|| (impact.kind() == com.sector0.client.protocol.Sector0Messages.ImpactKind.TERRAIN_BLAST && !hitVehicle);
		if (terrainBlast) {
			float effTnt = tnt > 0.0f ? tnt : 3.4f;
			float s = computeBlastVisualScale(effTnt);
			boolean heavyRocketBlast = caliber >= 100.0f || effTnt >= 5.0f;
			float rocketBoost = heavyRocketBlast ? 1.28f : 1.0f;

			// Phase 0 (0..160 ms): Blinding flash + dynamic BlastFlash light + Wilson condensation SHOCK_DOME.
			float flashRange = Math.clamp((38.0f + 24.0f * s) * rocketBoost, 28.0f, 118.0f);
			float flashPeak = Math.clamp((2.2f + 1.5f * s) * rocketBoost, 2.0f, 6.5f);
			float flashLife = Math.clamp((0.18f + 0.06f * s) * (heavyRocketBlast ? 1.20f : 1.0f), 0.18f, 0.36f);
			pool.spawnBlastFlash(pos[0], pos[1] + 0.65 * s, pos[2], flashRange, flashPeak, flashLife);

			int flashCount = heavyRocketBlast ? 3 : (s >= 1.15f ? 2 : 1);
			for (int i = 0; i < flashCount; i++) {
				pool.spawnBillboard(
					pos[0] + (nextUnit(rng) - 0.5f) * 0.30 * s,
					pos[1] + 0.30 + i * 0.40 * s,
					pos[2] + (nextUnit(rng) - 0.5f) * 0.30 * s,
					(nextUnit(rng) - 0.5f) * 1.4f, 1.5f + i * 1.4f, (nextUnit(rng) - 0.5f) * 1.4f,
					3.4f, 0.25f,
					0.68f * s * rocketBoost, (1.55f + 1.05f * nextUnit(rng)) * s * rocketBoost,
					(nextUnit(rng) - 0.5f) * 2.5f,
					0xFFFEE8, 0xFF8C24,
					0.98f, true, true,
					SpriteKind.FLASH,
					(0.10f + nextUnit(rng) * 0.07f) * (heavyRocketBlast ? 1.22f : 1.0f)
				);
			}
			if (s >= 0.85f || heavyRocketBlast) {
				pool.spawnBillboard(
					pos[0], pos[1] + 0.50 * s, pos[2],
					0.0f, 0.35f, 0.0f,
					1.0f, 0.0f,
					0.80f * s, 4.8f * s * rocketBoost,
					0.0f,
					0xDDE6F0, 0x9AA8B6,
					heavyRocketBlast ? 0.56f : 0.48f, false, false,
					SpriteKind.SHOCK_DOME,
					Math.clamp(0.20f + 0.05f * s, 0.20f, 0.34f)
				);
			}

			// Phase 1 (30..850 ms): Multi-stage fireball core + tall dark ejecta column + ground shock-dust skirt + clods.
			int fireCount = Math.max(2, Math.round((4.5f + (heavyRocketBlast ? 5.2f : 3.2f) * s) * budgetScale));
			for (int i = 0; i < fireCount; i++) {
				boolean coreFire = heavyRocketBlast && (i % 3 == 0);
				pool.spawnBillboard(
					pos[0] + (nextUnit(rng) - 0.5f) * (coreFire ? 0.45 : 0.72) * s * rocketBoost,
					pos[1] + 0.28 + nextUnit(rng) * (coreFire ? 0.85 : 0.50) * s,
					pos[2] + (nextUnit(rng) - 0.5f) * (coreFire ? 0.45 : 0.72) * s * rocketBoost,
					(nextUnit(rng) - 0.5f) * (coreFire ? 2.2f : 4.0f) * s,
					(coreFire ? (4.8f + nextUnit(rng) * 4.4f) : (2.6f + nextUnit(rng) * 3.4f)) * s,
					(nextUnit(rng) - 0.5f) * (coreFire ? 2.2f : 4.0f) * s,
					coreFire ? 2.1f : 2.6f, coreFire ? 1.65f : 1.15f,
					(coreFire ? 0.62f : 0.48f) * s * rocketBoost,
					((coreFire ? 2.05f : 1.60f) + nextUnit(rng) * 0.65f) * s * rocketBoost,
					(nextUnit(rng) - 0.5f) * 2.8f,
					coreFire ? 0xFFFAD0 : 0xFFF4B4,
					coreFire ? 0xF05614 : 0xD83208,
					0.92f, true, true,
					SpriteKind.FIRE,
					(coreFire ? 0.42f : 0.28f) + nextUnit(rng) * (heavyRocketBlast ? 0.36f : 0.26f)
				);
			}

			// Tall dark earth/soot ejecta spire (negative buoyancy collapses beneath rising buoyant smoke cap).
			float tiltX = normal.x * 0.85f + inDir.x * 0.15f;
			float tiltZ = normal.z * 0.85f + inDir.z * 0.15f;
			int plumeCount = Math.max(3, Math.round(((heavyRocketBlast ? 9.0f : 6.0f) + 4.5f * s) * budgetScale));
			for (int i = 0; i < plumeCount; i++) {
				double theta = (2.0 * Math.PI * i) / plumeCount + nextUnit(rng) * 0.35;
				float spread = (0.8f + nextUnit(rng) * 1.9f) * s * rocketBoost;
				boolean spire = (i % 10) < 7;
				int startCol = (i % 3 == 0) ? 0x201D1B : blendRgb(0x28231F, prof.dustRgb(), 0.58f);
				pool.spawnBillboard(
					pos[0] + Math.cos(theta) * 0.30 * s,
					pos[1] + 0.35 + (i % 3) * 0.28 * s,
					pos[2] + Math.sin(theta) * 0.30 * s,
					(float) Math.cos(theta) * spread + tiltX * 2.4f,
					((heavyRocketBlast ? 8.2f : 6.2f) + nextUnit(rng) * 6.4f) * s,
					(float) Math.sin(theta) * spread + tiltZ * 2.4f,
					1.30f, -1.40f,
					(spire ? 0.58f : 0.46f) * s * rocketBoost,
					(spire ? (2.55f + nextUnit(rng) * 1.05f) : (1.85f + nextUnit(rng) * 0.70f)) * s * rocketBoost,
					spire ? 0.0f : (nextUnit(rng) - 0.5f) * 1.4f,
					startCol, 0x5E5954,
					0.86f, false, false,
					spire ? SpriteKind.EJECTA_PLUME : SpriteKind.EJECTA_CLUMP,
					(heavyRocketBlast ? 2.15f : 1.65f) + nextUnit(rng) * 1.25f
				);
			}

			// Ground-hugging radial shock-dust skirt + curling rising dust ring.
			int skirtCount = Math.max(3, Math.round(((heavyRocketBlast ? 10.0f : 6.0f) + 3.5f * s) * budgetScale));
			for (int i = 0; i < skirtCount; i++) {
				double theta = (2.0 * Math.PI * i) / skirtCount + nextUnit(rng) * 0.25;
				boolean outerCurl = heavyRocketBlast && (i & 1) == 1;
				float rSpd = ((outerCurl ? 5.2f : 3.4f) + nextUnit(rng) * 3.6f) * s * rocketBoost;
				pool.spawnBillboard(
					pos[0] + Math.cos(theta) * (outerCurl ? 0.85 : 0.45) * s,
					pos[1] + 0.22 + nextUnit(rng) * 0.55,
					pos[2] + Math.sin(theta) * (outerCurl ? 0.85 : 0.45) * s,
					(float) Math.cos(theta) * rSpd,
					(outerCurl ? 1.15f : 0.65f) + nextUnit(rng) * 0.80f,
					(float) Math.sin(theta) * rSpd,
					outerCurl ? 1.90f : 2.35f, outerCurl ? 0.24f : 0.12f,
					0.58f * s * rocketBoost, (2.45f + nextUnit(rng) * 1.10f) * s * rocketBoost,
					(nextUnit(rng) - 0.5f) * 1.3f,
					prof.dustRgb(), 0x847E76,
					outerCurl ? 0.62f : 0.72f, false, false,
					SpriteKind.SMOKE,
					(outerCurl ? 4.2f : 2.9f) + nextUnit(rng) * 2.8f
				);
			}

			if (camDistM <= 145.0) {
				int clodCount = Math.max(4, Math.round(((heavyRocketBlast ? 20.0f : 14.0f) + 9.0f * s) * budgetScale));
				for (int i = 0; i < clodCount; i++) {
					double theta = (2.0 * Math.PI * i) / clodCount + nextUnit(rng) * 0.25;
					float spd = (4.5f + nextUnit(rng) * (heavyRocketBlast ? 9.5f : 7.8f)) * Math.min(s, 1.65f);
					int clodCol = (i & 1) == 0 ? prof.clodRgb() : prof.clodAltRgb();
					pool.spawnDirtClod(
						pos[0], pos[1] + 0.18, pos[2],
						(float) (normal.x * 2.2 + Math.cos(theta) * spd),
						(5.0f + nextUnit(rng) * (heavyRocketBlast ? 9.2f : 7.5f)) * Math.min(s, 1.60f),
						(float) (normal.z * 2.2 + Math.sin(theta) * spd),
						floorY,
						0.05f + nextUnit(rng) * 0.12f,
						clodCol,
						1.15f + nextUnit(rng) * 0.90f
					);
				}
			}

			// Phase 2 (0.8..18.5 s): Anchored low-stem + tall billowing rocket smoke mushroom cap + smoldering crater wisps.
			int smokeCount = Math.max(4, Math.round(((heavyRocketBlast ? 14.0f : 10.0f) + 6.0f * s) * budgetScale));
			for (int i = 0; i < smokeCount; i++) {
				double theta = (2.0 * Math.PI * i) / smokeCount + nextUnit(rng) * 0.30;
				boolean lowerEmber = i < (heavyRocketBlast ? 4 : 3);
				boolean lowStem = !lowerEmber && (i % 3 == 1);
				float rSpd = (lowStem ? (0.70f + nextUnit(rng) * 1.25f) : (1.25f + nextUnit(rng) * 2.35f)) * s * rocketBoost;
				float upSpd = (lowStem ? (0.95f + nextUnit(rng) * 1.35f) : ((heavyRocketBlast ? 3.2f : 2.2f) + nextUnit(rng) * 3.1f)) * s;
				float buoyancy = lowStem ? (0.18f + nextUnit(rng) * 0.10f) : (0.44f + nextUnit(rng) * 0.22f);
				int startCol = lowerEmber ? 0x6A3A20 : ((i % 3 == 0) ? 0x221F1D : prof.dustRgb());
				int endCol = (i % 3 == 0) ? 0x66625E : 0x7E7972;
				float lifeS = Math.clamp((heavyRocketBlast ? 9.5f : 7.5f) + 3.6f * s + nextUnit(rng) * 2.8f, 7.5f, 18.5f);
				pool.spawnBillboard(
					pos[0] + Math.cos(theta) * (lowStem ? 0.34 : 0.48) * s,
					pos[1] + (lowerEmber || lowStem ? 0.35 : (0.75 + nextUnit(rng) * 1.05 * s)),
					pos[2] + Math.sin(theta) * (lowStem ? 0.34 : 0.48) * s,
					(float) Math.cos(theta) * rSpd,
					upSpd,
					(float) Math.sin(theta) * rSpd,
					0.84f, buoyancy,
					(lowStem ? 0.78f : 0.72f) * s * rocketBoost,
					(lowStem ? (2.55f + nextUnit(rng) * 1.05f) : (3.15f + nextUnit(rng) * 1.85f)) * s * rocketBoost,
					(nextUnit(rng) - 0.5f) * 1.0f,
					startCol, endCol,
					0.80f, false, true,
					SpriteKind.SMOKE,
					lifeS
				);
			}
			if (camDistM <= 170.0) {
				pool.spawnCraterSmolder(pos[0], floorY + 0.05, pos[2], 1.25f * s * rocketBoost, Math.clamp(5.0f + 1.6f * s, 5.0f, 8.5f));
			}
			return;
		}

		// Route 5: Direct explosive hit on vehicle armor (steel-surface detonation: NO soil ejecta or crater smolder).
		if (tnt > 0.0f && hitVehicle) {
			float s = computeBlastVisualScale(tnt);
			pool.spawnBlastFlash(
				pos[0] + normal.x * 0.35, pos[1] + normal.y * 0.35, pos[2] + normal.z * 0.35,
				Math.clamp(32.0f + 20.0f * s, 24.0f, 88.0f),
				Math.clamp(2.0f + 1.3f * s, 1.8f, 5.2f),
				Math.clamp(0.18f + 0.05f * s, 0.18f, 0.28f)
			);
			pool.spawnBillboard(
				pos[0] + normal.x * 0.2, pos[1] + normal.y * 0.2, pos[2] + normal.z * 0.2,
				normal.x * 1.5f, normal.y * 1.5f + 0.5f, normal.z * 1.5f,
				3.4f, 0.1f,
				0.55f * s, 1.9f * s,
				(nextUnit(rng) - 0.5f) * 2.5f,
				0xFFFCE0, 0xFF8C24,
				0.95f, true, true,
				SpriteKind.FLASH,
				0.12f
			);
			if (s >= 0.90f) {
				pool.spawnBillboard(
					pos[0] + normal.x * 0.25, pos[1] + normal.y * 0.25, pos[2] + normal.z * 0.25,
					0.0f, 0.2f, 0.0f,
					1.0f, 0.0f,
					0.65f * s, 3.8f * s,
					0.0f,
					0xD8E2EC, 0x9AA8B6,
					0.46f, false, false,
					SpriteKind.SHOCK_DOME,
					Math.clamp(0.18f + 0.04f * s, 0.18f, 0.26f)
				);
			}
			int fireCount = Math.max(3, Math.round((4.0f + 2.6f * s) * budgetScale));
			for (int i = 0; i < fireCount; i++) {
				pool.spawnBillboard(
					pos[0] + normal.x * 0.15, pos[1] + normal.y * 0.15, pos[2] + normal.z * 0.15,
					normal.x * (2.2f + nextUnit(rng) * 2.6f) + (nextUnit(rng) - 0.5f) * 2.4f * s,
					normal.y * 2.0f + 1.4f + nextUnit(rng) * 2.4f * s,
					normal.z * (2.2f + nextUnit(rng) * 2.6f) + (nextUnit(rng) - 0.5f) * 2.4f * s,
					2.6f, 1.0f,
					0.42f * s, (1.45f + nextUnit(rng) * 0.55f) * s,
					(nextUnit(rng) - 0.5f) * 2.6f,
					0xFFF2AA, 0xE63E0C,
					0.90f, true, true,
					SpriteKind.FIRE,
					0.28f + nextUnit(rng) * 0.22f
				);
			}
			int smokeCount = Math.max(4, Math.round((7.0f + 3.5f * s) * budgetScale));
			for (int i = 0; i < smokeCount; i++) {
				double theta = (2.0 * Math.PI * i) / smokeCount + nextUnit(rng) * 0.3;
				float rSpd = (1.2f + nextUnit(rng) * 2.2f) * s;
				pool.spawnBillboard(
					pos[0] + normal.x * 0.25, pos[1] + normal.y * 0.25, pos[2] + normal.z * 0.25,
					normal.x * 1.4f + (float) Math.cos(theta) * rSpd,
					1.8f + nextUnit(rng) * 2.4f * s,
					normal.z * 1.4f + (float) Math.sin(theta) * rSpd,
					0.92f, 0.45f,
					0.55f * s, (2.4f + nextUnit(rng) * 1.2f) * s,
					(nextUnit(rng) - 0.5f) * 1.2f,
					(i < 2) ? 0x5A3624 : 0x22201E,
					0x686562,
					0.80f, false, true,
					SpriteKind.SMOKE,
					Math.clamp(6.2f + 2.6f * s + nextUnit(rng) * 2.2f, 6.2f, 12.0f)
				);
			}
			return;
		}

		// Route 6: Kinetic terrain impact (tnt == 0, !hitVehicle) — scaled by caliber without fake fireballs.
		if (!hitVehicle) {
			if (caliber >= 40.0f) {
				// Heavy kinetic rod / APFSDS ground strike: tall narrow dirt geyser, zero FIRE / BlastFlash.
				int plumeCount = Math.max(3, Math.round(6 * budgetScale));
				for (int i = 0; i < plumeCount; i++) {
					double theta = (2.0 * Math.PI * i) / plumeCount + nextUnit(rng) * 0.3;
					float spread = 0.45f + nextUnit(rng) * 0.95f;
					pool.spawnBillboard(
						pos[0] + Math.cos(theta) * 0.18,
						pos[1] + 0.20,
						pos[2] + Math.sin(theta) * 0.18,
						(float) Math.cos(theta) * spread + normal.x * 0.8f,
						6.5f + nextUnit(rng) * 5.2f,
						(float) Math.sin(theta) * spread + normal.z * 0.8f,
						1.45f, -1.65f,
						0.36f, 1.45f + nextUnit(rng) * 0.55f,
						0.0f,
						prof.dustRgb(), 0x7A7670,
						0.78f, false, false,
						SpriteKind.EJECTA_PLUME,
						1.45f + nextUnit(rng) * 0.95f
					);
				}
				int dustCount = Math.max(2, Math.round(4 * budgetScale));
				for (int i = 0; i < dustCount; i++) {
					double theta = (2.0 * Math.PI * i) / dustCount;
					pool.spawnBillboard(
						pos[0] + Math.cos(theta) * 0.30,
						pos[1] + 0.25,
						pos[2] + Math.sin(theta) * 0.30,
						(float) Math.cos(theta) * (1.2f + nextUnit(rng) * 1.4f),
						1.6f + nextUnit(rng) * 1.4f,
						(float) Math.sin(theta) * (1.2f + nextUnit(rng) * 1.4f),
						1.1f, 0.15f,
						0.45f, 2.0f + nextUnit(rng) * 0.75f,
						(nextUnit(rng) - 0.5f) * 1.1f,
						prof.dustRgb(), 0x7E7A74,
						0.66f, false, false,
						SpriteKind.SMOKE,
						3.5f + nextUnit(rng) * 2.0f
					);
				}
				if (camDistM <= 120.0) {
					int clodCount = Math.max(4, Math.round(16 * budgetScale));
					for (int i = 0; i < clodCount; i++) {
						double theta = (2.0 * Math.PI * i) / clodCount + nextUnit(rng) * 0.25;
						float spd = 2.4f + nextUnit(rng) * 4.4f;
						pool.spawnDirtClod(
							pos[0], pos[1] + 0.15, pos[2],
							(float) (normal.x * 1.6 + Math.cos(theta) * spd),
							4.8f + nextUnit(rng) * 6.2f,
							(float) (normal.z * 1.6 + Math.sin(theta) * spd),
							floorY,
							0.045f + nextUnit(rng) * 0.065f,
							(i & 1) == 0 ? prof.clodRgb() : prof.clodAltRgb(),
							0.90f + nextUnit(rng) * 0.75f
						);
					}
				}
				if (prof.sparkable() && camDistM <= 96.0) {
					for (int i = 0; i < 10; i++) {
						pool.spawnSpark(
							pos[0], pos[1] + 0.08, pos[2],
							normal.x * 4.0f + (nextUnit(rng) - 0.5f) * 8.0f,
							normal.y * 5.0f + 3.0f + nextUnit(rng) * 6.0f,
							normal.z * 4.0f + (nextUnit(rng) - 0.5f) * 8.0f,
							0.30f + nextUnit(rng) * 0.25f,
							0xFFFFEE
						);
					}
				}
			} else if (caliber >= 20.0f) {
				// 20..39 mm autocannon compact dust plume.
				int dustCount = Math.max(2, Math.round(4 * budgetScale));
				for (int i = 0; i < dustCount; i++) {
					pool.spawnBillboard(
						pos[0] + normal.x * 0.08, pos[1] + normal.y * 0.08, pos[2] + normal.z * 0.08,
						normal.x * 2.0f + (nextUnit(rng) - 0.5f) * 1.8f,
						normal.y * 2.2f + 1.4f + nextUnit(rng) * 1.6f,
						normal.z * 2.0f + (nextUnit(rng) - 0.5f) * 1.8f,
						1.6f, 0.12f,
						0.28f, 1.25f + nextUnit(rng) * 0.4f,
						(nextUnit(rng) - 0.5f) * 1.3f,
						prof.dustRgb(), 0x7A7670,
						0.64f, false, false,
						(i == 0) ? SpriteKind.EJECTA_CLUMP : SpriteKind.SMOKE,
						1.6f + nextUnit(rng) * 0.8f
					);
				}
				if (camDistM <= 96.0) {
					int clodCount = Math.max(2, Math.round(7 * budgetScale));
					for (int i = 0; i < clodCount; i++) {
						double theta = (2.0 * Math.PI * i) / clodCount;
						float spd = 2.0f + nextUnit(rng) * 3.0f;
						pool.spawnDirtClod(
							pos[0], pos[1] + 0.1, pos[2],
							(float) (normal.x * 1.4 + Math.cos(theta) * spd),
							2.8f + nextUnit(rng) * 3.2f,
							(float) (normal.z * 1.4 + Math.sin(theta) * spd),
							floorY,
							0.04f + nextUnit(rng) * 0.04f,
							prof.clodRgb(),
							0.65f + nextUnit(rng) * 0.45f
						);
					}
				}
			} else {
				// < 20 mm MG / small-arms / fragment hit.
				pool.spawnBillboard(
					pos[0], pos[1], pos[2],
					normal.x * 1.4f, normal.y * 1.4f + 0.25f, normal.z * 1.4f,
					3.4f, 0.15f,
					0.18f, 0.48f,
					(nextUnit(rng) - 0.5f) * 2.4f,
					0xFFF2B8, 0xE66A1A,
					0.84f, true, true,
					SpriteKind.FLASH,
					0.10f
				);
				pool.spawnBillboard(
					pos[0] + normal.x * 0.08, pos[1] + normal.y * 0.08, pos[2] + normal.z * 0.08,
					normal.x * 1.3f + (nextUnit(rng) - 0.5f) * 0.8f,
					normal.y * 1.2f + 0.45f,
					normal.z * 1.3f + (nextUnit(rng) - 0.5f) * 0.8f,
					1.9f, 0.20f,
					0.16f, 0.68f,
					(nextUnit(rng) - 0.5f) * 1.5f,
					prof.dustRgb(), 0x767470,
					0.54f, false, false,
					SpriteKind.SMOKE,
					0.70f + nextUnit(rng) * 0.25f
				);
				if (camDistM <= 70.0) {
					for (int i = 0; i < 2; i++) {
						pool.spawnDirtClod(
							pos[0], pos[1] + 0.06, pos[2],
							normal.x * 1.6f + (nextUnit(rng) - 0.5f) * 2.4f,
							1.6f + nextUnit(rng) * 2.2f,
							normal.z * 1.6f + (nextUnit(rng) - 0.5f) * 2.4f,
							floorY,
							0.03f + nextUnit(rng) * 0.025f,
							prof.clodRgb(),
							0.45f + nextUnit(rng) * 0.25f
						);
					}
				}
			}
			return;
		}

		// Route 7: Kinetic armor hit (PENETRATION / NON_PENETRATION, tnt == 0).
		if (impact.kind() == com.sector0.client.protocol.Sector0Messages.ImpactKind.PENETRATION) {
			pool.spawnBlastFlash(pos[0], pos[1], pos[2], 14.0f, 1.5f, 0.10f);
			int fireCount = Math.max(2, Math.round(4 * budgetScale));
			for (int i = 0; i < fireCount; i++) {
				pool.spawnBillboard(
					pos[0], pos[1], pos[2],
					normal.x * (2.0f + nextUnit(rng) * 2.0f) + (nextUnit(rng) - 0.5f) * 1.6f,
					1.2f + nextUnit(rng) * 2.0f,
					normal.z * (2.0f + nextUnit(rng) * 2.0f) + (nextUnit(rng) - 0.5f) * 1.6f,
					2.6f, 0.8f,
					0.28f, 0.95f,
					(nextUnit(rng) - 0.5f) * 2.5f,
					0xFFE890, 0xEA4A10,
					0.85f, true, true,
					SpriteKind.FIRE,
					0.26f + nextUnit(rng) * 0.12f
				);
			}
			int smokeCount = Math.max(3, Math.round(5 * budgetScale));
			for (int i = 0; i < smokeCount; i++) {
				pool.spawnBillboard(
					pos[0], pos[1], pos[2],
					normal.x * 1.4f + (nextUnit(rng) - 0.5f) * 1.4f,
					1.4f + nextUnit(rng) * 1.6f,
					normal.z * 1.4f + (nextUnit(rng) - 0.5f) * 1.4f,
					1.3f, 0.55f,
					0.30f, 1.55f,
					(nextUnit(rng) - 0.5f) * 1.3f,
					0x2C2A28, 0x6A6866,
					0.68f, false, true,
					(i >= 3) ? SpriteKind.WISP : SpriteKind.SMOKE,
					2.0f + nextUnit(rng) * 1.2f
				);
			}
		} else {
			pool.spawnBillboard(
				pos[0], pos[1], pos[2],
				normal.x * 1.6f, normal.y * 1.6f + 0.3f, normal.z * 1.6f,
				3.4f, 0.2f,
				0.22f, 0.62f,
				(nextUnit(rng) - 0.5f) * 2.4f,
				0xFFF2B8, 0xE66A1A,
				0.86f, true, true,
				SpriteKind.FLASH,
				0.12f
			);
			pool.spawnBillboard(
				pos[0] + normal.x * 0.08, pos[1] + normal.y * 0.08, pos[2] + normal.z * 0.08,
				normal.x * 1.4f + (nextUnit(rng) - 0.5f) * 0.9f,
				normal.y * 1.2f + 0.45f,
				normal.z * 1.4f + (nextUnit(rng) - 0.5f) * 0.9f,
				1.9f, 0.22f,
				0.18f, 0.72f,
				(nextUnit(rng) - 0.5f) * 1.6f,
				0x9A968E, 0x6E6C68,
				0.56f, false, false,
				SpriteKind.SMOKE,
				0.75f
			);
		}
	}

	private static int blendRgb(int c0, int c1, float t) {
		float cl = Math.clamp(t, 0.0f, 1.0f);
		int r = Math.round(((c0 >>> 16) & 0xFF) + (((c1 >>> 16) & 0xFF) - ((c0 >>> 16) & 0xFF)) * cl);
		int g = Math.round(((c0 >>> 8) & 0xFF) + (((c1 >>> 8) & 0xFF) - ((c0 >>> 8) & 0xFF)) * cl);
		int b = Math.round((c0 & 0xFF) + ((c1 & 0xFF) - (c0 & 0xFF)) * cl);
		return (Math.clamp(r, 0, 255) << 16) | (Math.clamp(g, 0, 255) << 8) | Math.clamp(b, 0, 255);
	}

	private void handleVehicleCue(VehicleCue cue) {
		double[] p = cue.pos();
		double floorY = Math.floor(p[1]);
		switch (cue.kind()) {
			case ERA_DETONATE -> {
				// Blazing orange ERA counter-blast + 12 flying dark-olive pixel ERA bricks + white explosive puff + sparks.
				for (int i = 0; i < 4; i++) {
					muzzleBlastPool.spawnBillboard(
						p[0] + (nextUnit() - 0.5f) * 0.25,
						p[1] + (nextUnit() - 0.5f) * 0.25,
						p[2] + (nextUnit() - 0.5f) * 0.25,
						(nextUnit() - 0.5f) * 2.5f, 1.2f + nextUnit() * 1.8f, (nextUnit() - 0.5f) * 2.5f,
						3.0f, 0.8f,
						0.35f, 1.45f,
						(nextUnit() - 0.5f) * 3.0f,
						0xFFF2AA, 0xF05212,
						0.90f, true, true,
						0.24f + nextUnit() * 0.10f
					);
				}
				for (int i = 0; i < 6; i++) {
					muzzleBlastPool.spawnBillboard(
						p[0], p[1] + 0.1, p[2],
						(nextUnit() - 0.5f) * 3.4f, 1.5f + nextUnit() * 1.8f, (nextUnit() - 0.5f) * 3.4f,
						1.6f, 0.5f,
						0.36f, 1.80f,
						(nextUnit() - 0.5f) * 1.6f,
						0xE8E6E0, 0x9C9C98,
						0.78f, false, true,
						1.65f + nextUnit() * 0.65f
					);
				}
				for (int i = 0; i < 12; i++) {
					double theta = (2.0 * Math.PI * i) / 12.0 + nextUnit() * 0.25;
					float spd = 3.5f + nextUnit() * 5.0f;
					int brickCol = (i & 1) == 0 ? 0x3C4432 : 0x262422;
					muzzleBlastPool.spawnDirtClod(
						p[0], p[1], p[2],
						(float) Math.cos(theta) * spd, 2.8f + nextUnit() * 4.2f, (float) Math.sin(theta) * spd,
						floorY, 0.06f + nextUnit() * 0.05f, brickCol, 0.95f + nextUnit() * 0.55f
					);
				}
				for (int i = 0; i < 10; i++) {
					muzzleBlastPool.spawnSpark(
						p[0], p[1], p[2],
						(nextUnit() - 0.5f) * 9.0f, 2.0f + nextUnit() * 5.0f, (nextUnit() - 0.5f) * 9.0f,
						0.32f + nextUnit() * 0.24f, 0xFFE698
					);
				}
			}
			case BARREL_BLOCK_THUD -> {
				for (int i = 0; i < 6; i++) {
					muzzleBlastPool.spawnSpark(
						p[0], p[1], p[2],
						(nextUnit() - 0.5f) * 4.2f, 1.2f + nextUnit() * 2.4f, (nextUnit() - 0.5f) * 4.2f,
						0.22f + nextUnit() * 0.16f, 0xFFE4A0
					);
				}
				for (int i = 0; i < 3; i++) {
					muzzleBlastPool.spawnBillboard(
						p[0], p[1], p[2],
						(nextUnit() - 0.5f) * 1.4f, 0.4f + nextUnit() * 0.6f, (nextUnit() - 0.5f) * 1.4f,
						1.8f, 0.2f,
						0.16f, 0.72f,
						(nextUnit() - 0.5f) * 1.5f,
						0xA09C96, 0x7A7874,
						0.50f, false, false,
						0.70f + nextUnit() * 0.30f
					);
				}
			}
			case COOKOFF_POP -> {
				for (int i = 0; i < 14; i++) {
					muzzleBlastPool.spawnSpark(
						p[0], p[1], p[2],
						(nextUnit() - 0.5f) * 6.5f, 4.8f + nextUnit() * 6.5f, (nextUnit() - 0.5f) * 6.5f,
						0.50f + nextUnit() * 0.40f, (i & 1) == 0 ? 0xFFF4B8 : 0xFF8820
					);
				}
				for (int i = 0; i < 6; i++) {
					muzzleBlastPool.spawnDirtClod(
						p[0], p[1] + 0.1, p[2],
						(nextUnit() - 0.5f) * 4.8f, 4.5f + nextUnit() * 5.2f, (nextUnit() - 0.5f) * 4.8f,
						floorY, 0.05f + nextUnit() * 0.04f, 0xFF7B1C, 0.90f + nextUnit() * 0.50f
					);
				}
				muzzleBlastPool.spawnBillboard(
					p[0], p[1] + 0.2, p[2],
					0.0f, 3.2f, 0.0f,
					1.9f, 1.1f,
					0.40f, 1.35f,
					(nextUnit() - 0.5f) * 2.5f,
					0xFFF2AA, 0xE8440E,
					0.90f, true, true,
					0.34f
				);
			}
			case TRACK_SNAP -> {
				for (int i = 0; i < 8; i++) {
					muzzleBlastPool.spawnSpark(
						p[0], p[1], p[2],
						(nextUnit() - 0.5f) * 7.0f, 2.2f + nextUnit() * 4.2f, (nextUnit() - 0.5f) * 7.0f,
						0.30f + nextUnit() * 0.22f, 0xFFE498
					);
				}
			}
			default -> {
			}
		}
	}

	private void handleBackblast(ClientLevel level, BackblastEvent bb) {
		double[] o = bb.origin();
		float[] d = bb.dir();
		muzzleBlastPool.spawnBackblast(
			o[0], o[1], o[2],
			d[0], d[1], d[2],
			bb.lengthM(), bb.halfAngleDeg(), bb.intensity()
		);
		// Push fiery rear spotlight into Sector-0 dynamic lighting when camera is active.
		Minecraft mc = Minecraft.getInstance();
		if (mc != null && mc.gameRenderer != null && mc.gameRenderer.mainCamera() != null
			&& mc.gameRenderer.mainCamera().isInitialized()) {
			Vec3 cam = mc.gameRenderer.mainCamera().position();
			float halfRad = (float) Math.toRadians(Math.clamp(bb.halfAngleDeg() * 0.65f, 10.0f, 35.0f));
			float rangeM = Math.clamp(bb.lengthM() * 1.45f, 12.0f, 36.0f);
			float lightInt = Math.clamp(3.6f * bb.intensity(), 1.5f, 6.0f);
			Sector0ShaderBridge.addSpotLight(
				o[0], o[1], o[2],
				cam.x, cam.y, cam.z,
				d[0], d[1], d[2],
				halfRad, rangeM,
				1.0f, 0.56f, 0.16f, lightInt
			);
		}
		// Scour terrain-tinted ground dust beneath the rear backblast jet.
		double scourX = o[0] + d[0] * 2.4;
		double scourZ = o[2] + d[2] * 2.4;
		BlockPos.MutableBlockPos cursor = new BlockPos.MutableBlockPos();
		for (int dy = 0; dy <= 4; dy++) {
			cursor.set(Math.floor(scourX), Math.floor(o[1]) - dy, Math.floor(scourZ));
			BlockState ground = level.getBlockState(cursor);
			if (!ground.isAir()) {
				double gy = cursor.getY() + 1.0;
				TerrainProfile prof = classifyTerrain(ground);
				for (int i = 0; i < 6; i++) {
					double theta = (2.0 * Math.PI * i) / 6.0 + nextUnit() * 0.4;
					float spd = 3.2f + nextUnit() * 2.8f;
					muzzleBlastPool.spawnBillboard(
						scourX + Math.cos(theta) * 0.7, gy + 0.18, scourZ + Math.sin(theta) * 0.7,
						d[0] * 4.5f + (float) Math.cos(theta) * spd,
						0.85f + nextUnit() * 0.85f,
						d[2] * 4.5f + (float) Math.sin(theta) * spd,
						1.85f, 0.25f,
						0.45f, 2.25f + nextUnit() * 0.75f,
						(nextUnit() - 0.5f) * 1.6f,
						prof.dustRgb(), prof.dustRgb(),
						0.64f, false, false,
						SpriteKind.SMOKE,
						1.75f + nextUnit() * 0.80f
					);
				}
				break;
			}
		}
	}

	private void tickVehicleParticles(ClientLevel level, VehicleClientEntity entity, long nowMs) {
		VehicleAssets va = assets.get(entity.specId());
		VehicleState curr = entity.currState();
		InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePose(entity, va, nowMs);

		// Dry mud lingers on tracks/skirts for ~14 minutes; driving through water or rain washes it off briskly.
		boolean washed = isVehicleGettingWashed(level, curr.pos());
		entity.decayDirt(washed ? TICK_DT_S * 6.0f : TICK_DT_S * 0.14f);

		boolean leftBroken = entity.isTrackDestroyed(false);
		boolean rightBroken = entity.isTrackDestroyed(true);
		int brokenMask = (leftBroken ? 1 : 0) | (rightBroken ? 2 : 0);
		int prevBrokenMask = prevBrokenTracksByVehicle.getOrDefault(entity.vehicleId(), brokenMask);
		prevBrokenTracksByVehicle.put(entity.vehicleId(), brokenMask);
		TrackSideDef tracksLeft = va.spec().tracksLeft();
		TrackSideDef tracksRight = va.spec().tracksRight();
		if ((brokenMask & ~prevBrokenMask & 1) != 0 && tracksLeft != null) {
			emitTrackSnapBurst(tracksLeft, interp);
		}
		if ((brokenMask & ~prevBrokenMask & 2) != 0 && tracksRight != null) {
			emitTrackSnapBurst(tracksRight, interp);
		}

		// Spawn flying 3D debris & metallic shearing sparks for each newly shot-off exterior decorative cube.
		long currDecoMask = curr.destroyedDecoMask();
		long prevDecoMask = prevDestroyedDecoMaskByVehicle.getOrDefault(entity.vehicleId(), currDecoMask);
		prevDestroyedDecoMaskByVehicle.put(entity.vehicleId(), currDecoMask);
		long newlyBrokenDeco = currDecoMask & ~prevDecoMask;
		if (newlyBrokenDeco != 0L) {
			emitBrokenDecoDebris(va, interp, newlyBrokenDeco, curr.pos());
		}

		boolean knockedOut = entity.isKnockedOut();
		if (!knockedOut) {
			float[] vel = curr.vel();
			double speedMps = Math.hypot(vel[0], vel[2]);
			float prevVy = prevVelYByVehicle.getOrDefault(entity.vehicleId(), vel[1]);
			prevVelYByVehicle.put(entity.vehicleId(), vel[1]);
			if (prevVy < -2.1f && vel[1] > -0.6f) {
				if (tracksLeft != null) {
					emitLandingDustBurst(level, tracksLeft, interp, curr.leftWheelOffsets());
				}
				if (tracksRight != null) {
					emitLandingDustBurst(level, tracksRight, interp, curr.rightWheelOffsets());
				}
				if (va.spec().chassisKind() == ChassisKind.WHEELED && va.spec().wheeled() != null) {
					emitWheeledLandingDustBurst(level, va.spec().wheeled(), interp, curr.leftWheelOffsets(), curr.rightWheelOffsets());
				}
			}
			if (!leftBroken && tracksLeft != null) {
				emitTrackSideParticles(level, tracksLeft, interp, curr.leftWheelOffsets(), curr.leftSlip(), speedMps);
			}
			if (!rightBroken && tracksRight != null) {
				emitTrackSideParticles(level, tracksRight, interp, curr.rightWheelOffsets(), curr.rightSlip(), speedMps);
			}

			// Free-oriented diagonal track tread ribbons + off-road lower-tank dirt accumulation.
			GroundSample leftGround = (leftBroken || tracksLeft == null)
				? null : stampTrackSide(level, entity.vehicleId(), false, tracksLeft, interp, curr.leftWheelOffsets());
			GroundSample rightGround = (rightBroken || tracksRight == null)
				? null : stampTrackSide(level, entity.vehicleId(), true, tracksRight, interp, curr.rightWheelOffsets());
			if (va.spec().chassisKind() == ChassisKind.WHEELED && va.spec().wheeled() != null) {
				GroundSample wheelGround = emitWheeledTireDust(
					level, va.spec().wheeled(), interp, curr.leftWheelOffsets(), curr.rightWheelOffsets(),
					speedMps, curr.gear() < 0
				);
				accumulateVehicleDirt(entity, wheelGround, wheelGround, speedMps * 0.65, 0.0f, 0.0f);
			} else {
				accumulateVehicleDirt(entity, leftGround, rightGround, speedMps, curr.leftSlip(), curr.rightSlip());
			}

			boolean engineDisabled = (curr.flags() & Sector0Flags.FLAG_ENGINE_DISABLED) != 0
				|| findModuleHp(curr.moduleHealth(), "engine") < 0.5f;
			float prevRpm = prevRpmByVehicle.getOrDefault(entity.vehicleId(), curr.engineRpm());
			prevRpmByVehicle.put(entity.vehicleId(), curr.engineRpm());
			boolean throttleSpike = (curr.engineRpm() - prevRpm) > 90.0f || curr.engineRpm() > 2100.0f;
			emitExhaustSmoke(
				va.spec().exhausts(), interp, va.spec().mobility().engineKind(),
				curr.engineRpm(), throttleSpike, engineDisabled,
				(curr.flags() & Sector0Flags.FLAG_ESS_ACTIVE) != 0
			);
		} else {
			// Dead tanks NEVER kick up wheel dust, clods, or fresh treads.
			prevVelYByVehicle.remove(entity.vehicleId());
			prevRpmByVehicle.remove(entity.vehicleId());
			lastTrackStampByKey.remove(((long) entity.vehicleId() << 1));
			lastTrackStampByKey.remove(((long) entity.vehicleId() << 1) | 1L);
			emitKnockedOutWreckSmoke(entity, va.spec(), interp);
		}

		// Post-shot 2.5 s bore-evacuator smoke wisps trailing cleanly out of the main cannon muzzle.
		Float boreRem = boreSmokeRemainingByVehicle.get(entity.vehicleId());
		if (boreRem != null && boreRem > 0.0f) {
			float nextRem = boreRem - TICK_DT_S;
			if (nextRem <= 0.0f) {
				boreSmokeRemainingByVehicle.remove(entity.vehicleId());
			} else {
				boreSmokeRemainingByVehicle.put(entity.vehicleId(), nextRem);
				if ((tickCounter & 1L) == 0L) {
					for (WeaponDef w : va.spec().weapons()) {
						if (w.role().hasBarrelRecoil()) {
							double[] muzzle = interp.toWorldPoint(w.parentBone(), w.muzzlePos(), 1.9f);
							float fade = Math.clamp(nextRem / 2.5f, 0.15f, 1.0f);
							muzzleBlastPool.spawnBillboard(
								muzzle[0], muzzle[1] + 0.04, muzzle[2],
								(nextUnit() - 0.5f) * 0.30f, 0.55f + nextUnit() * 0.30f, (nextUnit() - 0.5f) * 0.30f,
								1.5f, 0.30f,
								0.10f, 0.52f,
								(nextUnit() - 0.5f) * 1.4f,
								0xD0CCC2, 0x989A9E,
								0.40f * fade, false, true,
								1.05f
							);
							break;
						}
					}
				}
			}
		}

		// Post-burst 1.6 s light barrel smoke wisps curling off the roof/RCWS machine gun muzzle.
		Float rcwsRem = rcwsSmokeRemainingByVehicle.get(entity.vehicleId());
		if (rcwsRem != null && rcwsRem > 0.0f) {
			float nextRem = rcwsRem - TICK_DT_S;
			if (nextRem <= 0.0f) {
				rcwsSmokeRemainingByVehicle.remove(entity.vehicleId());
			} else {
				rcwsSmokeRemainingByVehicle.put(entity.vehicleId(), nextRem);
				if ((tickCounter % 3L) == 0L) {
					for (WeaponDef w : va.spec().weapons()) {
						if (w.role() == WeaponRole.RCWS_MG) {
							double[] muzzle = interp.toWorldPoint(w.parentBone(), w.muzzlePos(), 2.4f);
							float fade = Math.clamp(nextRem / 1.6f, 0.15f, 1.0f);
							muzzleBlastPool.spawnBillboard(
								muzzle[0], muzzle[1] + 0.03, muzzle[2],
								(nextUnit() - 0.5f) * 0.22f, 0.42f + nextUnit() * 0.20f, (nextUnit() - 0.5f) * 0.22f,
								1.6f, 0.26f,
								0.06f, 0.30f,
								(nextUnit() - 0.5f) * 1.4f,
								0xD4D0C8, 0x989A9E,
								0.32f * fade, false, true,
								0.75f
							);
							break;
						}
					}
				}
			}
		}

		float[] heats = curr.barrelHeat();
		List<WeaponDef> weapons = va.spec().weapons();
		for (int i = 0; i < weapons.size() && i < heats.length; i++) {
			if (heats[i] > 0.55f && ((tickCounter + i) % 3 == 0)) {
				WeaponDef w = weapons.get(i);
				double[] muzzle = interp.toWorldPoint(w.parentBone(), w.muzzlePos(), 1.8f);
				muzzleBlastPool.spawnBillboard(
					muzzle[0], muzzle[1] + 0.05, muzzle[2],
					(nextUnit() - 0.5f) * 0.25f, 0.55f + nextUnit() * 0.25f, (nextUnit() - 0.5f) * 0.25f,
					1.4f, 0.35f,
					0.08f, 0.36f,
					(nextUnit() - 0.5f) * 1.2f,
					0xB8BCB8, 0x909498,
					0.32f, false, true,
					0.75f
				);
			}
		}

		if ((curr.flags() & Sector0Flags.FLAG_FIRE_ACTIVE) != 0) {
			double[] deck = interp.toWorldPoint("engine_deck", new float[] {0.0f, 27.0f, 48.0f}, 1.7f);
			for (int i = 0; i < 2; i++) {
				double ox = (nextUnit() - 0.5f) * 0.9;
				double oz = (nextUnit() - 0.5f) * 0.9;
				muzzleBlastPool.spawnBillboard(
					deck[0] + ox, deck[1] + 0.05, deck[2] + oz,
					(nextUnit() - 0.5f) * 0.5f, 1.5f + nextUnit() * 1.2f, (nextUnit() - 0.5f) * 0.5f,
					1.6f, 1.1f,
					0.24f, 0.72f,
					(nextUnit() - 0.5f) * 2.4f,
					0xFFD048, 0xE8320A,
					0.82f, true, true,
					0.42f + nextUnit() * 0.20f
				);
			}
			if ((tickCounter & 1L) == 0L) {
				muzzleBlastPool.spawnBillboard(
					deck[0], deck[1] + 0.25, deck[2],
					(nextUnit() - 0.5f) * 0.6f, 2.0f + nextUnit() * 1.0f, (nextUnit() - 0.5f) * 0.6f,
					0.85f, 0.65f,
					0.42f, 2.10f,
					(nextUnit() - 0.5f) * 1.1f,
					0x201E1C, 0x3D3B38,
					0.74f, false, true,
					2.4f + nextUnit() * 0.9f
				);
			}
		}

		if ((curr.flags() & Sector0Flags.FLAG_BLOWOUT_VENTING) != 0) {
			double[] vent = resolveBlowoutOrigin(entity, va.spec(), interp);
			muzzleBlastPool.refreshBlowoutJet(entity.vehicleId(), vent[0], vent[1], vent[2]);
			for (int i = 0; i < 3; i++) {
				double ox = (nextUnit() - 0.5f) * 0.55;
				double oz = (nextUnit() - 0.5f) * 0.55;
				muzzleBlastPool.spawnBillboard(
					vent[0] + ox, vent[1] + 0.2, vent[2] + oz,
					(nextUnit() - 0.5f) * 0.9f, 5.8f + nextUnit() * 3.2f, (nextUnit() - 0.5f) * 0.9f,
					1.3f, 1.8f,
					0.36f, 1.15f,
					(nextUnit() - 0.5f) * 3.0f,
					0xFFF2A0, 0xF0440E,
					0.88f, true, true,
					0.42f + nextUnit() * 0.16f
				);
			}
			muzzleBlastPool.spawnBillboard(
				vent[0], vent[1] + 0.8, vent[2],
				(nextUnit() - 0.5f) * 0.8f, 4.2f + nextUnit() * 1.8f, (nextUnit() - 0.5f) * 0.8f,
				0.90f, 0.95f,
				0.55f, 2.65f,
				(nextUnit() - 0.5f) * 1.2f,
				0xD8D4CC, 0x62605E,
				0.72f, false, true,
				2.3f + nextUnit() * 0.9f
			);
		}
	}

	private GroundSample stampTrackSide(
		ClientLevel level,
		int vehicleId,
		boolean rightSide,
		TrackSideDef side,
		InterpolatedVehiclePose interp,
		float[] wheelOffsets
	) {
		List<float[]> centers = side.roadwheelCenters();
		if (centers.isEmpty()) {
			return null;
		}
		int midIdx = centers.size() / 2;
		float[] c = centers.get(midIdx);
		float off = midIdx < wheelOffsets.length ? wheelOffsets[midIdx] : 0.0f;
		double[] pt = interp.toWorldPoint(
			side.rootBone(),
			new float[] {c[0], c[1] + off - side.roadwheelRadius(), c[2]},
			0.2f
		);
		GroundSample sample = findGroundSample(level, pt[0], pt[1], pt[2]);
		long key = ((long) vehicleId << 1) | (rightSide ? 1L : 0L);
		if (sample == null || !sample.profile().markable()) {
			lastTrackStampByKey.remove(key);
			return sample;
		}

		double gy = sample.surfaceY() + 0.018 + ((trackStampSeq & 3) * 0.0012);
		double[] prev = lastTrackStampByKey.get(key);
		if (prev == null) {
			lastTrackStampByKey.put(key, new double[] {pt[0], gy, pt[2]});
			return sample;
		}
		double dx = pt[0] - prev[0];
		double dz = pt[2] - prev[2];
		double dist = Math.hypot(dx, dz);
		if (dist > TRACK_TELEPORT_RESET_M) {
			prev[0] = pt[0];
			prev[1] = gy;
			prev[2] = pt[2];
			return sample;
		}
		if (dist >= TRACK_STAMP_STEP_M) {
			float yawRad = (float) Math.atan2(dx, dz);
			double sx;
			double sy;
			double sz;
			float lenM;
			if (Math.abs(gy - prev[1]) <= 0.35) {
				sx = (prev[0] + pt[0]) * 0.5;
				sy = gy;
				sz = (prev[2] + pt[2]) * 0.5;
				lenM = Math.clamp((float) dist + 0.18f, 0.72f, 1.35f);
			} else {
				sx = pt[0];
				sy = gy;
				sz = pt[2];
				lenM = 0.72f;
			}
			trackStampSeq++;
			int treadRgb = sample.profile().treadRgb();
			float treadAlpha = sample.profile().treadAlpha();
			float bloodRatio = muzzleBlastPool.consumeBloodyTrackRatio(vehicleId, rightSide, sx, sz, (float) dist);
			if (bloodRatio > 0.01f) {
				treadRgb = lerpRgb(treadRgb, 0x72070C, bloodRatio);
				treadAlpha = Math.max(treadAlpha, treadAlpha * (1.0f - bloodRatio) + 0.86f * bloodRatio);
			}
			muzzleBlastPool.spawnTrackMark(
				sx, sy, sz,
				yawRad,
				0.62f, lenM,
				treadRgb,
				treadAlpha,
				MuzzleBlastPool.TRACK_MARK_LIFETIME_S
			);
			prev[0] = pt[0];
			prev[1] = gy;
			prev[2] = pt[2];
		}
		return sample;
	}

	private static void accumulateVehicleDirt(
		VehicleClientEntity entity,
		GroundSample left,
		GroundSample right,
		double speedMps,
		float leftSlip,
		float rightSlip
	) {
		float maxSlip = Math.max(Math.abs(leftSlip), Math.abs(rightSlip));
		float driveIntensity = (float) speedMps + maxSlip * 2.5f;
		if (driveIntensity < 0.40f) {
			return;
		}
		TerrainProfile best = null;
		if (left != null && left.profile().dirtMult() > 0.0f) {
			best = left.profile();
		}
		if (right != null && right.profile().dirtMult() > (best != null ? best.dirtMult() : 0.0f)) {
			best = right.profile();
		}
		if (best == null) {
			return;
		}
		float gain = Math.min(0.06f, driveIntensity * 0.028f * best.dirtMult() * TICK_DT_S);
		if (gain > 1e-5f) {
			entity.accumulateDirt(gain, best.dirtTintRgb());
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
		float[] rearDir = interp.toWorldDirection(side.rootBone(), new float[] {0.0f, 0.28f, slip >= 0.0f ? 1.0f : -1.0f});
		boolean heavySpin = absSlip > 0.35f;
		int count = heavySpin ? 3 : (speedMps > 5.0 ? 2 : 1);
		for (int k = 0; k < count; k++) {
			int idx = (int) ((tickCounter + k * 2L) % centers.size());
			float[] c = centers.get(idx);
			float off = idx < wheelOffsets.length ? wheelOffsets[idx] : 0.0f;
			double[] pt = interp.toWorldPoint(
				side.rootBone(),
				new float[] {c[0], c[1] + off - side.roadwheelRadius(), c[2]},
				0.2f
			);
			GroundSample sample = findGroundSample(level, pt[0], pt[1], pt[2]);
			if (sample == null) {
				continue;
			}
			TerrainProfile prof = sample.profile();
			float kickSpd = heavySpin ? (2.8f + Math.min(absSlip, 1.0f) * 3.8f) : (0.9f + (float) Math.min(speedMps * 0.28, 3.2));
			float spreadX = (nextUnit() - 0.5f) * 1.4f;
			float spreadZ = (nextUnit() - 0.5f) * 1.4f;

			// Soft terrain-tinted volumetric dust cloud billowing behind track.
			if (heavySpin || speedMps > 2.2 || (tickCounter & 1L) == 0L) {
				muzzleBlastPool.spawnBillboard(
					pt[0], pt[1] + 0.14, pt[2],
					rearDir[0] * kickSpd * 0.45f + spreadX * 0.45f,
					0.55f + Math.min((float) speedMps * 0.08f, 1.1f) + (heavySpin ? 0.65f : 0.0f),
					rearDir[2] * kickSpd * 0.45f + spreadZ * 0.45f,
					1.75f, 0.22f,
					0.22f + nextUnit() * 0.10f,
					0.95f + Math.min((float) speedMps * 0.04f, 0.55f) + (heavySpin ? 0.35f : 0.0f),
					(nextUnit() - 0.5f) * 1.4f,
					prof.dustRgb(), prof.dustRgb(),
					heavySpin ? 0.58f : 0.46f,
					false, false,
					0.85f + nextUnit() * 0.55f
				);
			}

			// Genuine flying 3D dirt/mud/sand/snow clods kicked upward & rearward off the track pads.
			int clodCount = heavySpin ? 2 : 1;
			for (int j = 0; j < clodCount; j++) {
				int clodRgb = ((tickCounter + j + idx) & 1L) == 0L ? prof.clodRgb() : prof.clodAltRgb();
				float clodSpd = kickSpd * (0.85f + nextUnit() * 0.65f);
				muzzleBlastPool.spawnDirtClod(
					pt[0] + (nextUnit() - 0.5f) * 0.25,
					pt[1] + 0.10,
					pt[2] + (nextUnit() - 0.5f) * 0.25,
					rearDir[0] * clodSpd + (nextUnit() - 0.5f) * 1.8f,
					1.8f + Math.min((float) speedMps * 0.18f, 2.6f) + (heavySpin ? 1.5f : 0.0f) + nextUnit() * 1.2f,
					rearDir[2] * clodSpd + (nextUnit() - 0.5f) * 1.8f,
					sample.surfaceY(),
					0.048f + nextUnit() * 0.052f,
					clodRgb,
					0.65f + nextUnit() * 0.50f
				);
			}

			// Steel-on-stone slip sparks on hard rock/concrete.
			if (prof.sparkable() && absSlip > 0.26f) {
				muzzleBlastPool.spawnSpark(
					pt[0], pt[1] + 0.08, pt[2],
					rearDir[0] * 7.5f + spreadX * 2.4f,
					2.4f + nextUnit() * 2.2f,
					rearDir[2] * 7.5f + spreadZ * 2.4f,
					0.24f + nextUnit() * 0.18f,
					0xFFE498
				);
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
			GroundSample sample = findGroundSample(level, pt[0], pt[1], pt[2]);
			if (sample == null) {
				continue;
			}
			TerrainProfile prof = sample.profile();
			float[] outDir = interp.toWorldDirection(side.rootBone(), new float[] {c[0] >= 0.0f ? 1.0f : -1.0f, 0.25f, 0.0f});
			muzzleBlastPool.spawnBillboard(
				pt[0], pt[1] + 0.14, pt[2],
				outDir[0] * 3.2f, 0.9f + nextUnit() * 0.6f, outDir[2] * 3.2f,
				1.9f, 0.18f,
				0.35f, 1.45f,
				(nextUnit() - 0.5f) * 1.5f,
				prof.dustRgb(), prof.dustRgb(),
				0.58f, false, false,
				1.15f + nextUnit() * 0.45f
			);
			for (int j = 0; j < 2; j++) {
				muzzleBlastPool.spawnDirtClod(
					pt[0], pt[1] + 0.10, pt[2],
					outDir[0] * (2.6f + nextUnit() * 2.2f) + (nextUnit() - 0.5f) * 1.2f,
					2.4f + nextUnit() * 2.0f,
					outDir[2] * (2.6f + nextUnit() * 2.2f) + (nextUnit() - 0.5f) * 1.2f,
					sample.surfaceY(),
					0.055f + nextUnit() * 0.05f,
					(j & 1) == 0 ? prof.clodRgb() : prof.clodAltRgb(),
					0.80f + nextUnit() * 0.40f
				);
			}
		}
	}

	private GroundSample emitWheeledTireDust(
		ClientLevel level,
		WheeledChassisDef wheeled,
		InterpolatedVehiclePose interp,
		float[] leftWheelOffsets,
		float[] rightWheelOffsets,
		double speedMps,
		boolean reversing
	) {
		if (speedMps < 1.1 || wheeled.wheels().isEmpty()) {
			return null;
		}
		boolean throttleTick = speedMps > 5.5 || (tickCounter & 1L) == 0L;
		if (!throttleTick) {
			return null;
		}
		float[] rearDir = interp.toWorldDirection(wheeled.rootBone(), new float[] {0.0f, 0.20f, reversing ? -1.0f : 1.0f});
		boolean filterRearMid = wheeled.wheels().size() > 2;
		GroundSample firstSample = null;
		int wheelIdx = 0;
		for (WheelDef wheel : wheeled.wheels()) {
			wheelIdx++;
			if (filterRearMid && wheel.axleIndex() < 1) {
				continue;
			}
			// Stagger mid/rear wheel puffs across ticks so wheeled trucks stay crisp & subtle.
			if (speedMps < 8.0 && ((tickCounter + wheelIdx) & 1L) != 0L) {
				continue;
			}
			float[] sideOffsets = wheel.side() == WheelSide.LEFT ? leftWheelOffsets : rightWheelOffsets;
			int axle = wheel.axleIndex();
			float off = (sideOffsets != null && axle >= 0 && axle < sideOffsets.length) ? sideOffsets[axle] : 0.0f;
			float[] c = wheel.center();
			double[] pt = interp.toWorldPoint(
				wheeled.rootBone(),
				new float[] {c[0], c[1] + off - wheel.radiusU(), c[2]},
				0.2f
			);
			GroundSample sample = findGroundSample(level, pt[0], pt[1], pt[2]);
			if (sample == null) {
				continue;
			}
			if (firstSample == null) {
				firstSample = sample;
			}
			TerrainProfile prof = sample.profile();
			float spdNorm = Math.clamp((float) (speedMps / 18.0), 0.1f, 1.0f);
			float kickSpd = 0.7f + spdNorm * 2.4f;
			muzzleBlastPool.spawnBillboard(
				pt[0] + rearDir[0] * 0.25,
				pt[1] + 0.14,
				pt[2] + rearDir[2] * 0.25,
				rearDir[0] * kickSpd * 0.45f + (nextUnit() - 0.5f) * 0.55f,
				0.35f + spdNorm * 0.65f,
				rearDir[2] * kickSpd * 0.45f + (nextUnit() - 0.5f) * 0.55f,
				1.95f, 0.18f,
				0.16f + nextUnit() * 0.08f,
				0.72f + spdNorm * 0.58f,
				(nextUnit() - 0.5f) * 1.3f,
				prof.dustRgb(), prof.dustRgb(),
				0.28f + spdNorm * 0.16f,
				false, false,
				SpriteKind.SMOKE,
				0.75f + nextUnit() * 0.45f
			);
			if (speedMps > 5.5 && !prof.sparkable() && ((tickCounter + wheelIdx) % 3 == 0)) {
				muzzleBlastPool.spawnDirtClod(
					pt[0], pt[1] + 0.08, pt[2],
					rearDir[0] * (kickSpd * 0.85f) + (nextUnit() - 0.5f) * 1.1f,
					1.3f + spdNorm * 1.4f,
					rearDir[2] * (kickSpd * 0.85f) + (nextUnit() - 0.5f) * 1.1f,
					sample.surfaceY(),
					0.04f + nextUnit() * 0.035f,
					(wheelIdx & 1) == 0 ? prof.clodRgb() : prof.clodAltRgb(),
					0.55f + nextUnit() * 0.35f
				);
			}
		}
		return firstSample;
	}

	private void emitWheeledLandingDustBurst(
		ClientLevel level,
		WheeledChassisDef wheeled,
		InterpolatedVehiclePose interp,
		float[] leftWheelOffsets,
		float[] rightWheelOffsets
	) {
		for (WheelDef wheel : wheeled.wheels()) {
			float[] sideOffsets = wheel.side() == WheelSide.LEFT ? leftWheelOffsets : rightWheelOffsets;
			int axle = wheel.axleIndex();
			float off = (sideOffsets != null && axle >= 0 && axle < sideOffsets.length) ? sideOffsets[axle] : 0.0f;
			float[] c = wheel.center();
			double[] pt = interp.toWorldPoint(
				wheeled.rootBone(),
				new float[] {c[0], c[1] + off - wheel.radiusU(), c[2]},
				0.2f
			);
			GroundSample sample = findGroundSample(level, pt[0], pt[1], pt[2]);
			if (sample == null) {
				continue;
			}
			TerrainProfile prof = sample.profile();
			float[] outDir = interp.toWorldDirection(wheeled.rootBone(), new float[] {c[0] >= 0.0f ? 1.0f : -1.0f, 0.25f, 0.0f});
			muzzleBlastPool.spawnBillboard(
				pt[0], pt[1] + 0.14, pt[2],
				outDir[0] * 2.4f, 0.75f + nextUnit() * 0.45f, outDir[2] * 2.4f,
				1.9f, 0.18f,
				0.28f, 1.18f,
				(nextUnit() - 0.5f) * 1.4f,
				prof.dustRgb(), prof.dustRgb(),
				0.48f, false, false,
				SpriteKind.SMOKE,
				0.95f + nextUnit() * 0.40f
			);
		}
	}

	private void emitTrackSnapBurst(TrackSideDef side, InterpolatedVehiclePose interp) {
		List<float[]> centers = side.roadwheelCenters();
		if (centers.isEmpty()) {
			return;
		}
		for (int i = 0; i < centers.size(); i += 2) {
			float[] c = centers.get(i);
			double[] pt = interp.toWorldPoint(side.rootBone(), new float[] {c[0], c[1] + 2.0f, c[2]}, 0.5f);
			for (int s = 0; s < 3; s++) {
				muzzleBlastPool.spawnSpark(
					pt[0], pt[1], pt[2],
					(nextUnit() - 0.5f) * 8.0f,
					2.5f + nextUnit() * 5.0f,
					(nextUnit() - 0.5f) * 8.0f,
					0.35f + nextUnit() * 0.25f,
					0xFFE498
				);
			}
			muzzleBlastPool.spawnDirtClod(
				pt[0], pt[1], pt[2],
				(nextUnit() - 0.5f) * 4.5f,
				2.8f + nextUnit() * 3.5f,
				(nextUnit() - 0.5f) * 4.5f,
				Math.floor(pt[1]),
				0.08f,
				0x2B2A29,
				1.1f + nextUnit() * 0.5f
			);
		}
	}

	/**
	 * Computes engine-kind-specific exhaust plume style:
	 * {@link EngineKind#DIESEL} emits dark carbon soot puffs (especially on throttle spikes) with cooler FLIR signature,
	 * while {@link EngineKind#TURBINE} emits light translucent shimmer haze with bright-hot FLIR exhaust signature.
	 */
	public static ExhaustStyle computeExhaustStyle(
		EngineKind engineKind,
		float rpmNorm,
		boolean throttleSpike,
		boolean engineDamaged
	) {
		float clampedRpm = Math.clamp(rpmNorm, 0.05f, 1.0f);
		if (engineDamaged) {
			return new ExhaustStyle(0x262422, 0x4E4C4A, 0.66f, 0.24f, 1.35f, 1.85f, true);
		}
		if (engineKind == EngineKind.DIESEL) {
			int startRgb = throttleSpike ? 0x1E1C1A : 0x363432;
			int endRgb = throttleSpike ? 0x4C4A48 : 0x6A6866;
			float alpha = throttleSpike ? (0.48f + clampedRpm * 0.22f) : (0.28f + clampedRpm * 0.16f);
			return new ExhaustStyle(
				startRgb, endRgb, alpha,
				throttleSpike ? 0.22f : 0.16f,
				throttleSpike ? 1.25f : (0.82f + clampedRpm * 0.35f),
				throttleSpike ? 1.65f : (1.20f + clampedRpm * 0.35f),
				false
			);
		}
		// Gas turbine: faint light-grey heat shimmer in DAY, bright hot plume in FLIR!
		return new ExhaustStyle(
			0x8C9096, 0xB6BAC0,
			0.16f + clampedRpm * 0.10f,
			0.15f,
			0.70f + clampedRpm * 0.35f,
			0.95f + clampedRpm * 0.30f,
			true
		);
	}

	private void emitExhaustSmoke(
		List<ExhaustDef> exhausts,
		InterpolatedVehiclePose interp,
		EngineKind engineKind,
		float engineRpm,
		boolean throttleSpike,
		boolean engineDamaged,
		boolean essActive
	) {
		if (exhausts.isEmpty()) {
			return;
		}
		float rpmNorm = Math.clamp(engineRpm / 3000.0f, 0.1f, 1.0f);
		int interval = (engineDamaged || essActive) ? 1 : (throttleSpike || rpmNorm > 0.55f ? 2 : 3);
		if ((tickCounter % interval) != 0) {
			return;
		}
		ExhaustStyle style = computeExhaustStyle(engineKind, rpmNorm, throttleSpike, engineDamaged);
		for (ExhaustDef ex : exhausts) {
			double[] pos = interp.toWorldPoint(ex.parentBone(), ex.pos(), 1.2f);
			float[] dir = interp.toWorldDirection(ex.parentBone(), ex.dir());
			if (essActive) {
				// Dense white non-thermal diesel-fuel ESS smoke plume streaming straight out of the exhaust vents.
				float essSpd = 2.6f + rpmNorm * 2.2f;
				muzzleBlastPool.spawnBillboard(
					pos[0], pos[1], pos[2],
					dir[0] * essSpd + (nextUnit() - 0.5f) * 0.7f,
					dir[1] * essSpd + 0.55f + nextUnit() * 0.35f,
					dir[2] * essSpd + (nextUnit() - 0.5f) * 0.7f,
					0.85f, 0.30f,
					0.45f, 2.35f + nextUnit() * 0.65f,
					(nextUnit() - 0.5f) * 1.4f,
					0xF0F2EC, 0xD8DCD6,
					0.74f, false, false,
					2.8f + nextUnit() * 1.0f
				);
				continue;
			}
			float speed = 1.6f + rpmNorm * 2.6f;
			muzzleBlastPool.spawnBillboard(
				pos[0], pos[1], pos[2],
				dir[0] * speed + (nextUnit() - 0.5f) * 0.35f,
				dir[1] * speed + 0.45f + nextUnit() * 0.25f,
				dir[2] * speed + (nextUnit() - 0.5f) * 0.35f,
				1.35f, 0.60f,
				style.startRadiusM(),
				style.endRadiusM(),
				(nextUnit() - 0.5f) * 1.3f,
				style.startRgb(), style.endRgb(),
				style.alpha(), false, style.hotThermal(),
				style.lifetimeS()
			);
		}
	}

	public record WreckAnchors(
		float[] turretRingGeo,
		String engineDeckBone,
		float[] engineDeckGeo,
		String hatchBone,
		float[] hatchGeo
	) {
	}

	/**
	 * Derives wreck fire, engine-deck smoke, and turret-hatch flame anchors directly from {@link VehicleSpec}
	 * so lower-profile hulls/turrets (T-90M, T-72B3, T-55AM) never spawn floating flames at Abrams roof heights.
	 */
	public static WreckAnchors resolveWreckAnchors(VehicleSpec spec) {
		if (spec == null) {
			return new WreckAnchors(
				new float[] {0.0f, 25.0f, 0.0f},
				"hull_body",
				new float[] {0.0f, 25.0f, 26.0f},
				"turret",
				new float[] {0.0f, 40.0f, 4.0f}
			);
		}
		float[] hullHalf = spec.mobility().hullHalfExtentsU();
		float hullDeckY = hullHalf[1] * 2.0f;

		float[] ringGeo = new float[] {0.0f, hullDeckY, 0.0f};
		for (ModuleDef m : spec.modules()) {
			if (m.kind() == ModuleKind.TURRET_RING) {
				float[] c = m.center();
				float[] he = m.halfExtents();
				ringGeo = new float[] {c[0], c[1] + he[1], c[2]};
				break;
			}
		}

		String engineBone = "hull_body";
		float[] engineGeo = new float[] {0.0f, hullDeckY, hullHalf[2] * 0.55f};
		for (ModuleDef m : spec.modules()) {
			if (m.kind() == ModuleKind.ENGINE && !m.id().toLowerCase(Locale.ROOT).contains("radiator")) {
				float[] c = m.center();
				float[] he = m.halfExtents();
				engineBone = m.parentBone();
				engineGeo = new float[] {c[0], c[1] + he[1] + 2.5f, c[2]};
				break;
			}
		}

		String hatchBone = spec.turret().yawBone();
		float[] hatchGeo = null;
		for (ArmorPlateDef p : spec.armorPlates()) {
			if (p.id().toLowerCase(Locale.ROOT).contains("turret_roof")) {
				float[] c = p.center();
				float[] he = p.halfExtents();
				hatchBone = p.parentBone();
				hatchGeo = new float[] {c[0], c[1] + he[1] + 1.0f, c[2]};
				break;
			}
		}
		if (hatchGeo == null) {
			float maxCrewTopY = Float.NEGATIVE_INFINITY;
			float crewZ = 0.0f;
			for (ModuleDef m : spec.modules()) {
				if (m.kind() == ModuleKind.COMMANDER || m.kind() == ModuleKind.GUNNER) {
					float top = m.center()[1] + m.halfExtents()[1] + 2.0f;
					if (top > maxCrewTopY) {
						maxCrewTopY = top;
						crewZ = m.center()[2];
						hatchBone = m.parentBone();
					}
				}
			}
			hatchGeo = Float.isFinite(maxCrewTopY)
				? new float[] {0.0f, maxCrewTopY, crewZ}
				: new float[] {0.0f, hullDeckY + 12.0f, 0.0f};
		}

		return new WreckAnchors(ringGeo, engineBone, engineGeo, hatchBone, hatchGeo);
	}

	static int nationArmorDebrisRgb(NationId nation) {
		if (nation == null) {
			return 0xA89572;
		}
		return switch (nation) {
			case USA -> 0xA89572;
			case RU -> 0x556246;
			case DE -> 0x58624C;
		};
	}

	private void emitKnockedOutWreckSmoke(VehicleClientEntity entity, VehicleSpec spec, InterpolatedVehiclePose interp) {
		long phase = tickCounter + entity.vehicleId() * 5L;
		WreckAnchors anchors = resolveWreckAnchors(spec);
		float invU = 1.0f / (spec != null && Float.isFinite(spec.unitsPerMeter()) && spec.unitsPerMeter() > 0.0f ? spec.unitsPerMeter() : 16.0f);
		if (entity.isTurretDetached()) {
			// Variation 1 (Catastrophic Turret-Toss Wreck): raging open turret-ring inferno, pitch-black oil plume & embers.
			double[] ring = interp.toWorldPoint("hull_body", anchors.turretRingGeo(), anchors.turretRingGeo()[1] * invU);
			if ((phase % 2) == 0) {
				double ox = (nextUnit() - 0.5f) * 1.1;
				double oz = (nextUnit() - 0.5f) * 1.1;
				muzzleBlastPool.spawnBillboard(
					ring[0] + ox, ring[1] + 0.25, ring[2] + oz,
					(nextUnit() - 0.5f) * 0.65f, 2.7f + nextUnit() * 1.3f, (nextUnit() - 0.5f) * 0.65f,
					0.48f, 0.65f,
					0.62f + nextUnit() * 0.22f,
					3.10f + nextUnit() * 1.05f,
					(nextUnit() - 0.5f) * 1.1f,
					0x141212, 0x343230,
					0.84f, false, true,
					3.8f + nextUnit() * 1.4f
				);
			}
			for (int i = 0; i < 2; i++) {
				double ox = (nextUnit() - 0.5f) * 1.05;
				double oz = (nextUnit() - 0.5f) * 1.05;
				muzzleBlastPool.spawnBillboard(
					ring[0] + ox, ring[1] + 0.14, ring[2] + oz,
					(nextUnit() - 0.5f) * 0.55f, 2.2f + nextUnit() * 1.6f, (nextUnit() - 0.5f) * 0.55f,
					1.4f, 1.3f,
					0.36f + nextUnit() * 0.14f, 1.05f + nextUnit() * 0.30f,
					(nextUnit() - 0.5f) * 2.5f,
					0xFFE064, 0xDF2808,
					0.88f, true, true,
					0.52f + nextUnit() * 0.26f
				);
			}
			if ((phase % 4) == 0) {
				muzzleBlastPool.spawnSpark(
					ring[0] + (nextUnit() - 0.5f) * 0.9,
					ring[1] + 0.35,
					ring[2] + (nextUnit() - 0.5f) * 0.9,
					(nextUnit() - 0.5f) * 2.6f,
					4.5f + nextUnit() * 4.2f,
					(nextUnit() - 0.5f) * 2.6f,
					0.65f + nextUnit() * 0.45f,
					0xFFE078
				);
			}
			return;
		}

		// Variation 2 (Crew-KO / Engine Burn-Down Wreck, turret attached): smoldering hatches/engine deck + secondary cookoff pops.
		if ((phase % 3) == 0) {
			double[] deck = interp.toWorldPoint(anchors.engineDeckBone(), anchors.engineDeckGeo(), anchors.engineDeckGeo()[1] * invU);
			muzzleBlastPool.spawnBillboard(
				deck[0] + (nextUnit() - 0.5f) * 0.9, deck[1] + 0.15, deck[2] + (nextUnit() - 0.5f) * 0.9,
				(nextUnit() - 0.5f) * 0.45f, 1.7f + nextUnit() * 0.8f, (nextUnit() - 0.5f) * 0.45f,
				0.60f, 0.45f,
				0.42f + nextUnit() * 0.16f,
				2.15f + nextUnit() * 0.75f,
				(nextUnit() - 0.5f) * 0.9f,
				0x242220, 0x4E4C4A,
				0.68f, false, true,
				3.0f + nextUnit() * 1.1f
			);
		}
		if ((phase % 4) == 0) {
			double[] hatch = interp.toWorldPoint(anchors.hatchBone(), anchors.hatchGeo(), anchors.hatchGeo()[1] * invU);
			muzzleBlastPool.spawnBillboard(
				hatch[0] + (nextUnit() - 0.5f) * 0.55, hatch[1] + 0.08, hatch[2] + (nextUnit() - 0.5f) * 0.55,
				(nextUnit() - 0.5f) * 0.35f, 1.3f + nextUnit() * 0.9f, (nextUnit() - 0.5f) * 0.35f,
				1.7f, 0.9f,
				0.22f + nextUnit() * 0.08f, 0.68f + nextUnit() * 0.22f,
				(nextUnit() - 0.5f) * 2.0f,
				0xFFBE38, 0xDC300A,
				0.74f, true, true,
				0.40f + nextUnit() * 0.20f
			);
		}
		// Periodic secondary cookoff spark pops venting out of turret hatches (~every 1.8 s).
		if ((phase % 37) == 0) {
			float[] hg = anchors.hatchGeo();
			double[] hatch = interp.toWorldPoint(anchors.hatchBone(), new float[] {hg[0], hg[1] + 1.0f, hg[2]}, (hg[1] + 1.0f) * invU);
			for (int i = 0; i < 8; i++) {
				muzzleBlastPool.spawnSpark(
					hatch[0], hatch[1], hatch[2],
					(nextUnit() - 0.5f) * 5.2f,
					4.0f + nextUnit() * 5.5f,
					(nextUnit() - 0.5f) * 5.2f,
					0.45f + nextUnit() * 0.35f,
					(i & 1) == 0 ? 0xFFF4B8 : 0xFF8420
				);
			}
			muzzleBlastPool.spawnBillboard(
				hatch[0], hatch[1] + 0.15, hatch[2],
				0.0f, 2.6f, 0.0f,
				2.0f, 1.0f,
				0.35f, 1.15f,
				(nextUnit() - 0.5f) * 2.4f,
				0xFFF2AA, 0xE8440E,
				0.88f, true, true,
				0.32f
			);
		}
	}

	private void tickAmbientAtmosphereVfx(ClientLevel level, Vec3 camPos) {
		if (level == null || camPos == null) {
			return;
		}
		scratchFireOrigins.clear();
		for (ActiveFuelFirePatch fp : worldState.fuelFirePatches()) {
			if (fp.remainingS() > 0.0f) {
				scratchFireOrigins.add(fp.pos());
			}
		}
		for (VehicleClientEntity veh : worldState.vehicles()) {
			var curr = veh.currState();
			if ((curr.flags() & Sector0Flags.FLAG_FIRE_ACTIVE) != 0) {
				double[] p = curr.pos();
				scratchFireOrigins.add(new double[] {p[0], p[1] + 1.4, p[2]});
			}
			// Moving vehicles wading through water produce water spray droplets & ripples.
			if ((curr.flags() & Sector0Flags.FLAG_KNOCKED_OUT) == 0 && (tickCounter % 3 == 0)) {
				float[] v = curr.vel();
				float spdSq = v[0] * v[0] + v[2] * v[2];
				if (spdSq > 1.2f) {
					double[] p = curr.pos();
					BlockPos waterPos = BlockPos.containing(p[0], p[1] + 0.35, p[2]);
					if (level.getFluidState(waterPos).is(FluidTags.WATER)) {
						Sector0AmbientVfxController.emitWaterImpactSplash(
							muzzleBlastPool, Sector0AtmosphereState.shared(),
							p[0], p[1] + 0.45, p[2],
							Math.clamp((float) Math.sqrt(spdSq) * 0.14f, 0.45f, 1.25f),
							++rngCounter
						);
					}
				}
			}
		}
		BlockPos camBlock = BlockPos.containing(camPos.x, camPos.y, camPos.z);
		int groundH = level.getHeight(
			net.minecraft.world.level.levelgen.Heightmap.Types.MOTION_BLOCKING_NO_LEAVES,
			camBlock.getX(), camBlock.getZ()
		);
		double groundY = groundH > level.getMinY() ? groundH : (camPos.y - 1.6);
		BlockState groundBlock = level.getBlockState(BlockPos.containing(camPos.x, groundY - 0.5, camPos.z));
		boolean nearSand = groundBlock.is(BlockTags.SAND) || groundBlock.is(Blocks.SANDSTONE) || groundBlock.is(Blocks.RED_SANDSTONE);

		ambientVfxController.tick(
			muzzleBlastPool,
			Sector0AtmosphereState.shared(),
			Sector0AtmosphereBridge.lastOpticsProfile(),
			Sector0ShaderConfig.tier(),
			Sector0ShaderConfig.sunRaysAndWeatherEnabled(),
			camPos.x, camPos.y, camPos.z,
			groundY,
			nearSand,
			scratchFireOrigins
		);
	}

	private static boolean isVehicleGettingWashed(ClientLevel level, double[] pos) {
		if (pos == null || pos.length < 3) {
			return false;
		}
		BlockPos lower = BlockPos.containing(pos[0], pos[1] + 0.35, pos[2]);
		if (level.getFluidState(lower).is(FluidTags.WATER)) {
			return true;
		}
		BlockPos roof = BlockPos.containing(pos[0], pos[1] + 2.5, pos[2]);
		return level.isRainingAt(roof);
	}

	private static TerrainProfile classifyTerrain(BlockState ground) {
		if (ground.is(BlockTags.MUD)) {
			return PROF_MUD;
		}
		if (ground.is(BlockTags.SAND)) {
			return PROF_SAND;
		}
		if (ground.is(BlockTags.SNOW)) {
			return PROF_SNOW;
		}
		if (ground.is(Blocks.GRASS_BLOCK) || ground.is(Blocks.PODZOL) || ground.is(Blocks.MYCELIUM)) {
			return PROF_GRASS;
		}
		if (ground.is(BlockTags.DIRT)
			|| ground.is(Blocks.FARMLAND)
			|| ground.is(Blocks.DIRT_PATH)
			|| ground.is(Blocks.CLAY)
			|| ground.is(Blocks.SOUL_SAND)
			|| ground.is(Blocks.SOUL_SOIL)) {
			return PROF_DIRT;
		}
		if (ground.is(Blocks.GRAVEL) || ground.is(Blocks.SUSPICIOUS_GRAVEL)) {
			return PROF_GRAVEL;
		}
		return PROF_STONE;
	}

	/**
	 * Resolves the world-space blowout vent origin dynamically from the vehicle's {@code blowout_panel == true}
	 * ammo module (zero hardcoded bone names).
	 */
	public static double[] resolveBlowoutOrigin(
		VehicleClientEntity entity,
		VehicleSpec spec,
		InterpolatedVehiclePose interp
	) {
		DetachedTurretSim detached = entity.detachedTurretSim().orElse(null);
		if (detached != null) {
			return new double[] {detached.x(), detached.y() + 0.85, detached.z()};
		}
		if (spec != null) {
			for (ModuleDef m : spec.modules()) {
				if (m.blowoutPanel()) {
					float[] c = m.center();
					float[] he = m.halfExtents();
					return interp.toWorldPoint(
						m.parentBone(),
						new float[] {c[0], c[1] + he[1] + 2.0f, c[2]},
						2.45f
					);
				}
			}
			return interp.toWorldPoint(spec.turret().yawBone(), new float[] {0.0f, 38.0f, 16.0f}, 2.45f);
		}
		return interp.toWorldPoint("bustle", new float[] {0.0f, 38.9f, 28.8f}, 2.45f);
	}

	private void emitBrokenDecoDebris(
		VehicleAssets va,
		InterpolatedVehiclePose interp,
		long newlyBrokenMask,
		double[] vehPos
	) {
		long bits = newlyBrokenMask;
		double floorY = vehPos[1];
		int emittedPieces = 0;
		while (bits != 0L && emittedPieces < 12) {
			int bit = Long.numberOfTrailingZeros(bits);
			bits &= (bits - 1L);
			var opt = va.geo().findDecoCube(bit);
			if (opt.isEmpty()) {
				continue;
			}
			emittedPieces++;
			var info = opt.get();
			double[] wp = interp.toWorldPoint(info.parentBone(), info.centerGeo(), 1.9f);
			float dx = (float) (wp[0] - vehPos[0]);
			float dz = (float) (wp[2] - vehPos[2]);
			float horizLen = (float) Math.hypot(dx, dz);
			float outX = horizLen > 0.1f ? dx / horizLen : (nextUnit() - 0.5f) * 2.0f;
			float outZ = horizLen > 0.1f ? dz / horizLen : (nextUnit() - 0.5f) * 2.0f;
			float[] sz = info.sizeGeo();
			float maxDimM = Math.max(sz[0], Math.max(sz[1], sz[2])) / Math.max(va.spec().unitsPerMeter(), 1.0f);
			float chunkSize = Math.clamp(maxDimM * 0.42f, 0.08f, 0.22f);
			boolean darkMetal = info.parentBone().contains("smoke") || info.parentBone().equals("hull_rear");
			int debrisRgb = darkMetal ? 0x3D3E40 : nationArmorDebrisRgb(va.spec().nation());

			for (int c = 0; c < 2; c++) {
				float spd = 2.6f + nextUnit() * 3.8f;
				muzzleBlastPool.spawnDirtClod(
					wp[0], wp[1], wp[2],
					outX * spd + (nextUnit() - 0.5f) * 2.4f,
					2.2f + nextUnit() * 3.4f,
					outZ * spd + (nextUnit() - 0.5f) * 2.4f,
					floorY,
					chunkSize * (c == 0 ? 1.0f : 0.65f),
					c == 0 ? debrisRgb : 0x524A3E,
					1.65f + nextUnit() * 0.85f
				);
			}
			for (int s = 0; s < 5; s++) {
				muzzleBlastPool.spawnSpark(
					wp[0], wp[1], wp[2],
					outX * (3.2f + nextUnit() * 4.5f) + (nextUnit() - 0.5f) * 3.0f,
					1.4f + nextUnit() * 3.2f,
					outZ * (3.2f + nextUnit() * 4.5f) + (nextUnit() - 0.5f) * 3.0f,
					0.24f + nextUnit() * 0.22f,
					(s & 1) == 0 ? 0xFFE698 : 0xFF9C38
				);
			}
			muzzleBlastPool.spawnBillboard(
				wp[0], wp[1], wp[2],
				outX * 0.9f, 0.55f + nextUnit() * 0.35f, outZ * 0.9f,
				2.0f, 0.15f,
				0.14f, 0.52f,
				(nextUnit() - 0.5f) * 2.2f,
				0x8E8980, 0x62605C,
				0.38f, false, false,
				0.95f + nextUnit() * 0.45f
			);
		}
	}

	/**
	 * Spawns terrain-matched micro-dust/snow puffs on combat roll, prone dive, or fatigued landing.
	 */
	public void emitTacticalMovementDust(ClientLevel level, double x, double y, double z, float intensity01, int count) {
		if (level == null || !Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) {
			return;
		}
		GroundSample sample = findGroundSample(level, x, y, z);
		TerrainProfile prof = sample != null ? sample.profile() : PROF_DIRT;
		muzzleBlastPool.spawnTacticalMovementDust(
			x, sample != null ? sample.surfaceY() : y, z,
			prof.dustRgb(), prof.clodRgb(),
			intensity01, count
		);
	}

	private static GroundSample findGroundSample(ClientLevel level, double x, double y, double z) {
		BlockPos pos = BlockPos.containing(x, y - 0.25, z);
		BlockState state = level.getBlockState(pos);
		if (!state.isAir() && (state.is(Blocks.SNOW) || !state.getCollisionShape(level, pos).isEmpty())) {
			return new GroundSample(pos, state, classifyTerrain(state));
		}
		BlockPos surfacePos = BlockPos.containing(x, y + 0.05, z);
		BlockState surfaceState = level.getBlockState(surfacePos);
		if (surfaceState.is(Blocks.SNOW)) {
			return new GroundSample(surfacePos, surfaceState, PROF_SNOW);
		}
		BlockPos belowPos = pos.below();
		BlockState below = level.getBlockState(belowPos);
		if (!below.isAir() && !below.getCollisionShape(level, belowPos).isEmpty()) {
			return new GroundSample(belowPos, below, classifyTerrain(below));
		}
		return null;
	}

	private static float findModuleHp(List<ModuleStatusEntry> modules, String id) {
		for (ModuleStatusEntry m : modules) {
			if (m.id().equals(id)) {
				return m.destroyed() ? 0.0f : m.hpRatio();
			}
		}
		return 1.0f;
	}

	private float nextUnit() {
		int h = (++rngCounter) * 747796405 + 289133645;
		h = ((h >>> ((h >>> 28) + 4)) ^ h) * 277803737;
		h = h ^ (h >>> 22);
		return (h & 0xFFFF) / 65535.0f;
	}

	private int lastLocalVomitSeq;
	private int localVomitBurstTicks;

	private void emitMedicalVomitParticles(ClientLevel level, ClientWorldState worldState) {
		Minecraft mc = Minecraft.getInstance();
		if (mc != null && mc.player != null) {
			MedicalDetailedState det = worldState.localDetailedMedical().orElse(null);
			if (det != null) {
				if (det.vomitEventSeq() != lastLocalVomitSeq) {
					lastLocalVomitSeq = det.vomitEventSeq();
					localVomitBurstTicks = 10;
				}
				if (localVomitBurstTicks > 0) {
					localVomitBurstTicks--;
					spawnVomitBurst(mc.player);
				}
			}
		}
		int localId = (mc != null && mc.player != null) ? mc.player.getId() : Integer.MIN_VALUE;
		for (PeerMedicalVisualSync peer : worldState.peerMedicalVisuals().values()) {
			if (peer.entityId() == localId || peer.animKind() != MedicalClientState.ANIM_VOMIT_BEND) {
				continue;
			}
			Entity ent = level.getEntity(peer.entityId());
			if (ent != null) {
				spawnVomitBurst(ent);
			}
		}
	}

	private void spawnVomitBurst(Entity ent) {
		double yawRad = Math.toRadians(ent.getYRot());
		double fwdX = -Math.sin(yawRad);
		double fwdZ = Math.cos(yawRad);
		double mx = ent.getX() + fwdX * 0.32;
		double my = ent.getY() + 1.12;
		double mz = ent.getZ() + fwdZ * 0.32;
		for (int i = 0; i < 3; i++) {
			float spreadX = (nextUnit() - 0.5f) * 0.35f;
			float spreadZ = (nextUnit() - 0.5f) * 0.35f;
			muzzleBlastPool.spawnBillboard(
				mx, my, mz,
				(float) (fwdX * 1.1) + spreadX,
				-0.6f - nextUnit() * 0.8f,
				(float) (fwdZ * 1.1) + spreadZ,
				1.2f, -3.5f,
				0.07f, 0.14f,
				(nextUnit() - 0.5f) * 2.0f,
				0x7A8C38, 0x556426,
				0.82f, false, false,
				SpriteKind.SMOKE,
				0.55f + nextUnit() * 0.25f
			);
		}
	}

	private static int lerpRgb(int c0, int c1, float t) {
		float cl = Math.clamp(t, 0.0f, 1.0f);
		int r = Math.round(((c0 >>> 16) & 0xFF) + (((c1 >>> 16) & 0xFF) - ((c0 >>> 16) & 0xFF)) * cl);
		int g = Math.round(((c0 >>> 8) & 0xFF) + (((c1 >>> 8) & 0xFF) - ((c0 >>> 8) & 0xFF)) * cl);
		int b = Math.round((c0 & 0xFF) + ((c1 & 0xFF) - (c0 & 0xFF)) * cl);
		return (Math.clamp(r, 0, 255) << 16) | (Math.clamp(g, 0, 255) << 8) | Math.clamp(b, 0, 255);
	}
}
