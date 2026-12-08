package com.sector0.client.radio;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.math.Axis;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalAssetRegistry.MedicalModelAssets;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.MedicalPoseAnimator;
import com.sector0.client.medical.MedicalPoseAnimator.FirstPersonHandOffset;
import com.sector0.client.medical.MedicalPoseAnimator.ProvisionLoopController;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.OrdnanceAssetRegistry;
import com.sector0.client.model.OrdnanceAssetRegistry.OrdnanceAssets;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec.CabRadioDef;
import com.sector0.client.model.VehicleSpec.CabRadioStyle;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.DetailedZoneEntry;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.GrenadeEvent;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.PeerMedicalVisualSync;
import com.sector0.client.protocol.Sector0Messages.PeerRadioVisual;
import com.sector0.client.protocol.Sector0Messages.PeerUavVisualEntry;
import com.sector0.client.protocol.Sector0Messages.PeerUavVisualSync;
import com.sector0.client.protocol.Sector0Messages.RadioSpectrumSnapshot;
import com.sector0.client.protocol.Sector0Messages.ServerMessage;
import com.sector0.client.radio.EquipmentAssetRegistry.EquipmentAssets;
import com.sector0.client.radio.RadioInteractionResolver.VehicleMountHit;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.uav.UavAssetRegistry;
import com.sector0.client.uav.UavAssetRegistry.UavAssets;
import com.sector0.client.uav.UavWorldRenderer;
import com.sector0.client.vfx.DecalTextureAtlas;
import com.sector0.client.vfx.MuzzleBlastPool;
import com.sector0.client.weapon.WeaponAssetRegistry;
import com.sector0.client.weapon.WeaponWorldRenderer;
import java.util.ArrayDeque;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.OptionalDouble;
import java.util.Set;
import java.util.function.BooleanSupplier;
import net.minecraft.client.Minecraft;
import net.minecraft.client.model.player.PlayerModel;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.FirstPersonHandsAndItemsRenderer;
import net.minecraft.client.renderer.OrderedSubmitNodeCollector;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.player.AvatarRenderer;
import net.minecraft.client.renderer.entity.state.AvatarRenderState;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.FirstPersonHandsAndItemsRenderState;
import net.minecraft.client.renderer.state.level.FirstPersonHandsAndItemsRenderState.HandRenderSelection;
import net.minecraft.client.renderer.state.level.PlayerRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.util.Mth;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.HumanoidArm;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.level.LightLayer;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix3f;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Renders 1st-person and 3rd-person Sector-0 equipment, controllers, head-mounted FPV goggles,
 * portable UAVs/launchers/ordnance, animated grenades with spinning spoon debris, deployed/mounted
 * EW units, and translucent green placement silhouettes.
 */
public final class EquipmentWorldRenderer {
	public record BoneMotion(float dx, float dy, float dz, float rotXRad, float rotYRad, float rotZRad) {
		public static final BoneMotion ZERO = new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f);
	}

	public record GrenadeHandPose(boolean pinPulled, float pinPullProgress01, boolean spoonPopped) {
		public static final GrenadeHandPose IDLE = new GrenadeHandPose(false, 0.0f, false);
	}

	public record TwoHandedGripAnchors(
		float leftX,
		float leftY,
		float leftZ,
		float rightX,
		float rightY,
		float rightZ,
		float armPitchDeg,
		float armRollDeg
	) {
	}

	private record TwoHandedItemPose(
		float baseY,
		float baseZ,
		float basePitchDeg,
		float rollMul,
		float itemYawDeg,
		float itemScale
	) {
	}

	public static final class GrenadeSpoonDebris {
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
		private float prevRotXRad;
		private float rotXRad;
		private float prevRotZRad;
		private float rotZRad;
		private final float spinXRadPerS;
		private final float spinZRadPerS;
		private float ageSeconds;
		private boolean resting;

		GrenadeSpoonDebris(
			String grenadeId,
			double x, double y, double z,
			float vx, float vy, float vz,
			float spinXRadPerS, float spinZRadPerS
		) {
			this.grenadeId = EquipmentAssetRegistry.ID_F1_GRENADE.equals(grenadeId)
				? EquipmentAssetRegistry.ID_F1_GRENADE
				: EquipmentAssetRegistry.ID_M67_GRENADE;
			this.x = Double.isFinite(x) ? x : 0.0;
			this.y = Double.isFinite(y) ? y : 0.0;
			this.z = Double.isFinite(z) ? z : 0.0;
			this.prevX = this.x;
			this.prevY = this.y;
			this.prevZ = this.z;
			this.vx = Float.isFinite(vx) ? vx : 0.0f;
			this.vy = Float.isFinite(vy) ? vy : 0.0f;
			this.vz = Float.isFinite(vz) ? vz : 0.0f;
			this.spinXRadPerS = Float.isFinite(spinXRadPerS) ? spinXRadPerS : 12.0f;
			this.spinZRadPerS = Float.isFinite(spinZRadPerS) ? spinZRadPerS : 18.0f;
		}

		void step(float dtSeconds, SolidBlockQuery solidWorld) {
			prevX = x;
			prevY = y;
			prevZ = z;
			prevRotXRad = rotXRad;
			prevRotZRad = rotZRad;
			ageSeconds += dtSeconds;
			if (resting) {
				return;
			}
			float drag = Math.clamp(1.0f - 0.35f * dtSeconds, 0.0f, 1.0f);
			vx *= drag;
			vy = (vy - GRAVITY_MPS2 * dtSeconds) * drag;
			vz *= drag;
			double nx = x + vx * (double) dtSeconds;
			double ny = y + vy * (double) dtSeconds;
			double nz = z + vz * (double) dtSeconds;
			if (solidWorld != null && vy < 0.0f) {
				OptionalDouble surf = solidWorld.surfaceHeightBelow(nx, Math.max(prevY, ny) + 0.12, nz, Math.abs(prevY - ny) + 0.4);
				if (surf.isPresent() && ny <= surf.getAsDouble() + 0.02) {
					ny = surf.getAsDouble() + 0.02;
					if (Math.abs(vy) < 0.7f) {
						vx = 0.0f;
						vy = 0.0f;
						vz = 0.0f;
						resting = true;
					} else {
						vy = -vy * 0.28f;
						vx *= 0.55f;
						vz *= 0.55f;
					}
				}
			}
			x = nx;
			y = ny;
			z = nz;
			if (!resting) {
				rotXRad += spinXRadPerS * dtSeconds;
				rotZRad += spinZRadPerS * dtSeconds;
			}
		}

		public String grenadeId() { return grenadeId; }
		public double prevX() { return prevX; }
		public double prevY() { return prevY; }
		public double prevZ() { return prevZ; }
		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public float prevRotXRad() { return prevRotXRad; }
		public float rotXRad() { return rotXRad; }
		public float prevRotZRad() { return prevRotZRad; }
		public float rotZRad() { return rotZRad; }
		public float ageSeconds() { return ageSeconds; }
		public boolean resting() { return resting; }
	}

	private static final class EntityGrenadeAnimState {
		String grenadeId = EquipmentAssetRegistry.ID_M67_GRENADE;
		boolean pinPulled;
		long pinPullStartMs;
		boolean spoonPopped;
		boolean spoonDebrisSpawned;
	}

	public static final float CONTROLLER_STICK_MAX_TILT_DEG = 22.0f;
	public static final float FPV_GOGGLES_IDLE_PITCH_DEG = -32.0f;
	public static final float FPV_GOGGLES_LIVE_PITCH_DEG = 0.0f;
	public static final float GRENADE_PIN_PULL_DURATION_S = 0.42f;
	public static final double LAUNCHER_PLACE_MAX_DIST_M = 3.5;

	private static final float GRAVITY_MPS2 = 9.81f;
	// Vanilla PlayerModel arm wrist center in AvatarRenderer.renderHand space (pivot +/-5/16, +2/16 + zRot +/-0.1).
	private static final float HAND_WRIST_LOCAL_X = 0.437f;
	private static final float HAND_WRIST_LOCAL_Y = 0.741f;
	private static final float TWO_HANDED_ARM_SCALE = 0.56f;
	private static final float TWO_HANDED_ARM_YAW_DEG = 14.0f;
	private static final float SPOON_DEBRIS_LIFETIME_S = 3.2f;
	private static final float SPOON_DEBRIS_SCALE = 0.28f;
	private static final int MAX_SPOON_DEBRIS = 32;
	private static final double SHAHED_MAX_SLOPE_COS = Math.cos(Math.toRadians(12.0));
	private static final double LANCET_MAX_SLOPE_COS = Math.cos(Math.toRadians(15.0));
	private static final Identifier FALLBACK_SOLID_WHITE_TEX = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"vfx/solid_white"
	);

	private static final Set<Integer> SEEN_DESTROYED_SPARK_IDS = new HashSet<>();
	private static final ArrayDeque<GrenadeSpoonDebris> SPOON_DEBRIS = new ArrayDeque<>(MAX_SPOON_DEBRIS);
	private static final Map<Integer, EntityGrenadeAnimState> ENTITY_GRENADE_STATES = new HashMap<>();
	private static final Map<Integer, Float> GOGGLES_SMOOTH_PITCH_DEG = new HashMap<>();

	private static float localStickLeftX;
	private static float localStickLeftY;
	private static float localStickRightX;
	private static float localStickRightY;
	private static String localGrenadeId;
	private static float localGrenadePinPullProgress01;
	private static boolean localGrenadeSpoonPopped;
	private static boolean localGrenadeSpoonDebrisSpawned;
	private static long localGrenadeCookStartMs;
	private static boolean localFpvGogglesLowered;
	private static BooleanSupplier localFpvGogglesLoweredSupplier = () -> false;

	private EquipmentWorldRenderer() {
	}

	public static void clearEphemeralState() {
		SEEN_DESTROYED_SPARK_IDS.clear();
		SPOON_DEBRIS.clear();
		ENTITY_GRENADE_STATES.clear();
		GOGGLES_SMOOTH_PITCH_DEG.clear();
		localStickLeftX = 0.0f;
		localStickLeftY = 0.0f;
		localStickRightX = 0.0f;
		localStickRightY = 0.0f;
		localGrenadeId = null;
		localGrenadePinPullProgress01 = 0.0f;
		localGrenadeSpoonPopped = false;
		localGrenadeSpoonDebrisSpawned = false;
		localGrenadeCookStartMs = 0L;
		localFpvGogglesLowered = false;
	}

	public static void setControllerStickInput(float leftX, float leftY, float rightX, float rightY) {
		localStickLeftX = clampStickAxis(leftX);
		localStickLeftY = clampStickAxis(leftY);
		localStickRightX = clampStickAxis(rightX);
		localStickRightY = clampStickAxis(rightY);
	}

	public static float[] controllerStickInput() {
		return new float[] {localStickLeftX, localStickLeftY, localStickRightX, localStickRightY};
	}

	public static void setLocalGrenadeHandState(String grenadeId, float pinPullProgress01, boolean spoonPopped) {
		String cleanId = EquipmentAssetRegistry.isGrenadeItemId(grenadeId) ? grenadeId : null;
		float clamped = Float.isFinite(pinPullProgress01) ? Math.clamp(pinPullProgress01, 0.0f, 1.0f) : 0.0f;
		boolean triggerDebris = spoonPopped && !localGrenadeSpoonDebrisSpawned;
		boolean wasCooked = localGrenadeSpoonPopped;
		localGrenadeId = cleanId;
		localGrenadePinPullProgress01 = clamped;
		localGrenadeSpoonPopped = spoonPopped;
		if (!spoonPopped || cleanId == null) {
			localGrenadeSpoonDebrisSpawned = false;
			localGrenadeCookStartMs = 0L;
			return;
		}
		if (!wasCooked) {
			localGrenadeCookStartMs = System.currentTimeMillis();
		}
		if (triggerDebris) {
			localGrenadeSpoonDebrisSpawned = true;
			spawnLocalGrenadeSpoonDebris(cleanId);
		}
	}

	public static String localGrenadeId() {
		return localGrenadeId;
	}

	public static boolean isLocalGrenadePinPulled() {
		return localGrenadeId != null;
	}

	public static boolean isLocalGrenadeCooked() {
		return localGrenadeId != null && localGrenadeSpoonPopped;
	}

	public static float localGrenadePinPullProgress01() {
		return localGrenadePinPullProgress01;
	}

	public static float localGrenadeCookElapsedS(long nowMs) {
		if (!isLocalGrenadeCooked() || localGrenadeCookStartMs <= 0L) {
			return 0.0f;
		}
		return Math.max(0.0f, (nowMs - localGrenadeCookStartMs) * 0.001f);
	}

	public static void setLocalFpvGogglesLowered(boolean lowered) {
		localFpvGogglesLowered = lowered;
	}

	public static void setLocalFpvGogglesLoweredSupplier(BooleanSupplier supplier) {
		localFpvGogglesLoweredSupplier = supplier != null ? supplier : () -> false;
	}

	public static boolean isLocalFpvGogglesLowered() {
		return localFpvGogglesLowered || localFpvGogglesLoweredSupplier.getAsBoolean();
	}

	public static boolean shouldHideFirstPersonHands() {
		return shouldHideFirstPersonHands(
			Sector0ClientMod.worldState().localSeat().isPresent(),
			Sector0ClientMod.isTacticalRadioScreenOpen(),
			Sector0ClientMod.isUavCameraOrMissionActive()
		);
	}

	public static boolean shouldHideFirstPersonHands(
		boolean seated,
		boolean tacticalRadioOpen,
		boolean uavCameraOrMissionActive
	) {
		return seated || tacticalRadioOpen || uavCameraOrMissionActive;
	}

	public static float computeStickTiltRad(float axis01) {
		return (float) Math.toRadians(CONTROLLER_STICK_MAX_TILT_DEG) * clampStickAxis(axis01);
	}

	/**
	 * Builds live {@code stick_left} and {@code stick_right} rotations in Bedrock geo coordinates.
	 * Geo X-mirror + 1P YP 180° places {@code stick_right} (-X_geo) on screen-left and
	 * {@code stick_left} (+X_geo) on screen-right, so viewer left/right inputs map accordingly.
	 */
	public static Map<String, BoneMotion> buildControllerMotions(
		float leftX,
		float leftY,
		float rightX,
		float rightY
	) {
		return Map.of(
			"stick_right", new BoneMotion(0.0f, 0.0f, 0.0f, computeStickTiltRad(leftY), -computeStickTiltRad(leftX), 0.0f),
			"stick_left", new BoneMotion(0.0f, 0.0f, 0.0f, computeStickTiltRad(rightY), -computeStickTiltRad(rightX), 0.0f)
		);
	}

	/**
	 * Resolves the dominant held two-handed Sector-0 item ID across left and right hands,
	 * preferring the player's main arm when both hands hold two-handed items.
	 */
	public static String resolveDominantTwoHandedItem(String rightId, String leftId, boolean rightHanded) {
		boolean right2h = EquipmentAssetRegistry.isTwoHandedItemId(rightId);
		boolean left2h = EquipmentAssetRegistry.isTwoHandedItemId(leftId);
		if (right2h && left2h) {
			return rightHanded ? rightId : leftId;
		}
		if (right2h) {
			return rightId;
		}
		if (left2h) {
			return leftId;
		}
		return null;
	}

	public static float computeFpvGogglesVisorPitchDeg(boolean lowered) {
		return lowered ? FPV_GOGGLES_LIVE_PITCH_DEG : FPV_GOGGLES_IDLE_PITCH_DEG;
	}

	public static Map<String, BoneMotion> buildFpvGogglesMotions(float visorPitchDeg) {
		float safePitch = Float.isFinite(visorPitchDeg) ? Math.clamp(visorPitchDeg, -45.0f, 15.0f) : FPV_GOGGLES_IDLE_PITCH_DEG;
		// Negate Bedrock pitch sign so -32 deg pitches the visor UP onto the forehead.
		return Map.of("visor", new BoneMotion(0.0f, 0.0f, 0.0f, (float) Math.toRadians(-safePitch), 0.0f, 0.0f));
	}

	public static float computeGrenadePinPullProgress(float elapsedSeconds) {
		if (!Float.isFinite(elapsedSeconds) || elapsedSeconds <= 0.0f) {
			return 0.0f;
		}
		return Math.clamp(elapsedSeconds / GRENADE_PIN_PULL_DURATION_S, 0.0f, 1.0f);
	}

	public static Map<String, BoneMotion> buildGrenadeHandMotions(float pinPullProgress01) {
		float p = Float.isFinite(pinPullProgress01) ? Math.clamp(pinPullProgress01, 0.0f, 1.0f) : 0.0f;
		if (p <= 1e-5f) {
			return Map.of();
		}
		float eased = p * p * (3.0f - 2.0f * p);
		return Map.of(
			"pin_ring",
			new BoneMotion(
				-5.2f * eased,
				0.8f * eased * eased,
				0.0f,
				0.0f,
				(float) Math.toRadians(-30.0f * eased),
				(float) Math.toRadians(22.0f * eased)
			)
		);
	}

	public static Set<String> computeHiddenGrenadeHandBones(boolean spoonPopped) {
		return spoonPopped ? Set.of("safety_spoon", "pin_ring") : Set.of();
	}

	public static boolean isValidLauncherGroundTarget(
		String itemId,
		boolean hasHit,
		double distM,
		double normalY
	) {
		if (!hasHit || !EquipmentAssetRegistry.isLauncherItemId(itemId)) {
			return false;
		}
		if (!Double.isFinite(distM) || distM < 0.0 || distM > LAUNCHER_PLACE_MAX_DIST_M) {
			return false;
		}
		double minNy = EquipmentAssetRegistry.ID_SHAHED_LAUNCHER_RAIL.equals(itemId)
			? SHAHED_MAX_SLOPE_COS
			: LANCET_MAX_SLOPE_COS;
		return Double.isFinite(normalY) && normalY >= minNy;
	}

	public static float resolveLauncherGroundYawRad(double lookX, double lookZ) {
		if (!Double.isFinite(lookX) || !Double.isFinite(lookZ) || (lookX * lookX + lookZ * lookZ) <= 1e-8) {
			return 0.0f;
		}
		return (float) Math.atan2(-lookX, -lookZ);
	}

	public static void onServerMessage(ServerMessage msg) {
		long nowMs = System.currentTimeMillis();
		if (msg instanceof GrenadeEvent event) {
			onGrenadeEvent(event, nowMs);
		} else if (msg instanceof PeerUavVisualSync sync) {
			onPeerUavVisualSync(sync, nowMs);
		}
	}

	public static void onGrenadeEvent(GrenadeEvent event, long nowMs) {
		if (event == null) {
			return;
		}
		int throwerId = event.throwerEntityId();
		EntityGrenadeAnimState state = ENTITY_GRENADE_STATES.computeIfAbsent(throwerId, ignored -> new EntityGrenadeAnimState());
		if (EquipmentAssetRegistry.isGrenadeItemId(event.grenadeId())) {
			state.grenadeId = event.grenadeId();
		}
		switch (event.eventKind()) {
			case 0 -> { // PinPulled
				if (!state.pinPulled) {
					state.pinPullStartMs = nowMs;
				}
				state.pinPulled = true;
				state.spoonPopped = false;
				state.spoonDebrisSpawned = false;
			}
			case 1 -> { // SpoonPopped
				state.pinPulled = true;
				state.spoonPopped = true;
				int localId = resolveLocalPlayerId();
				boolean alreadySpawnedLocally = (throwerId == localId) && localGrenadeSpoonDebrisSpawned;
				if (!state.spoonDebrisSpawned && !alreadySpawnedLocally) {
					state.spoonDebrisSpawned = true;
					double[] p = event.pos();
					spawnSpoonDebrisAt(state.grenadeId, p[0], p[1], p[2], 1.6f, 2.2f, 0.8f);
				}
			}
			case 2, 6 -> { // SpawnThrown or PinCancelled
				state.pinPulled = false;
				state.spoonPopped = false;
				state.spoonDebrisSpawned = false;
			}
			default -> {
			}
		}
	}

	public static void onPeerUavVisualSync(PeerUavVisualSync sync, long nowMs) {
		if (sync == null) {
			return;
		}
		int localId = resolveLocalPlayerId();
		for (PeerUavVisualEntry entry : sync.peers()) {
			if (entry == null) {
				continue;
			}
			EntityGrenadeAnimState state = ENTITY_GRENADE_STATES.computeIfAbsent(
				entry.entityId(), ignored -> new EntityGrenadeAnimState()
			);
			if (EquipmentAssetRegistry.isGrenadeItemId(entry.heldItemId())) {
				state.grenadeId = entry.heldItemId();
			}
			if (entry.grenadePinPulled()) {
				if (!state.pinPulled) {
					state.pinPullStartMs = nowMs;
				}
				state.pinPulled = true;
			} else if (!entry.grenadeSpoonPopped()) {
				state.pinPulled = false;
				state.spoonPopped = false;
				state.spoonDebrisSpawned = false;
			}
			if (entry.grenadeSpoonPopped()) {
				boolean wasPopped = state.spoonPopped;
				state.spoonPopped = true;
				boolean alreadyLocal = (entry.entityId() == localId) && localGrenadeSpoonDebrisSpawned;
				if (!wasPopped && !state.spoonDebrisSpawned && !alreadyLocal) {
					state.spoonDebrisSpawned = true;
					spawnSpoonDebrisForEntityId(entry.entityId(), state.grenadeId);
				}
			}
		}
	}

	public static GrenadeHandPose resolveEntityGrenadeHandPose(
		int entityId,
		boolean isLocal,
		PeerUavVisualEntry peerUav,
		long nowMs
	) {
		if (isLocal && (localGrenadePinPullProgress01 > 0.0f || localGrenadeSpoonPopped)) {
			return new GrenadeHandPose(true, localGrenadePinPullProgress01, localGrenadeSpoonPopped);
		}
		EntityGrenadeAnimState tracked = ENTITY_GRENADE_STATES.get(entityId);
		boolean pinPulled = (tracked != null && tracked.pinPulled)
			|| (peerUav != null && peerUav.grenadePinPulled());
		boolean spoonPopped = (tracked != null && tracked.spoonPopped)
			|| (peerUav != null && peerUav.grenadeSpoonPopped());
		if (!pinPulled && !spoonPopped) {
			return GrenadeHandPose.IDLE;
		}
		float progress = spoonPopped
			? 1.0f
			: (tracked != null && tracked.pinPullStartMs > 0L
				? computeGrenadePinPullProgress((nowMs - tracked.pinPullStartMs) * 0.001f)
				: 1.0f);
		return new GrenadeHandPose(true, progress, spoonPopped);
	}

	public static void tickEffects(float dtSeconds, SolidBlockQuery solidWorld) {
		if (!Float.isFinite(dtSeconds) || dtSeconds <= 0.0f) {
			return;
		}
		Iterator<GrenadeSpoonDebris> it = SPOON_DEBRIS.iterator();
		while (it.hasNext()) {
			GrenadeSpoonDebris d = it.next();
			d.step(dtSeconds, solidWorld);
			if (d.ageSeconds() >= SPOON_DEBRIS_LIFETIME_S) {
				it.remove();
			}
		}
		int localId = resolveLocalPlayerId();
		boolean localDown = isLocalFpvGogglesLowered()
			|| Sector0ClientMod.worldState().peerUavVisual(localId).map(PeerUavVisualEntry::gogglesDown).orElse(false);
		stepGogglesSmoothPitch(localId, localDown, dtSeconds);
		for (PeerUavVisualEntry peer : Sector0ClientMod.worldState().peerUavVisuals()) {
			if (peer.entityId() != localId) {
				stepGogglesSmoothPitch(peer.entityId(), peer.gogglesDown(), dtSeconds);
			}
		}
	}

	public static List<GrenadeSpoonDebris> activeGrenadeSpoonDebris() {
		return List.copyOf(SPOON_DEBRIS);
	}

	public static void renderSpoonDebris(
		SubmitNodeCollector collector,
		PoseStack poseStack,
		Vec3 cam,
		float partialTick,
		boolean flirActive,
		ClientLevel level
	) {
		if (collector == null || poseStack == null || cam == null || SPOON_DEBRIS.isEmpty()) {
			return;
		}
		OrdnanceAssetRegistry ordReg = OrdnanceAssetRegistry.shared();
		for (GrenadeSpoonDebris d : SPOON_DEBRIS) {
			OrdnanceAssets ord = ordReg.tryGet(d.grenadeId()).orElse(null);
			if (ord == null) {
				continue;
			}
			GeoBone spoonBone = ord.geo().findBone("safety_spoon").orElse(null);
			if (spoonBone == null || spoonBone.quads().isEmpty()) {
				continue;
			}
			Map<String, Matrix4f> restMats = resolveEquipmentBones(ord.geo(), ord.meta().unitsPerMeter(), Map.of());
			Matrix4f spoonMat = restMats.get("safety_spoon");
			if (spoonMat == null) {
				continue;
			}
			double wx = InterpolationMath.lerp(d.prevX(), d.x(), partialTick);
			double wy = InterpolationMath.lerp(d.prevY(), d.y(), partialTick);
			double wz = InterpolationMath.lerp(d.prevZ(), d.z(), partialTick);
			float rx = InterpolationMath.lerpAngleRad(d.prevRotXRad(), d.rotXRad(), partialTick);
			float rz = InterpolationMath.lerpAngleRad(d.prevRotZRad(), d.rotZRad(), partialTick);
			int light = flirActive ? LightCoordsUtil.FULL_BRIGHT : sampleBlockLight(level, wx, wy, wz);
			int tint = flirActive ? 0xFFE6E6E6 : 0xFFFFFFFF;
			float[] pivot = spoonBone.pivot();
			float invU = 1.0f / ord.meta().unitsPerMeter();

			poseStack.pushPose();
			poseStack.translate(wx - cam.x, wy - cam.y, wz - cam.z);
			poseStack.rotate(new Quaternionf().rotationZYX(rz, 0.0f, rx));
			poseStack.scale(SPOON_DEBRIS_SCALE, SPOON_DEBRIS_SCALE, SPOON_DEBRIS_SCALE);
			poseStack.translate(pivot[0] * invU, -pivot[1] * invU, -pivot[2] * invU);
			collector.submitCustomGeometry(
				poseStack,
				RenderTypes.entityCutoutCull(ord.textureId()),
				(pose, vc) -> {
					Matrix4f worldMat = new Matrix4f(pose.pose()).mul(spoonMat);
					Matrix3f normalMat = new Matrix3f(pose.normal()).mul(new Matrix3f(spoonMat)).scale(ord.meta().unitsPerMeter());
					Sector0WorldRenderer.emitQuads(
						vc, spoonBone.quads(), worldMat, normalMat, light, tint, new Vector3f(), new Vector3f()
					);
				}
			);
			poseStack.popPose();
		}
	}

	public static int tacticalRadioLedArgb(
		boolean powerOn,
		boolean txActive,
		boolean rxActive,
		boolean jammed,
		long nowMs
	) {
		if (!powerOn) {
			return 0xFF282D30;
		}
		if (jammed) {
			return ((nowMs / 180L) & 1L) == 0L ? 0xFFFF9820 : 0xFF643408;
		}
		if (txActive) {
			return 0xFFFF342A;
		}
		if (rxActive) {
			return 0xFF5CFF84;
		}
		return 0xFF2EC858;
	}

	public static int ewJammerLedArgb(boolean active, int jamMode, boolean destroyed, long nowMs) {
		if (destroyed || !active) {
			return 0xFF24282C;
		}
		return switch (jamMode) {
			case RadioClientState.JAM_MODE_UAV_ONLY -> 0xFF38D4FF;
			case RadioClientState.JAM_MODE_RADIO_NARROW -> 0xFF3EE86C;
			case RadioClientState.JAM_MODE_RADIO_WIDE -> {
				double pulse = 0.72 + 0.28 * Math.sin((nowMs * 0.001) * Math.PI * 2.0 * 2.2);
				int r = Math.clamp((int) Math.round(255 * pulse), 0, 255);
				int g = Math.clamp((int) Math.round(74 * pulse), 0, 255);
				int b = Math.clamp((int) Math.round(42 * pulse), 0, 255);
				yield 0xFF000000 | (r << 16) | (g << 8) | b;
			}
			default -> 0xFF38D4FF;
		};
	}

	public static int cabRadioLedArgb(boolean powerOn, CabRadioStyle style, boolean scanning, long nowMs) {
		if (!powerOn) {
			return 0xFF242628;
		}
		if (scanning && ((nowMs / 160L) & 1L) == 0L) {
			return 0xFF56DCF2;
		}
		return style == CabRadioStyle.USA_TACTICAL_GREEN ? 0xFF54F278 : 0xFFFFB238;
	}

	/**
	 * Resolves every bone in an equipment {@link GeoModel} to local meters with X-mirror
	 * ({@code diag(-1/u, 1/u, 1/u) * M_geo}), matching {@link com.sector0.client.model.GeoModelLoader} winding.
	 */
	public static Map<String, Matrix4f> resolveEquipmentBones(
		GeoModel geo,
		float unitsPerMeter,
		Map<String, BoneMotion> motions
	) {
		float invU = 1.0f / (Float.isFinite(unitsPerMeter) && unitsPerMeter > 0.0f ? unitsPerMeter : 16.0f);
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);
		List<GeoBone> bones = geo.bones();
		Matrix4f[] cache = new Matrix4f[bones.size()];
		boolean[] visiting = new boolean[bones.size()];
		Map<String, BoneMotion> safeMotions = motions == null ? Map.of() : motions;

		for (int i = 0; i < bones.size(); i++) {
			resolveBoneRecursive(i, geo, bones, safeMotions, visiting, cache);
		}
		Map<String, Matrix4f> out = new LinkedHashMap<>(bones.size());
		for (int i = 0; i < bones.size(); i++) {
			if (cache[i] != null) {
				out.put(bones.get(i).name(), new Matrix4f(mirrorScale).mul(cache[i]));
			}
		}
		return out;
	}

	private static Matrix4f resolveBoneRecursive(
		int idx,
		GeoModel geo,
		List<GeoBone> bones,
		Map<String, BoneMotion> motions,
		boolean[] visiting,
		Matrix4f[] cache
	) {
		if (cache[idx] != null) {
			return cache[idx];
		}
		if (visiting[idx]) {
			return null;
		}
		visiting[idx] = true;
		GeoBone bone = bones.get(idx);
		Matrix4f parentMat = new Matrix4f();
		if (bone.parent() != null) {
			int parentIdx = geo.boneIndex(bone.parent());
			if (parentIdx >= 0) {
				Matrix4f resolved = resolveBoneRecursive(parentIdx, geo, bones, motions, visiting, cache);
				if (resolved != null) {
					parentMat = resolved;
				}
			}
		}
		visiting[idx] = false;

		BoneMotion motion = motions.getOrDefault(bone.name(), BoneMotion.ZERO);
		Quaternionf liveRot = new Quaternionf()
			.rotationZYX(motion.rotZRad(), motion.rotYRad(), motion.rotXRad());
		Quaternionf totalRot = liveRot.mul(bone.restRotationQuat());
		float[] pivot = bone.pivot();
		Matrix4f local = new Matrix4f()
			.translation(pivot[0] + motion.dx(), pivot[1] + motion.dy(), pivot[2] + motion.dz())
			.rotate(totalRot)
			.translate(-pivot[0], -pivot[1], -pivot[2]);
		Matrix4f world = new Matrix4f(parentMat).mul(local);
		cache[idx] = world;
		return world;
	}

	public static Map<String, BoneMotion> buildLocalTacticalRadioMotions(
		RadioClientState radioState,
		long nowMs
	) {
		Map<String, BoneMotion> motions = new HashMap<>();
		boolean powerOn = radioState != null && radioState.handheldPower();
		boolean tx = radioState != null && radioState.handheldTx();
		float freqNorm = radioState != null
			? Math.clamp((radioState.handheldFreqKhz() - 30_000) / 78_000.0f, 0.0f, 1.0f)
			: 0.74f;
		float vol01 = radioState != null ? Math.clamp(radioState.handheldVol(), 0.0f, 1.0f) : 0.75f;

		motions.put("btn_power_side", new BoneMotion(powerOn ? 0.12f : 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));
		motions.put("btn_ptt_side", new BoneMotion(tx ? -0.12f : 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));
		motions.put("knob_freq", new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, freqNorm * (float) (Math.PI * 6.0), 0.0f));
		motions.put("knob_vol", new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, (-135.0f + vol01 * 270.0f) * (float) Math.PI / 180.0f, 0.0f));
		double tSec = (nowMs & 0xFFFFFL) * 0.001;
		motions.put("antenna", new BoneMotion(
			0.0f, 0.0f, 0.0f,
			(float) Math.toRadians(1.2 * Math.sin(tSec * 2.6)),
			0.0f,
			(float) Math.toRadians(1.6 * Math.cos(tSec * 2.1))
		));
		return motions;
	}

	/**
	 * Submits custom 1st-person hands + 3D models for all 21 Sector-0 items (radios, EW jammers,
	 * UAV tablet/controllers/goggles, portable UAVs/launchers, ordnance modules, animated grenades, and batteries).
	 */
	public static void submitFirstPersonHands(
		FirstPersonHandsAndItemsRenderer vanillaRenderer,
		float partialTicks,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		PlayerRenderState playerState,
		FirstPersonHandsAndItemsRenderState fph
	) {
		if (playerState == null || fph == null || playerState.avatarRenderState == null) {
			return;
		}
		ItemStack mainStack = fph.mainHandItem == null ? ItemStack.EMPTY : fph.mainHandItem;
		ItemStack offStack = fph.offHandItem == null ? ItemStack.EMPTY : fph.offHandItem;
		if (WeaponWorldRenderer.shouldHandleFirstPerson(mainStack, offStack)) {
			WeaponWorldRenderer.submitFirstPersonWeapon(partialTicks, poseStack, collector, playerState, fph);
			return;
		}
		var useAnim = Sector0ClientMod.medicalUseAnimController();
		useAnim.stepFrame();
		boolean activeMedUseAnim = useAnim.isActive()
			&& MedicalAssetRegistry.isMedicalOrProvision(useAnim.itemId());
		String rawMainId = EquipmentAssetRegistry.resolveHeldItemId(mainStack).orElse(null);
		String rawOffId = EquipmentAssetRegistry.resolveHeldItemId(offStack).orElse(null);
		String mainId = EquipmentAssetRegistry.isSector0ItemId(rawMainId) ? rawMainId : null;
		String offId = EquipmentAssetRegistry.isSector0ItemId(rawOffId) ? rawOffId : null;
		boolean hasMedMain = MedicalAssetRegistry.isMedicalOrProvision(rawMainId);
		boolean hasMedOff = MedicalAssetRegistry.isMedicalOrProvision(rawOffId);
		if (mainId == null && offId == null && !hasMedMain && !hasMedOff && !activeMedUseAnim) {
			vanillaRenderer.submitHandsWithItems(partialTicks, poseStack, collector, playerState, fph);
			return;
		}

		Minecraft mc = Minecraft.getInstance();
		int packedLight = resolveLocalPlayerLight(mc, playerState);
		long nowMs = System.currentTimeMillis();
		AvatarRenderState avatarState = playerState.avatarRenderState;
		@SuppressWarnings("unchecked")
		AvatarRenderer<?> avatarRenderer = mc.getEntityRenderDispatcher().getRenderer(avatarState);
		Identifier skinTex = avatarState.skin.body().texturePath();

		// Camera view sway matching FirstPersonHandsAndItemsRenderer.
		poseStack.pushPose();
		poseStack.rotateDegrees(Axis.XP, (fph.viewXRot - fph.xBob) * 0.1f);
		poseStack.rotateDegrees(Axis.YP, (fph.viewYRot - fph.yBob) * 0.1f);

		boolean rightHanded = avatarState.mainArm == HumanoidArm.RIGHT;
		String rightId = rightHanded ? mainId : offId;
		String leftId = rightHanded ? offId : mainId;
		String twoHandedId = resolveDominantTwoHandedItem(rightId, leftId, rightHanded);

		if (twoHandedId != null) {
			boolean mainTwoHanded = twoHandedId.equals(mainId);
			float equipProgress = mainTwoHanded
				? (1.0f - Mth.lerp(partialTicks, fph.oldMainHandHeight, fph.mainHandHeight))
				: (1.0f - Mth.lerp(partialTicks, fph.oldOffHandHeight, fph.offHandHeight));
			submitFirstPersonTwoHandedItem(
				twoHandedId, poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight, equipProgress, nowMs
			);
			poseStack.popPose();
			return;
		}

		if (activeMedUseAnim) {
			submitFirstPersonMedicalHand(
				poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
				avatarState.mainArm, useAnim.itemId(), 0.0f, 0.0f, nowMs
			);
			poseStack.popPose();
			return;
		}

		if (fph.handRenderSelection == null || fph.handRenderSelection.renderMainHand) {
			float equipProgress = 1.0f - Mth.lerp(partialTicks, fph.oldMainHandHeight, fph.mainHandHeight);
			float swing = fph.attackHand == InteractionHand.MAIN_HAND ? avatarState.swingAnimation : 0.0f;
			if (mainId != null) {
				submitFirstPersonSingleHandItem(
					mainId, poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
					avatarState.mainArm, equipProgress, swing, nowMs
				);
			} else if (hasMedMain) {
				submitFirstPersonMedicalHand(
					poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
					avatarState.mainArm, rawMainId, equipProgress, swing, nowMs
				);
			}
		}
		if (fph.handRenderSelection == null || fph.handRenderSelection.renderOffHand) {
			float equipProgress = 1.0f - Mth.lerp(partialTicks, fph.oldOffHandHeight, fph.offHandHeight);
			float swing = fph.attackHand == InteractionHand.OFF_HAND ? avatarState.swingAnimation : 0.0f;
			if (offId != null) {
				submitFirstPersonSingleHandItem(
					offId, poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
					avatarState.mainArm.getOpposite(), equipProgress, swing, nowMs
				);
			} else if (hasMedOff) {
				submitFirstPersonMedicalHand(
					poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
					avatarState.mainArm.getOpposite(), rawOffId, equipProgress, swing, nowMs
				);
			}
		}
		poseStack.popPose();

		// Preserve vanilla rendering ONLY for an opposite hand holding an unrelated non-Sector-0/non-medical item.
		boolean needVanillaMain = mainId == null && !hasMedMain && !mainStack.isEmpty()
			&& (fph.handRenderSelection == null || fph.handRenderSelection.renderMainHand);
		boolean needVanillaOff = offId == null && !hasMedOff && !offStack.isEmpty()
			&& (fph.handRenderSelection == null || fph.handRenderSelection.renderOffHand);
		if (needVanillaMain || needVanillaOff) {
			HandRenderSelection saved = fph.handRenderSelection;
			fph.handRenderSelection = needVanillaMain ? HandRenderSelection.RENDER_MAIN_HAND_ONLY : HandRenderSelection.RENDER_OFF_HAND_ONLY;
			try {
				vanillaRenderer.submitHandsWithItems(partialTicks, poseStack, collector, playerState, fph);
			} finally {
				fph.handRenderSelection = saved;
			}
		}
	}

	public static TwoHandedGripAnchors twoHandedGripAnchors(String itemId) {
		if (itemId == null) {
			return new TwoHandedGripAnchors(-0.20f, 0.05f, 0.02f, 0.20f, 0.05f, 0.02f, -72.0f, 14.0f);
		}
		return switch (itemId) {
			case EquipmentAssetRegistry.ID_UAV_TABLET ->
				new TwoHandedGripAnchors(-0.25f, 0.14f, 0.01f, 0.25f, 0.14f, 0.01f, -44.0f, 12.0f);
			case EquipmentAssetRegistry.ID_FPV_CONTROLLER ->
				new TwoHandedGripAnchors(-0.22f, 0.11f, 0.03f, 0.22f, 0.11f, 0.03f, -42.0f, 14.0f);
			case EquipmentAssetRegistry.ID_MAVIC_RC ->
				new TwoHandedGripAnchors(-0.23f, 0.11f, 0.03f, 0.23f, 0.11f, 0.03f, -42.0f, 14.0f);
			case EquipmentAssetRegistry.ID_FPV_QUAD_10 ->
				new TwoHandedGripAnchors(-0.19f, 0.04f, 0.05f, 0.19f, 0.04f, -0.02f, -80.0f, 16.0f);
			case EquipmentAssetRegistry.ID_MAVIC_3T ->
				new TwoHandedGripAnchors(-0.16f, 0.04f, 0.04f, 0.16f, 0.04f, -0.02f, -80.0f, 15.0f);
			case EquipmentAssetRegistry.ID_RQ20_PUMA ->
				new TwoHandedGripAnchors(-0.21f, 0.01f, 0.06f, 0.20f, 0.01f, -0.04f, -78.0f, 16.0f);
			case EquipmentAssetRegistry.ID_SHAHED_136 ->
				new TwoHandedGripAnchors(-0.21f, -0.01f, 0.06f, 0.22f, -0.01f, -0.04f, -78.0f, 16.0f);
			case EquipmentAssetRegistry.ID_LANCET_3 ->
				new TwoHandedGripAnchors(-0.19f, -0.01f, 0.06f, 0.19f, -0.01f, -0.04f, -78.0f, 16.0f);
			case EquipmentAssetRegistry.ID_EW_JAMMER_DOME ->
				new TwoHandedGripAnchors(-0.23f, 0.10f, 0.02f, 0.23f, 0.10f, 0.02f, -78.0f, 15.0f);
			case EquipmentAssetRegistry.ID_SHAHED_LAUNCHER_RAIL ->
				new TwoHandedGripAnchors(-0.22f, 0.09f, 0.07f, 0.22f, 0.09f, -0.04f, -76.0f, 16.0f);
			case EquipmentAssetRegistry.ID_LANCET_3_CATAPULT ->
				new TwoHandedGripAnchors(-0.20f, 0.09f, 0.07f, 0.20f, 0.09f, -0.04f, -76.0f, 16.0f);
			default ->
				new TwoHandedGripAnchors(-0.20f, 0.05f, 0.02f, 0.20f, 0.05f, 0.02f, -72.0f, 14.0f);
		};
	}

	private static TwoHandedItemPose resolveTwoHandedItemPose(String itemId) {
		if (EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(itemId)) {
			return new TwoHandedItemPose(-0.36f, -0.74f, 16.0f, 1.0f, 180.0f, 0.84f);
		}
		if (EquipmentAssetRegistry.isSupportedEquipmentModelId(itemId)) {
			boolean isTablet = EquipmentAssetRegistry.ID_UAV_TABLET.equals(itemId);
			return new TwoHandedItemPose(-0.34f, isTablet ? -0.68f : -0.66f, isTablet ? -24.0f : -26.0f, 0.5f, 180.0f, 0.68f);
		}
		boolean isLauncher = EquipmentAssetRegistry.isLauncherItemId(itemId);
		boolean angledFixedWing = EquipmentAssetRegistry.ID_RQ20_PUMA.equals(itemId)
			|| EquipmentAssetRegistry.ID_SHAHED_136.equals(itemId)
			|| EquipmentAssetRegistry.ID_LANCET_3.equals(itemId);
		float scale = switch (itemId) {
			case EquipmentAssetRegistry.ID_SHAHED_LAUNCHER_RAIL -> 0.18f;
			case EquipmentAssetRegistry.ID_LANCET_3_CATAPULT -> 0.28f;
			case EquipmentAssetRegistry.ID_RQ20_PUMA -> 0.30f;
			case EquipmentAssetRegistry.ID_SHAHED_136 -> 0.22f;
			case EquipmentAssetRegistry.ID_LANCET_3 -> 0.34f;
			case EquipmentAssetRegistry.ID_FPV_QUAD_10 -> 0.46f;
			case EquipmentAssetRegistry.ID_MAVIC_3T -> 0.56f;
			default -> 0.40f;
		};
		float baseZ = isLauncher ? -0.82f : (EquipmentAssetRegistry.ID_SHAHED_136.equals(itemId) ? -0.76f : -0.74f);
		return new TwoHandedItemPose(
			isLauncher ? -0.37f : -0.30f,
			baseZ,
			isLauncher ? 12.0f : 15.0f,
			0.4f,
			(angledFixedWing || isLauncher) ? 145.0f : 155.0f,
			scale
		);
	}

	/**
	 * Projects the 1st-person left or right hand wrist center into NDC {@code [ndcX, ndcY]}
	 * using the exact same item + arm matrix chain as {@link #submitFirstPersonTwoHandedItem}.
	 */
	public static float[] computeTwoHandedWristNdc(
		String itemId,
		boolean rightHand,
		float fovDeg,
		float aspect
	) {
		TwoHandedItemPose itemPose = resolveTwoHandedItemPose(itemId);
		TwoHandedGripAnchors grip = twoHandedGripAnchors(itemId);
		float sideSign = rightHand ? 1.0f : -1.0f;
		float ax = rightHand ? grip.rightX() : grip.leftX();
		float ay = rightHand ? grip.rightY() : grip.leftY();
		float az = rightHand ? grip.rightZ() : grip.leftZ();
		float wristLocalX = rightHand ? -HAND_WRIST_LOCAL_X : HAND_WRIST_LOCAL_X;

		Matrix4f mat = new Matrix4f()
			.translate(0.0f, itemPose.baseY(), itemPose.baseZ())
			.rotateX((float) Math.toRadians(itemPose.basePitchDeg()))
			.translate(ax, ay, az)
			.rotateY((float) Math.toRadians(sideSign * TWO_HANDED_ARM_YAW_DEG))
			.rotateX((float) Math.toRadians(grip.armPitchDeg()))
			.rotateZ((float) Math.toRadians(sideSign * grip.armRollDeg()))
			.scale(TWO_HANDED_ARM_SCALE, TWO_HANDED_ARM_SCALE, TWO_HANDED_ARM_SCALE)
			.translate(-wristLocalX, -HAND_WRIST_LOCAL_Y, 0.0f);
		Vector3f viewWrist = mat.transformPosition(new Vector3f(wristLocalX, HAND_WRIST_LOCAL_Y, 0.0f));
		float safeFov = Float.isFinite(fovDeg) ? Math.clamp(fovDeg, 30.0f, 120.0f) : 70.0f;
		float safeAspect = Float.isFinite(aspect) && aspect > 0.1f ? aspect : (16.0f / 9.0f);
		float tanHalf = (float) Math.tan(Math.toRadians(safeFov * 0.5));
		float depth = Math.max(1e-4f, -viewWrist.z);
		float ndcX = viewWrist.x / (depth * tanHalf * safeAspect);
		float ndcY = viewWrist.y / (depth * tanHalf);
		return new float[] {ndcX, ndcY};
	}

	private static void submitFirstPersonTwoHandedItem(
		String itemId,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderer<?> avatarRenderer,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		float equipProgress,
		long nowMs
	) {
		double tSec = (nowMs & 0xFFFFFL) * 0.001;
		float breatheY = (float) Math.sin(tSec * 2.2) * 0.008f;
		float breatheRoll = (float) Math.cos(tSec * 1.6) * 0.9f;
		TwoHandedItemPose itemPose = resolveTwoHandedItemPose(itemId);

		poseStack.pushPose();
		poseStack.translate(0.0f, itemPose.baseY() - equipProgress * 0.8f + breatheY, itemPose.baseZ());
		poseStack.rotateDegrees(Axis.XP, itemPose.basePitchDeg());
		poseStack.rotateDegrees(Axis.ZP, breatheRoll * itemPose.rollMul());

		// Render both hands inside the held item's poseStack so fists lock onto the grips in 1:1 sway/breathe lockstep.
		submitTwoHandedForearms(
			itemId, poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight
		);

		poseStack.rotateDegrees(Axis.YP, itemPose.itemYawDeg());
		poseStack.scale(itemPose.itemScale(), itemPose.itemScale(), itemPose.itemScale());

		if (EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(itemId)) {
			Minecraft mc = Minecraft.getInstance();
			RadioClientState radioState = Sector0ClientMod.radioClientState();
			int localEntityId = mc != null && mc.player != null ? mc.player.getId() : Sector0ClientMod.worldState().localPlayerEntityId();
			EwJammerEntry carried = radioState.carriedJammer(localEntityId).orElse(null);
			boolean active = carried != null && carried.active();
			int jamMode = carried != null ? carried.jamMode() : RadioClientState.JAM_MODE_UAV_ONLY;
			int ledArgb = ewJammerLedArgb(active, jamMode, false, nowMs);
			EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(EquipmentAssetRegistry.ID_EW_JAMMER_DOME).orElse(null);
			if (assets != null) {
				Map<String, Matrix4f> boneMats = resolveEquipmentBones(assets.geo(), assets.unitsPerMeter(), Map.of());
				submitEquipmentModel(poseStack, collector, assets, boneMats, packedLight, 0xFFFFFFFF, "led_status", ledArgb, null, 0);
			}
			poseStack.popPose();
			return;
		}

		if (EquipmentAssetRegistry.isSupportedEquipmentModelId(itemId)) {
			EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(itemId).orElse(null);
			if (assets != null) {
				Map<String, BoneMotion> motions = (EquipmentAssetRegistry.ID_FPV_CONTROLLER.equals(itemId)
					|| EquipmentAssetRegistry.ID_MAVIC_RC.equals(itemId))
					? buildControllerMotions(localStickLeftX, localStickLeftY, localStickRightX, localStickRightY)
					: Map.of();
				Map<String, Matrix4f> boneMats = resolveEquipmentBones(assets.geo(), assets.unitsPerMeter(), motions);
				submitGeoEquipmentModel(
					poseStack, collector, assets.geo(), assets.textureId(), assets.unitsPerMeter(),
					boneMats, Set.of(), packedLight, 0xFFFFFFFF, null, 0, "screen", 0xFFFFFFFF, true
				);
			}
			poseStack.popPose();
			return;
		}

		UavAssets uavAssets = Sector0ClientMod.uavAssetRegistry().tryGet(itemId).orElse(null);
		if (uavAssets != null) {
			Map<String, BoneMotion> motions = EquipmentAssetRegistry.ID_MAVIC_3T.equals(itemId)
				? UavWorldRenderer.computeMavicArmMotions(1.0f)
				: Map.of();
			Map<String, Matrix4f> boneMats = resolveEquipmentBones(uavAssets.geo(), uavAssets.unitsPerMeter(), motions);
			submitGeoEquipmentModel(
				poseStack, collector, uavAssets.geo(), uavAssets.textureId(), uavAssets.unitsPerMeter(),
				boneMats, Set.of(), packedLight, 0xFFFFFFFF, null, 0, null, 0, false
			);
		}
		poseStack.popPose();
	}

	private static void submitFirstPersonSingleHandItem(
		String itemId,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderer<?> avatarRenderer,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		HumanoidArm arm,
		float equipProgress,
		float swingProgress,
		long nowMs
	) {
		if (EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(itemId)) {
			submitFirstPersonTacticalRadioHand(
				poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight, arm, equipProgress, swingProgress, nowMs
			);
			return;
		}
		float sideSign = arm == HumanoidArm.RIGHT ? 1.0f : -1.0f;
		float swingSqrt = Mth.sqrt(swingProgress);
		float swingSin = Mth.sin(swingProgress * (float) Math.PI);
		float swingSqrtSin = Mth.sin(swingSqrt * (float) Math.PI);

		int localId = resolveLocalPlayerId();
		PeerUavVisualEntry localPeer = Sector0ClientMod.worldState().peerUavVisual(localId).orElse(null);
		GrenadeHandPose grenadePose = EquipmentAssetRegistry.isGrenadeItemId(itemId)
			? resolveEntityGrenadeHandPose(localId, true, localPeer, nowMs)
			: GrenadeHandPose.IDLE;
		float readyLift = grenadePose.spoonPopped() ? 0.06f : (grenadePose.pinPulled() ? 0.03f : 0.0f);

		submitSingleFirstPersonArm(
			poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight, arm,
			equipProgress, swingProgress, swingSin, swingSqrtSin, readyLift, grenadePose.pinPulled() ? 0.04f : 0.0f
		);

		if (EquipmentAssetRegistry.ID_UAV_BATTERY.equals(itemId)) {
			poseStack.pushPose();
			poseStack.translate(
				sideSign * 0.34f - sideSign * swingSqrtSin * 0.14f,
				-0.42f - equipProgress * 0.6f + swingSin * 0.10f,
				-0.62f - swingSqrtSin * 0.16f
			);
			poseStack.rotateDegrees(Axis.YP, sideSign * -28.0f);
			poseStack.rotateDegrees(Axis.XP, 18.0f);
			poseStack.scale(1.1f, 1.1f, 1.1f);
			submitBatteryPackMesh(poseStack, collector, packedLight);
			poseStack.popPose();
			return;
		}

		if (EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(itemId)) {
			EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(itemId).orElse(null);
			if (assets == null) {
				return;
			}
			Map<String, Matrix4f> boneMats = resolveEquipmentBones(assets.geo(), assets.unitsPerMeter(), Map.of());
			poseStack.pushPose();
			poseStack.translate(
				sideSign * 0.34f - sideSign * swingSqrtSin * 0.14f,
				-0.42f - equipProgress * 0.6f + swingSin * 0.10f,
				-0.62f - swingSqrtSin * 0.16f
			);
			poseStack.rotateDegrees(Axis.YP, sideSign * -22.0f + 160.0f);
			poseStack.rotateDegrees(Axis.XP, -14.0f);
			poseStack.scale(0.46f, 0.46f, 0.46f);
			submitEquipmentModel(poseStack, collector, assets, boneMats, packedLight, 0xFFFFFFFF, null, 0, null, 0);
			poseStack.popPose();
			return;
		}

		OrdnanceAssets ord = OrdnanceAssetRegistry.shared().tryGet(itemId).orElse(null);
		if (ord == null) {
			return;
		}
		if (EquipmentAssetRegistry.isGrenadeItemId(itemId)) {
			Map<String, BoneMotion> motions = buildGrenadeHandMotions(grenadePose.pinPullProgress01());
			Map<String, Matrix4f> boneMats = resolveEquipmentBones(ord.geo(), ord.meta().unitsPerMeter(), motions);
			Set<String> hidden = computeHiddenGrenadeHandBones(grenadePose.spoonPopped());
			poseStack.pushPose();
			poseStack.translate(
				sideSign * 0.34f - sideSign * (swingSqrtSin * 0.14f + (grenadePose.pinPulled() ? 0.05f : 0.0f)),
				-0.44f - equipProgress * 0.6f + swingSin * 0.10f + readyLift,
				-0.60f - swingSqrtSin * 0.16f
			);
			poseStack.rotateDegrees(Axis.YP, sideSign * -18.0f + 180.0f);
			poseStack.rotateDegrees(Axis.XP, grenadePose.spoonPopped() ? -12.0f : 8.0f);
			poseStack.rotateDegrees(Axis.ZP, sideSign * -6.0f);
			poseStack.scale(0.35f, 0.35f, 0.35f);
			submitGeoEquipmentModel(
				poseStack, collector, ord.geo(), ord.textureId(), ord.meta().unitsPerMeter(),
				boneMats, hidden, packedLight, 0xFFFFFFFF, null, 0, null, 0, false
			);
			poseStack.popPose();
			return;
		}

		Map<String, Matrix4f> boneMats = resolveEquipmentBones(ord.geo(), ord.meta().unitsPerMeter(), Map.of());
		boolean verticalDrop = EquipmentAssetRegistry.ID_VOG_17_DROP.equals(itemId)
			|| EquipmentAssetRegistry.ID_HEDP_DROP_MUN.equals(itemId);
		poseStack.pushPose();
		poseStack.translate(
			sideSign * 0.35f - sideSign * swingSqrtSin * 0.14f,
			-0.42f - equipProgress * 0.6f + swingSin * 0.10f,
			-0.64f - swingSqrtSin * 0.16f
		);
		if (verticalDrop) {
			poseStack.rotateDegrees(Axis.YP, sideSign * -18.0f + 180.0f);
			poseStack.rotateDegrees(Axis.XP, 10.0f);
			poseStack.scale(0.36f, 0.36f, 0.36f);
		} else {
			float s = EquipmentAssetRegistry.ID_FIBER_SPOOL_MODULE.equals(itemId) ? 0.66f : 0.56f;
			poseStack.rotateDegrees(Axis.YP, sideSign * 35.0f);
			poseStack.rotateDegrees(Axis.XP, 28.0f);
			poseStack.scale(s, s, s);
		}
		submitGeoEquipmentModel(
			poseStack, collector, ord.geo(), ord.textureId(), ord.meta().unitsPerMeter(),
			boneMats, Set.of(), packedLight, 0xFFFFFFFF, null, 0, null, 0, false
		);
		poseStack.popPose();
	}

	private static void submitTwoHandedForearms(
		String itemId,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderer<?> avatarRenderer,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight
	) {
		if (avatarState.isInvisible || avatarRenderer == null) {
			return;
		}
		TwoHandedGripAnchors grip = twoHandedGripAnchors(itemId);
		for (boolean rightSide : new boolean[] {false, true}) {
			float sideSign = rightSide ? 1.0f : -1.0f;
			float ax = rightSide ? grip.rightX() : grip.leftX();
			float ay = rightSide ? grip.rightY() : grip.leftY();
			float az = rightSide ? grip.rightZ() : grip.leftZ();
			float wristLocalX = rightSide ? -HAND_WRIST_LOCAL_X : HAND_WRIST_LOCAL_X;
			poseStack.pushPose();
			poseStack.translate(ax, ay, az);
			poseStack.rotateDegrees(Axis.YP, sideSign * TWO_HANDED_ARM_YAW_DEG);
			poseStack.rotateDegrees(Axis.XP, grip.armPitchDeg());
			poseStack.rotateDegrees(Axis.ZP, sideSign * grip.armRollDeg());
			poseStack.scale(TWO_HANDED_ARM_SCALE, TWO_HANDED_ARM_SCALE, TWO_HANDED_ARM_SCALE);
			poseStack.translate(-wristLocalX, -HAND_WRIST_LOCAL_Y, 0.0f);
			if (rightSide) {
				avatarRenderer.renderRightHand(poseStack, collector, packedLight, skinTex, avatarState.showRightSleeve);
			} else {
				avatarRenderer.renderLeftHand(poseStack, collector, packedLight, skinTex, avatarState.showLeftSleeve);
			}
			poseStack.popPose();
		}
	}

	private static void submitSingleFirstPersonArm(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderer<?> avatarRenderer,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		HumanoidArm arm,
		float equipProgress,
		float swingProgress,
		float swingSin,
		float swingSqrtSin,
		float extraLiftY,
		float extraInwardX
	) {
		if (avatarState.isInvisible || avatarRenderer == null) {
			return;
		}
		float sideSign = arm == HumanoidArm.RIGHT ? 1.0f : -1.0f;
		float swingSqrt = Mth.sqrt(swingProgress);
		float f3 = -0.3f * swingSqrtSin;
		float f4 = 0.4f * Mth.sin(swingSqrt * (float) (Math.PI * 2.0));
		float f5 = -0.4f * swingSin;
		float f6 = Mth.sin(swingProgress * swingProgress * (float) Math.PI);
		poseStack.pushPose();
		poseStack.translate(
			sideSign * (f3 + 0.50f - extraInwardX),
			f4 - 0.56f + equipProgress * -0.6f + extraLiftY,
			f5 - 0.72f
		);
		poseStack.rotateDegrees(Axis.YP, sideSign * 45.0f);
		poseStack.rotateDegrees(Axis.YP, sideSign * swingSqrtSin * 70.0f);
		poseStack.rotateDegrees(Axis.ZP, sideSign * f6 * -20.0f);
		poseStack.translate(sideSign * -1.0f, 3.6f, 3.5f);
		poseStack.rotateDegrees(Axis.ZP, sideSign * 120.0f);
		poseStack.rotateDegrees(Axis.XP, 200.0f);
		poseStack.rotateDegrees(Axis.YP, sideSign * -135.0f);
		poseStack.translate(sideSign * 5.6f, 0.0f, 0.0f);
		if (arm == HumanoidArm.RIGHT) {
			avatarRenderer.renderRightHand(poseStack, collector, packedLight, skinTex, avatarState.showRightSleeve);
		} else {
			avatarRenderer.renderLeftHand(poseStack, collector, packedLight, skinTex, avatarState.showLeftSleeve);
		}
		poseStack.popPose();
	}

	private static void submitFirstPersonTacticalRadioHand(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderer<?> avatarRenderer,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		HumanoidArm arm,
		float equipProgress,
		float swingProgress,
		long nowMs
	) {
		float sideSign = arm == HumanoidArm.RIGHT ? 1.0f : -1.0f;
		RadioClientState radioState = Sector0ClientMod.radioClientState();
		boolean tx = radioState.handheldTx();
		boolean rx = radioState.isHandheldReceiving(nowMs);
		RadioSpectrumSnapshot snap = radioState.spectrumSnapshot(RadioClientState.DEVICE_HANDHELD).orElse(null);
		boolean jammed = radioState.handheldPower() && snap != null && snap.jammer01() > 0.35f;
		int ledArgb = tacticalRadioLedArgb(radioState.handheldPower(), tx, rx, jammed, nowMs);

		float txLift = tx ? 0.045f : 0.0f;
		float swingSqrt = Mth.sqrt(swingProgress);
		float swingSin = Mth.sin(swingProgress * (float) Math.PI);
		float swingSqrtSin = Mth.sin(swingSqrt * (float) Math.PI);

		submitSingleFirstPersonArm(
			poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight, arm,
			equipProgress, swingProgress, swingSin, swingSqrtSin, txLift, tx ? 0.08f : 0.0f
		);

		EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(EquipmentAssetRegistry.ID_TACTICAL_RADIO).orElse(null);
		if (assets == null) {
			return;
		}
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(
			assets.geo(), assets.unitsPerMeter(), buildLocalTacticalRadioMotions(radioState, nowMs)
		);

		poseStack.pushPose();
		poseStack.translate(
			sideSign * 0.34f - sideSign * (swingSqrtSin * 0.14f + (tx ? 0.06f : 0.0f)),
			-0.46f - equipProgress * 0.6f + swingSin * 0.10f + txLift,
			-0.64f - swingSqrtSin * 0.18f
		);
		poseStack.rotateDegrees(Axis.YP, sideSign * -18.0f + 180.0f);
		poseStack.rotateDegrees(Axis.XP, 10.0f + (tx ? -6.0f : 0.0f));
		poseStack.rotateDegrees(Axis.ZP, sideSign * -8.0f);
		poseStack.scale(0.82f, 0.82f, 0.82f);

		int screenTint = radioState.handheldPower() ? 0xFFA2C48A : 0xFF343B34;
		submitEquipmentModel(poseStack, collector, assets, boneMats, packedLight, 0xFFFFFFFF, "led_status", ledArgb, "screen_glass", screenTint);
		poseStack.popPose();
	}

	/**
	 * Submits 3rd-person head-mounted {@code fpv_goggles} and carried Sector-0 equipment/UAVs/grenades.
	 */
	public static void submitThirdPersonPlayerEquipment(
		PlayerModel model,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		AvatarRenderState state,
		RadioClientState radioState,
		long nowMs
	) {
		submitThirdPersonPlayerEquipment(
			model, poseStack, collector, packedLight, state, radioState, Sector0ClientMod.worldState(), nowMs
		);
	}

	public static void submitThirdPersonPlayerEquipment(
		PlayerModel model,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		AvatarRenderState state,
		RadioClientState radioState,
		ClientWorldState worldState,
		long nowMs
	) {
		if (model == null || state == null || state.isInvisible) {
			return;
		}
		// Render persistent 3D body dressings (plaster, bandage wrap, tourniquet, splint, tamponade) on limbs/torso.
		submitThirdPersonBodyDressings(model, poseStack, collector, packedLight, state);

		int localId = resolveLocalPlayerId();
		boolean isLocal = state.id == localId;
		PeerUavVisualEntry peerUav = worldState != null ? worldState.peerUavVisual(state.id).orElse(null) : null;

		String headId = EquipmentAssetRegistry.resolveHeldItemId(state.headEquipment).orElse(null);
		boolean gogglesLowered = isLocal
			? (isLocalFpvGogglesLowered() || (peerUav != null && peerUav.gogglesDown()))
			: (peerUav != null && peerUav.gogglesDown());
		boolean gogglesVisible = EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(headId)
			|| (peerUav != null && (peerUav.gogglesWorn() || peerUav.gogglesDown()))
			|| gogglesLowered;
		if (gogglesVisible) {
			submitThirdPersonHeadGoggles(model, poseStack, collector, packedLight, state.id, gogglesLowered);
		}

		String rawRightId = EquipmentAssetRegistry.resolveHeldItemId(state.rightHandItemStack).orElse(null);
		String rawLeftId = EquipmentAssetRegistry.resolveHeldItemId(state.leftHandItemStack).orElse(null);
		if (WeaponWorldRenderer.submitThirdPersonWeapon(model, poseStack, collector, packedLight, state, nowMs)) {
			boolean rOther = EquipmentAssetRegistry.isSector0ItemId(rawRightId)
				|| MedicalAssetRegistry.isMedicalOrProvision(rawRightId);
			boolean lOther = EquipmentAssetRegistry.isSector0ItemId(rawLeftId)
				|| MedicalAssetRegistry.isMedicalOrProvision(rawLeftId);
			if (!rOther && !lOther) {
				return;
			}
		}
		String rightId = EquipmentAssetRegistry.isSector0ItemId(rawRightId) ? rawRightId : null;
		String leftId = EquipmentAssetRegistry.isSector0ItemId(rawLeftId) ? rawLeftId : null;
		PeerRadioVisual peerRadio = radioState != null ? radioState.peerVisual(state.id).orElse(null) : null;

		if (rightId == null && leftId == null) {
			if (peerUav != null && EquipmentAssetRegistry.isSector0ItemId(peerUav.heldItemId())) {
				if (state.mainArm == HumanoidArm.RIGHT) {
					rightId = peerUav.heldItemId();
				} else {
					leftId = peerUav.heldItemId();
				}
			} else if (peerRadio != null && peerRadio.radioHeld()) {
				if (state.mainArm == HumanoidArm.RIGHT) {
					rightId = EquipmentAssetRegistry.ID_TACTICAL_RADIO;
				} else {
					leftId = EquipmentAssetRegistry.ID_TACTICAL_RADIO;
				}
			}
		}

		String twoHandedId = resolveDominantTwoHandedItem(rightId, leftId, state.mainArm == HumanoidArm.RIGHT);
		if (EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(twoHandedId)
			|| (twoHandedId == null && peerRadio != null && peerRadio.jammerHeld())) {
			submitThirdPersonJammer(model, poseStack, collector, packedLight, state.id, radioState, nowMs);
			return;
		}
		if (twoHandedId != null) {
			submitThirdPersonTwoHandedItem(
				twoHandedId, model, poseStack, collector, packedLight, isLocal, peerUav
			);
			return;
		}

		PeerMedicalVisualSync peerMed = worldState != null
			? worldState.peerMedicalVisual(state.id).orElse(null)
			: Sector0ClientMod.worldState().peerMedicalVisual(state.id).orElse(null);
		int peerAnim = peerMed != null ? peerMed.animKind() : MedicalClientState.ANIM_NONE;
		boolean renderedRightMed = rightId == null && MedicalAssetRegistry.isMedicalOrProvision(rawRightId);
		boolean renderedLeftMed = leftId == null && MedicalAssetRegistry.isMedicalOrProvision(rawLeftId);
		if (renderedRightMed) {
			submitThirdPersonMedicalItem(model, poseStack, collector, packedLight, state, HumanoidArm.RIGHT, rawRightId, peerAnim, nowMs);
		}
		if (renderedLeftMed) {
			submitThirdPersonMedicalItem(model, poseStack, collector, packedLight, state, HumanoidArm.LEFT, rawLeftId, peerAnim, nowMs);
		}
		if (!renderedRightMed && !renderedLeftMed && rightId == null && leftId == null
			&& peerAnim != MedicalClientState.ANIM_NONE
			&& MedicalAssetRegistry.isMedicalOrProvision(peerMed.heldItemId())) {
			submitThirdPersonMedicalItem(model, poseStack, collector, packedLight, state, state.mainArm, peerMed.heldItemId(), peerAnim, nowMs);
		}

		if (rightId != null) {
			submitThirdPersonSingleHandItem(
				rightId, HumanoidArm.RIGHT, model, poseStack, collector, packedLight, state,
				radioState, peerRadio, peerUav, isLocal, nowMs
			);
		}
		if (leftId != null) {
			submitThirdPersonSingleHandItem(
				leftId, HumanoidArm.LEFT, model, poseStack, collector, packedLight, state,
				radioState, peerRadio, peerUav, isLocal, nowMs
			);
		}
	}

	private static void submitThirdPersonHeadGoggles(
		PlayerModel model,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		int entityId,
		boolean gogglesLowered
	) {
		EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(EquipmentAssetRegistry.ID_FPV_GOGGLES).orElse(null);
		if (assets == null) {
			return;
		}
		Float smoothPitch = GOGGLES_SMOOTH_PITCH_DEG.get(entityId);
		float pitchDeg = smoothPitch != null ? smoothPitch : computeFpvGogglesVisorPitchDeg(gogglesLowered);
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(
			assets.geo(), assets.unitsPerMeter(), buildFpvGogglesMotions(pitchDeg)
		);

		poseStack.pushPose();
		model.root().translateAndRotate(poseStack);
		model.head.translateAndRotate(poseStack);
		poseStack.translate(0.0f, -0.11f, -0.02f);
		poseStack.rotateDegrees(Axis.ZP, 180.0f);
		poseStack.scale(1.10f, 1.08f, 1.38f);
		submitEquipmentModel(poseStack, collector, assets, boneMats, packedLight, 0xFFFFFFFF, null, 0, null, 0);
		poseStack.popPose();
	}

	private static void submitThirdPersonJammer(
		PlayerModel model,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		int entityId,
		RadioClientState radioState,
		long nowMs
	) {
		EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(EquipmentAssetRegistry.ID_EW_JAMMER_DOME).orElse(null);
		if (assets == null) {
			return;
		}
		EwJammerEntry carried = radioState != null ? radioState.carriedJammer(entityId).orElse(null) : null;
		int ledArgb = ewJammerLedArgb(
			carried != null && carried.active(),
			carried != null ? carried.jamMode() : RadioClientState.JAM_MODE_UAV_ONLY,
			false,
			nowMs
		);
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(assets.geo(), assets.unitsPerMeter(), Map.of());

		poseStack.pushPose();
		model.root().translateAndRotate(poseStack);
		model.body.translateAndRotate(poseStack);
		poseStack.translate(0.0f, 0.42f, -0.34f);
		poseStack.rotateDegrees(Axis.XP, 180.0f);
		poseStack.scale(0.84f, 0.84f, 0.84f);
		submitEquipmentModel(poseStack, collector, assets, boneMats, packedLight, 0xFFFFFFFF, "led_status", ledArgb, null, 0);
		poseStack.popPose();
	}

	private static void submitThirdPersonTwoHandedItem(
		String itemId,
		PlayerModel model,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		boolean isLocal,
		PeerUavVisualEntry peerUav
	) {
		poseStack.pushPose();
		model.root().translateAndRotate(poseStack);
		model.body.translateAndRotate(poseStack);

		if (EquipmentAssetRegistry.isSupportedEquipmentModelId(itemId)) {
			EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(itemId).orElse(null);
			if (assets != null) {
				Map<String, BoneMotion> motions = Map.of();
				if (EquipmentAssetRegistry.ID_FPV_CONTROLLER.equals(itemId) || EquipmentAssetRegistry.ID_MAVIC_RC.equals(itemId)) {
					float slx = isLocal ? localStickLeftX : (peerUav != null ? peerUav.stickLeftX() : 0.0f);
					float sly = isLocal ? localStickLeftY : (peerUav != null ? peerUav.stickLeftY() : 0.0f);
					float srx = isLocal ? localStickRightX : (peerUav != null ? peerUav.stickRightX() : 0.0f);
					float sry = isLocal ? localStickRightY : (peerUav != null ? peerUav.stickRightY() : 0.0f);
					motions = buildControllerMotions(slx, sly, srx, sry);
				}
				Map<String, Matrix4f> boneMats = resolveEquipmentBones(assets.geo(), assets.unitsPerMeter(), motions);
				poseStack.translate(0.0f, 0.36f, -0.34f);
				poseStack.rotateDegrees(Axis.XP, 152.0f);
				poseStack.scale(0.64f, 0.64f, 0.64f);
				submitGeoEquipmentModel(
					poseStack, collector, assets.geo(), assets.textureId(), assets.unitsPerMeter(),
					boneMats, Set.of(), packedLight, 0xFFFFFFFF, null, 0, "screen", 0xFFFFFFFF, true
				);
			}
			poseStack.popPose();
			return;
		}

		UavAssets uavAssets = Sector0ClientMod.uavAssetRegistry().tryGet(itemId).orElse(null);
		if (uavAssets != null) {
			Map<String, BoneMotion> motions = EquipmentAssetRegistry.ID_MAVIC_3T.equals(itemId)
				? UavWorldRenderer.computeMavicArmMotions(1.0f)
				: Map.of();
			Map<String, Matrix4f> boneMats = resolveEquipmentBones(uavAssets.geo(), uavAssets.unitsPerMeter(), motions);
			float scale = switch (itemId) {
				case EquipmentAssetRegistry.ID_SHAHED_LAUNCHER_RAIL -> 0.24f;
				case EquipmentAssetRegistry.ID_LANCET_3_CATAPULT -> 0.36f;
				case EquipmentAssetRegistry.ID_RQ20_PUMA -> 0.42f;
				case EquipmentAssetRegistry.ID_SHAHED_136 -> 0.28f;
				case EquipmentAssetRegistry.ID_LANCET_3 -> 0.42f;
				case EquipmentAssetRegistry.ID_FPV_QUAD_10 -> 0.50f;
				case EquipmentAssetRegistry.ID_MAVIC_3T -> 0.56f;
				default -> 0.42f;
			};
			poseStack.translate(0.0f, 0.42f, -0.36f);
			poseStack.rotateDegrees(Axis.XP, 180.0f);
			poseStack.scale(scale, scale, scale);
			submitGeoEquipmentModel(
				poseStack, collector, uavAssets.geo(), uavAssets.textureId(), uavAssets.unitsPerMeter(),
				boneMats, Set.of(), packedLight, 0xFFFFFFFF, null, 0, null, 0, false
			);
		}
		poseStack.popPose();
	}

	private static void submitThirdPersonSingleHandItem(
		String itemId,
		HumanoidArm arm,
		PlayerModel model,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		AvatarRenderState state,
		RadioClientState radioState,
		PeerRadioVisual peerRadio,
		PeerUavVisualEntry peerUav,
		boolean isLocal,
		long nowMs
	) {
		if (EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(itemId)) {
			EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(EquipmentAssetRegistry.ID_TACTICAL_RADIO).orElse(null);
			if (assets == null) {
				return;
			}
			boolean powerOn = isLocal
				? (radioState != null && radioState.handheldPower())
				: (peerRadio != null && peerRadio.radioPower());
			boolean tx = isLocal
				? (radioState != null && radioState.handheldTx())
				: (peerRadio != null && peerRadio.txActive());
			int ledArgb = tacticalRadioLedArgb(powerOn, tx, false, false, nowMs);
			Map<String, BoneMotion> motions = isLocal && radioState != null
				? buildLocalTacticalRadioMotions(radioState, nowMs)
				: Map.of("btn_ptt_side", new BoneMotion(tx ? -0.30f : 0.0f, 0, 0, 0, 0, 0));
			Map<String, Matrix4f> boneMats = resolveEquipmentBones(assets.geo(), assets.unitsPerMeter(), motions);

			poseStack.pushPose();
			model.translateToHand(state, arm, poseStack);
			poseStack.rotateDegrees(Axis.XP, -92.0f);
			poseStack.rotateDegrees(Axis.YP, 180.0f);
			poseStack.translate((arm == HumanoidArm.LEFT ? -1.0f : 1.0f) / 16.0f, -0.05f, -0.60f);
			poseStack.scale(0.85f, 0.85f, 0.85f);
			submitEquipmentModel(poseStack, collector, assets, boneMats, packedLight, 0xFFFFFFFF, "led_status", ledArgb, null, 0);
			poseStack.popPose();
			return;
		}

		poseStack.pushPose();
		model.translateToHand(state, arm, poseStack);
		poseStack.rotateDegrees(Axis.XP, -90.0f);
		poseStack.rotateDegrees(Axis.YP, 180.0f);
		poseStack.translate((arm == HumanoidArm.LEFT ? -1.0f : 1.0f) / 16.0f, 0.02f, -0.58f);

		if (EquipmentAssetRegistry.ID_UAV_BATTERY.equals(itemId)) {
			poseStack.scale(0.95f, 0.95f, 0.95f);
			submitBatteryPackMesh(poseStack, collector, packedLight);
			poseStack.popPose();
			return;
		}
		if (EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(itemId)) {
			EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(itemId).orElse(null);
			if (assets != null) {
				Map<String, Matrix4f> boneMats = resolveEquipmentBones(assets.geo(), assets.unitsPerMeter(), Map.of());
				poseStack.scale(0.45f, 0.45f, 0.45f);
				submitEquipmentModel(poseStack, collector, assets, boneMats, packedLight, 0xFFFFFFFF, null, 0, null, 0);
			}
			poseStack.popPose();
			return;
		}

		OrdnanceAssets ord = OrdnanceAssetRegistry.shared().tryGet(itemId).orElse(null);
		if (ord != null) {
			if (EquipmentAssetRegistry.isGrenadeItemId(itemId)) {
				GrenadeHandPose gPose = resolveEntityGrenadeHandPose(state.id, isLocal, peerUav, nowMs);
				Map<String, BoneMotion> motions = buildGrenadeHandMotions(gPose.pinPullProgress01());
				Map<String, Matrix4f> boneMats = resolveEquipmentBones(ord.geo(), ord.meta().unitsPerMeter(), motions);
				Set<String> hidden = computeHiddenGrenadeHandBones(gPose.spoonPopped());
				poseStack.scale(0.32f, 0.32f, 0.32f);
				submitGeoEquipmentModel(
					poseStack, collector, ord.geo(), ord.textureId(), ord.meta().unitsPerMeter(),
					boneMats, hidden, packedLight, 0xFFFFFFFF, null, 0, null, 0, false
				);
			} else {
				Map<String, Matrix4f> boneMats = resolveEquipmentBones(ord.geo(), ord.meta().unitsPerMeter(), Map.of());
				float s = (EquipmentAssetRegistry.ID_VOG_17_DROP.equals(itemId) || EquipmentAssetRegistry.ID_HEDP_DROP_MUN.equals(itemId))
					? 0.34f
					: 0.62f;
				poseStack.scale(s, s, s);
				submitGeoEquipmentModel(
					poseStack, collector, ord.geo(), ord.textureId(), ord.meta().unitsPerMeter(),
					boneMats, Set.of(), packedLight, 0xFFFFFFFF, null, 0, null, 0, false
				);
			}
		}
		poseStack.popPose();
	}

	private static void submitFirstPersonMedicalHand(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderer<?> avatarRenderer,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		HumanoidArm arm,
		String itemId,
		float equipProgress,
		float swingProgress,
		long nowMs
	) {
		MedicalModelAssets med = Sector0ClientMod.medicalAssetRegistry().tryGetByItemId(itemId).orElse(null);
		if (med == null) {
			return;
		}
		var useAnim = Sector0ClientMod.medicalUseAnimController();
		boolean activeUse = useAnim.isActive() && itemId.equals(useAnim.itemId());
		ProvisionLoopController prov = Sector0ClientMod.provisionLoopController();
		boolean activeProv = !activeUse && prov.isActive() && itemId.equals(prov.itemId());
		boolean isDrink = MedicalAssetRegistry.ID_WATER_BOTTLE.equals(itemId)
			|| MedicalAssetRegistry.ID_CANTEEN_WATER.equals(itemId)
			|| MedicalAssetRegistry.ID_ENERGY_DRINK.equals(itemId);

		FirstPersonHandOffset off;
		String clipName;
		float animTime;
		if (activeUse) {
			off = MedicalPoseAnimator.computeFirstPersonUseOffset(useAnim.kind(), useAnim.progress01());
			clipName = useAnim.activeClipName();
			animTime = useAnim.elapsedS();
		} else if (activeProv) {
			off = MedicalPoseAnimator.computeFirstPersonProvisionOffset(prov.phase(), prov.phaseTimeS(), isDrink);
			clipName = prov.activeClipName();
			animTime = prov.phaseTimeS();
		} else {
			off = FirstPersonHandOffset.ZERO;
			clipName = "idle";
			animTime = (nowMs & 0xFFFFFL) * 0.001f;
		}

		if (med.animations().findClip(clipName).isEmpty()) {
			clipName = "idle";
		}
		Map<String, BoneMotion> motions = med.animations().sampleAll(clipName, animTime);
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(med.geo(), med.unitsPerMeter(), motions);

		float sideSign = arm == HumanoidArm.RIGHT ? 1.0f : -1.0f;
		float swingSqrt = Mth.sqrt(swingProgress);
		float swingSin = Mth.sin(swingProgress * (float) Math.PI);
		float swingSqrtSin = Mth.sin(swingSqrt * (float) Math.PI);

		// Render properly oriented vanilla 1P arm beneath held medical item (fixes giant beige block!).
		submitSingleFirstPersonArm(
			poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight, arm,
			equipProgress, swingProgress, swingSin, swingSqrtSin,
			off.dy() * 0.65f, -off.dx() * 0.55f
		);

		// During syringe injection, raise the opposite forearm into view so the 3D syringe visibly injects into it!
		if (activeUse && useAnim.kind() == MedicalPoseAnimator.FirstPersonUseAnimController.Kind.SYRINGE_INJECT) {
			float p = useAnim.progress01();
			float env = p < 0.25f ? (p / 0.25f) : (p > 0.80f ? (1.0f - (p - 0.80f) / 0.20f) : 1.0f);
			float smooth = env * env * (3.0f - 2.0f * env);
			submitSingleFirstPersonArm(
				poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight, arm.getOpposite(),
				0.0f, 0.0f, 0.0f, 0.0f,
				0.18f * smooth, 0.24f * smooth
			);
		}

		// Center & normalize item scale so syringes, blisters, plasters, bandages, and kits sit prominently in 1P hand.
		float scale = switch (itemId) {
			case MedicalAssetRegistry.ID_ADRENALINE_SYRINGE, MedicalAssetRegistry.ID_MORPHINE_SYRINGE -> 1.18f;
			case MedicalAssetRegistry.ID_FIELD_PLASTER, MedicalAssetRegistry.ID_ANALGIN_BLISTER,
				MedicalAssetRegistry.ID_CHARCOAL_BLISTER -> 1.15f;
			case MedicalAssetRegistry.ID_ASEPTIC_BANDAGE, MedicalAssetRegistry.ID_TOURNIQUET_CAT -> 1.05f;
			case MedicalAssetRegistry.ID_IFAK_MEDKIT, MedicalAssetRegistry.ID_CMS_KIT -> 0.80f;
			case MedicalAssetRegistry.ID_ALU_SPLINT -> 0.78f;
			default -> 0.92f;
		};
		float extraPitchDeg = switch (itemId) {
			case MedicalAssetRegistry.ID_FIELD_PLASTER, MedicalAssetRegistry.ID_ANALGIN_BLISTER,
				MedicalAssetRegistry.ID_CHARCOAL_BLISTER -> -34.0f;
			case MedicalAssetRegistry.ID_ADRENALINE_SYRINGE, MedicalAssetRegistry.ID_MORPHINE_SYRINGE -> -18.0f;
			default -> -8.0f;
		};
		float idleBreatheY = (float) Math.sin(((nowMs & 0xFFFFFL) * 0.001) * 1.9) * 0.006f;

		poseStack.pushPose();
		poseStack.translate(
			sideSign * (0.31f + off.dx() - swingSqrtSin * 0.10f),
			-0.31f - equipProgress * 0.55f + swingSin * 0.08f + idleBreatheY + off.dy(),
			-0.52f - swingSqrtSin * 0.14f + off.dz()
		);
		poseStack.rotateDegrees(Axis.YP, sideSign * -24.0f + 180.0f + sideSign * off.yawDeg());
		poseStack.rotateDegrees(Axis.XP, extraPitchDeg + off.pitchDeg());
		poseStack.rotateDegrees(Axis.ZP, sideSign * -10.0f + sideSign * off.rollDeg());
		poseStack.scale(scale, scale, scale);
		submitMedicalGeoModel(poseStack, collector, med, boneMats, packedLight);
		poseStack.popPose();
	}

	private static void submitThirdPersonMedicalItem(
		PlayerModel model,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		AvatarRenderState state,
		HumanoidArm arm,
		String itemId,
		int peerAnimKind,
		long nowMs
	) {
		MedicalModelAssets med = Sector0ClientMod.medicalAssetRegistry().tryGetByItemId(itemId).orElse(null);
		if (med == null) {
			return;
		}
		float animTime = (nowMs & 0xFFFFFL) * 0.001f;
		String clip = pickMedicalClip(med, itemId, peerAnimKind);
		Map<String, BoneMotion> motions = med.animations().sampleAll(clip, animTime);
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(med.geo(), med.unitsPerMeter(), motions);
		poseStack.pushPose();
		model.translateToHand(state, arm, poseStack);
		poseStack.rotateDegrees(Axis.XP, -90.0f);
		poseStack.rotateDegrees(Axis.YP, 180.0f);
		poseStack.translate((arm == HumanoidArm.LEFT ? -1.0f : 1.0f) / 16.0f, -0.04f, -0.58f);
		poseStack.scale(0.85f, 0.85f, 0.85f);
		submitMedicalGeoModel(poseStack, collector, med, boneMats, packedLight);
		poseStack.popPose();
	}

	private static String pickMedicalClip(MedicalModelAssets med, String itemId, int peerAnimKind) {
		if (peerAnimKind == MedicalClientState.ANIM_NONE) {
			return "idle";
		}
		String preferred = switch (peerAnimKind) {
			case MedicalClientState.ANIM_SELF_INJECT -> "uncap_inject";
			case MedicalClientState.ANIM_SELF_EAT_DRINK ->
				(MedicalAssetRegistry.ID_CANTEEN_WATER.equals(itemId) || MedicalAssetRegistry.ID_ENERGY_DRINK.equals(itemId))
					? "drink"
					: "eat";
			case MedicalClientState.ANIM_SELF_PILLS -> "pop";
			default -> "use";
		};
		return med.animations().findClip(preferred).isPresent() ? preferred : "idle";
	}

	private static void submitThirdPersonBodyDressings(
		PlayerModel model,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		AvatarRenderState state
	) {
		int[] masks = resolveZoneDressingMasks(state.id);
		if (masks == null) {
			return;
		}
		MedicalAssetRegistry reg = Sector0ClientMod.medicalAssetRegistry();
		for (BodyZone zone : BodyZone.values()) {
			int mask = masks[zone.wireTag()];
			if (mask == 0) {
				continue;
			}
			submitLimbDressingBit(model, poseStack, collector, packedLight, reg, zone, mask, MedicalClientState.DRESS_PLASTER, MedicalAssetRegistry.OVERLAY_PLASTER);
			submitLimbDressingBit(model, poseStack, collector, packedLight, reg, zone, mask, MedicalClientState.DRESS_BANDAGE, MedicalAssetRegistry.OVERLAY_BANDAGE);
			submitLimbDressingBit(model, poseStack, collector, packedLight, reg, zone, mask, MedicalClientState.DRESS_TOURNIQUET, MedicalAssetRegistry.OVERLAY_TOURNIQUET);
			submitLimbDressingBit(model, poseStack, collector, packedLight, reg, zone, mask, MedicalClientState.DRESS_SPLINT, MedicalAssetRegistry.OVERLAY_SPLINT);
			submitLimbDressingBit(model, poseStack, collector, packedLight, reg, zone, mask, MedicalClientState.DRESS_TAMPONADE, MedicalAssetRegistry.OVERLAY_TAMPONADE);
		}
	}

	private static void submitLimbDressingBit(
		PlayerModel model,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		MedicalAssetRegistry reg,
		BodyZone zone,
		int mask,
		int bit,
		String overlayId
	) {
		if ((mask & bit) == 0) {
			return;
		}
		MedicalModelAssets ov;
		try {
			ov = reg.getOverlay(overlayId);
		} catch (RuntimeException ex) {
			return;
		}
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(ov.geo(), ov.unitsPerMeter(), Map.of());
		poseStack.pushPose();
		model.root().translateAndRotate(poseStack);
		switch (zone) {
			case HEAD -> {
				model.head.translateAndRotate(poseStack);
				poseStack.translate(0.0f, -0.25f, 0.0f);
			}
			case THORAX -> {
				model.body.translateAndRotate(poseStack);
				poseStack.translate(0.0f, 0.22f, 0.0f);
			}
			case STOMACH -> {
				model.body.translateAndRotate(poseStack);
				poseStack.translate(0.0f, 0.54f, 0.0f);
			}
			case LEFT_ARM -> {
				model.leftArm.translateAndRotate(poseStack);
				poseStack.translate(0.06f, 0.34f, 0.0f);
			}
			case RIGHT_ARM -> {
				model.rightArm.translateAndRotate(poseStack);
				poseStack.translate(-0.06f, 0.34f, 0.0f);
			}
			case LEFT_LEG -> {
				model.leftLeg.translateAndRotate(poseStack);
				poseStack.translate(0.0f, 0.34f, 0.0f);
			}
			case RIGHT_LEG -> {
				model.rightLeg.translateAndRotate(poseStack);
				poseStack.translate(0.0f, 0.34f, 0.0f);
			}
		}
		poseStack.rotateDegrees(Axis.XP, 180.0f);
		submitMedicalGeoModel(poseStack, collector, ov, boneMats, packedLight);
		poseStack.popPose();
	}

	private static int[] resolveZoneDressingMasks(int entityId) {
		var ws = Sector0ClientMod.worldState();
		if (entityId == ws.localPlayerEntityId()) {
			MedicalDetailedState det = ws.localDetailedMedical().orElse(null);
			if (det != null) {
				int[] masks = new int[7];
				boolean any = false;
				for (DetailedZoneEntry z : det.zones()) {
					masks[z.zone().wireTag()] = z.dressingsMask();
					if (z.dressingsMask() != 0) {
						any = true;
					}
				}
				return any ? masks : null;
			}
		}
		PeerMedicalVisualSync peer = ws.peerMedicalVisual(entityId).orElse(null);
		if (peer != null) {
			int[] arr = peer.zoneDressings();
			for (int m : arr) {
				if (m != 0) {
					return arr;
				}
			}
		}
		return null;
	}

	private static void submitMedicalGeoModel(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		MedicalModelAssets assets,
		Map<String, Matrix4f> boneMats,
		int packedLight
	) {
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(assets.textureId()),
			(pose, vc) -> {
				Matrix4f worldMat = new Matrix4f();
				Matrix3f normMat = new Matrix3f();
				Vector3f pos = new Vector3f();
				Vector3f norm = new Vector3f();
				for (GeoBone bone : assets.geo().bones()) {
					Matrix4f bm = boneMats.get(bone.name());
					if (bm == null || bone.quads().isEmpty()) {
						continue;
					}
					worldMat.set(pose.pose()).mul(bm);
					normMat.set(pose.normal()).mul(new Matrix3f(bm));
					Sector0WorldRenderer.emitQuads(vc, bone.quads(), worldMat, normMat, packedLight, 0xFFFFFFFF, pos, norm);
				}
			}
		);
	}

	/**
	 * Renders all deployed ground &amp; vehicle-mounted {@code ew_jammer_dome} entities, triggers destruction
	 * sparks, renders client-side grenade spoon debris, and draws translucent green placement silhouettes
	 * for {@code ew_jammer_dome} (vehicle) and UAV launchers ({@code shahed_launcher_rail}, {@code lancet_3_catapult}) on ground blocks.
	 */
	public static void renderWorldEws(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		OrderedSubmitNodeCollector translucentOrder,
		ClientWorldState worldState,
		VehicleAssetRegistry vehicleAssets,
		Vec3 cam,
		long frameNs,
		boolean flirActive,
		ClientLevel level
	) {
		renderWorldEws(poseStack, collector, translucentOrder, worldState, vehicleAssets, cam, frameNs, flirActive, level, 1.0f);
	}

	public static void renderWorldEws(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		OrderedSubmitNodeCollector translucentOrder,
		ClientWorldState worldState,
		VehicleAssetRegistry vehicleAssets,
		Vec3 cam,
		long frameNs,
		boolean flirActive,
		ClientLevel level,
		float partialTick
	) {
		renderSpoonDebris(collector, poseStack, cam, partialTick, flirActive, level);

		RadioClientState radioState = Sector0ClientMod.radioClientState();
		long nowMs = System.currentTimeMillis();
		List<EwJammerEntry> jammers = radioState.jammers();

		if (!jammers.isEmpty()) {
			EquipmentAssets jammerAssets = Sector0ClientMod.equipmentAssetRegistry().tryGet(EquipmentAssetRegistry.ID_EW_JAMMER_DOME).orElse(null);
			Map<String, Matrix4f> jammerBones = jammerAssets != null
				? resolveEquipmentBones(jammerAssets.geo(), jammerAssets.unitsPerMeter(), Map.of())
				: Map.of();
			Set<Integer> liveDestroyedIds = new HashSet<>();

			for (EwJammerEntry rawEntry : jammers) {
				if (rawEntry == null || rawEntry.placementMode() == RadioClientState.PLACEMENT_CARRIED) {
					continue;
				}
				EwJammerEntry entry = RadioInteractionResolver.resolveInterpolatedJammerEntry(
					rawEntry, worldState, vehicleAssets, frameNs
				);
				if (entry.justDestroyed()) {
					liveDestroyedIds.add(entry.jammerId());
					if (SEEN_DESTROYED_SPARK_IDS.add(entry.jammerId())) {
						spawnEwDestructionSparks(entry.pos());
					}
					continue;
				}
				if (jammerAssets == null || jammerBones.isEmpty() || entry.hpRatio() <= 0.0f) {
					continue;
				}
				double[] bp = entry.pos();
				float[] bn = entry.attachLocalNormal();
				Quaternionf orient = orientationFromNormalAndYaw(bn[0], bn[1], bn[2], entry.yawRad());
				int light = flirActive
					? LightCoordsUtil.FULL_BRIGHT
					: sampleBlockLight(level, bp[0], bp[1] + 0.25, bp[2]);
				int bodyTint = flirActive && entry.active() ? 0xFFEAEAEA : 0xFFFFFFFF;
				int ledArgb = ewJammerLedArgb(entry.active(), entry.jamMode(), false, nowMs);

				poseStack.pushPose();
				poseStack.translate(bp[0] - cam.x, bp[1] - cam.y, bp[2] - cam.z);
				poseStack.rotate(orient);
				submitEquipmentModel(poseStack, collector, jammerAssets, jammerBones, light, bodyTint, "led_status", ledArgb, null, 0);
				poseStack.popPose();
			}

			for (Iterator<Integer> it = SEEN_DESTROYED_SPARK_IDS.iterator(); it.hasNext();) {
				if (!liveDestroyedIds.contains(it.next())) {
					it.remove();
				}
			}
		}

		// Translucent green magnetic placement silhouette (EW on vehicle or UAV launcher on ground block).
		Minecraft mc = Minecraft.getInstance();
		ClientLevel clipLevel = level != null ? level : (mc != null ? mc.level : null);
		if (mc != null && mc.player != null && clipLevel != null
			&& worldState.localSeat().isEmpty() && !Sector0ClientMod.isUavCameraOrMissionActive()) {
			String heldId = EquipmentAssetRegistry.resolveEquippedId(mc.player.getMainHandItem(), mc.player.getOffhandItem()).orElse(null);
			boolean incapacitated = RadioInteractionResolver.isIncapacitated(worldState, mc.player.getId());
			if (!incapacitated && EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(heldId)) {
				Vec3 eyePos = mc.player.getEyePosition(1.0f);
				Vec3 lookVec = mc.player.getViewVector(1.0f);
				BlockHitResult blockClip = clipLevel.clip(new ClipContext(
					eyePos,
					eyePos.add(lookVec.scale(RadioInteractionResolver.EW_MOUNT_MAX_DIST_M)),
					ClipContext.Block.COLLIDER,
					ClipContext.Fluid.NONE,
					mc.player
				));
				double maxBlockDistM = blockClip.getType() != HitResult.Type.MISS
					? blockClip.getLocation().distanceTo(eyePos)
					: Double.POSITIVE_INFINITY;
				VehicleMountHit preview = RadioInteractionResolver.resolvePlacementSilhouette(
					false,
					false,
					heldId,
					eyePos.x, eyePos.y, eyePos.z,
					lookVec.x, lookVec.y, lookVec.z,
					worldState,
					vehicleAssets,
					radioState,
					frameNs,
					maxBlockDistM
				).orElse(null);
				if (preview != null) {
					submitPlacementSilhouette(poseStack, translucentOrder, preview, cam, nowMs);
				}
			} else if (!incapacitated && EquipmentAssetRegistry.isLauncherItemId(heldId)) {
				Vec3 eyePos = mc.player.getEyePosition(1.0f);
				Vec3 lookVec = mc.player.getViewVector(1.0f);
				BlockHitResult blockClip = clipLevel.clip(new ClipContext(
					eyePos,
					eyePos.add(lookVec.scale(LAUNCHER_PLACE_MAX_DIST_M)),
					ClipContext.Block.COLLIDER,
					ClipContext.Fluid.NONE,
					mc.player
				));
				boolean hasHit = blockClip.getType() != HitResult.Type.MISS;
				double distM = hasHit ? blockClip.getLocation().distanceTo(eyePos) : Double.POSITIVE_INFINITY;
				double ny = hasHit ? blockClip.getDirection().getUnitVec3().y : 0.0;
				if (isValidLauncherGroundTarget(heldId, hasHit, distM, ny)) {
					Vec3 hitLoc = blockClip.getLocation();
					float yawRad = resolveLauncherGroundYawRad(lookVec.x, lookVec.z);
					submitLauncherPlacementSilhouette(poseStack, translucentOrder, heldId, hitLoc, yawRad, cam, nowMs);
				}
			}
		}
	}

	private static void submitPlacementSilhouette(
		PoseStack poseStack,
		OrderedSubmitNodeCollector translucentOrder,
		VehicleMountHit hit,
		Vec3 cam,
		long nowMs
	) {
		EquipmentAssets jammerAssets = Sector0ClientMod.equipmentAssetRegistry().tryGet(EquipmentAssetRegistry.ID_EW_JAMMER_DOME).orElse(null);
		if (jammerAssets == null) {
			return;
		}
		double[] hp = hit.worldPos();
		float[] hn = hit.worldNormal();
		Quaternionf orient = orientationFromNormalAndYaw(hn[0], hn[1], hn[2], hit.yawRad());
		Map<String, Matrix4f> jammerBones = resolveEquipmentBones(jammerAssets.geo(), jammerAssets.unitsPerMeter(), Map.of());

		poseStack.pushPose();
		poseStack.translate(hp[0] - cam.x + hn[0] * 0.01f, hp[1] - cam.y + hn[1] * 0.01f, hp[2] - cam.z + hn[2] * 0.01f);
		poseStack.rotate(orient);
		poseStack.scale(1.03f, 1.03f, 1.03f);
		submitGreenHologramGeo(
			poseStack, translucentOrder, jammerAssets.geo(), jammerAssets.unitsPerMeter(), jammerBones, nowMs
		);
		poseStack.popPose();
	}

	private static void submitLauncherPlacementSilhouette(
		PoseStack poseStack,
		OrderedSubmitNodeCollector translucentOrder,
		String launcherId,
		Vec3 hitPos,
		float yawRad,
		Vec3 cam,
		long nowMs
	) {
		UavAssets launcherAssets = Sector0ClientMod.uavAssetRegistry().tryGet(launcherId).orElse(null);
		if (launcherAssets == null || translucentOrder == null) {
			return;
		}
		Map<String, Matrix4f> bones = resolveEquipmentBones(launcherAssets.geo(), launcherAssets.unitsPerMeter(), Map.of());

		poseStack.pushPose();
		poseStack.translate(hitPos.x - cam.x, hitPos.y - cam.y + 0.01f, hitPos.z - cam.z);
		poseStack.rotate(new Quaternionf().rotationY(yawRad));
		poseStack.scale(1.01f, 1.01f, 1.01f);
		submitGreenHologramGeo(
			poseStack, translucentOrder, launcherAssets.geo(), launcherAssets.unitsPerMeter(), bones, nowMs
		);
		poseStack.popPose();
	}

	private static void submitGreenHologramGeo(
		PoseStack poseStack,
		OrderedSubmitNodeCollector translucentOrder,
		GeoModel geo,
		float unitsPerMeter,
		Map<String, Matrix4f> boneMats,
		long nowMs
	) {
		Identifier whiteTex = resolveSolidWhiteTexture();
		float pulse = 0.75f + 0.25f * (float) Math.sin((nowMs * 0.001) * Math.PI * 2.0 * 3.0);
		int fillArgb = ((Math.round(0x6C * pulse) & 0xFF) << 24) | 0x38FF78;

		translucentOrder.submitCustomGeometry(
			poseStack,
			RenderTypes.entityTranslucent(whiteTex),
			(pose, vc) -> {
				Matrix4f basePose = pose.pose();
				Matrix3f baseNorm = pose.normal();
				Matrix4f worldMat = new Matrix4f();
				Matrix3f normalMat = new Matrix3f();
				Matrix3f boneRot = new Matrix3f();
				Vector3f pos = new Vector3f();
				Vector3f norm = new Vector3f();
				for (GeoBone bone : geo.bones()) {
					Matrix4f bm = boneMats.get(bone.name());
					if (bm == null || bone.quads().isEmpty()) {
						continue;
					}
					worldMat.set(basePose).mul(bm);
					boneRot.set(bm);
					normalMat.set(baseNorm).mul(boneRot).scale(unitsPerMeter);
					Sector0WorldRenderer.emitQuads(vc, bone.quads(), worldMat, normalMat, LightCoordsUtil.FULL_BRIGHT, fillArgb, pos, norm);
				}
			}
		);
	}

	/**
	 * Draws a crisp glowing pixel wireframe highlight around the vehicle cab {@code radio_panel}
	 * when the crewman aims directly at it in {@code FIRST_PERSON_CAB}.
	 */
	public static void submitCabRadioHighlight(
		PoseStack poseStack,
		OrderedSubmitNodeCollector translucentOrder,
		Map<String, Matrix4f> hullBones,
		CabRadioDef cabRadio,
		long nowMs
	) {
		if (hullBones == null || cabRadio == null) {
			return;
		}
		Matrix4f panelMat = hullBones.get(cabRadio.panelBone());
		if (panelMat == null) {
			panelMat = hullBones.get(cabRadio.parentBone());
		}
		if (panelMat == null) {
			return;
		}
		Identifier whiteTex = resolveSolidWhiteTexture();
		float pulse = 0.72f + 0.28f * (float) Math.sin((nowMs * 0.001) * Math.PI * 2.0 * 3.0);
		int baseRgb = cabRadio.style() == CabRadioStyle.USA_TACTICAL_GREEN ? 0x54F278 : 0xFFB238;
		int glowArgb = ((Math.round(0xCC * pulse) & 0xFF) << 24) | baseRgb;

		float[] c = cabRadio.centerU();
		float[] h = cabRadio.halfExtentsU();
		float zSign = (cabRadio.facingDir().length > 2 && cabRadio.facingDir()[2] < 0.0f) ? -1.0f : 1.0f;
		float pad = 0.22f;
		float x0 = c[0] - h[0] - pad;
		float x1 = c[0] + h[0] + pad;
		float y0 = c[1] - h[1] - pad;
		float y1 = c[1] + h[1] + pad;
		float zFace = c[2] + zSign * (h[2] + 0.16f);
		float edge = 0.14f;

		final Matrix4f finalPanelMat = panelMat;
		translucentOrder.submitCustomGeometry(
			poseStack,
			RenderTypes.entityTranslucent(whiteTex),
			(pose, vc) -> {
				Matrix4f worldMat = new Matrix4f(pose.pose()).mul(finalPanelMat);
				Vector3f pos = new Vector3f();
				emitGeoStripQuad(vc, worldMat, x0, y1 - edge, x1, y1 + edge, zFace, glowArgb, pos);
				emitGeoStripQuad(vc, worldMat, x0, y0 - edge, x1, y0 + edge, zFace, glowArgb, pos);
				emitGeoStripQuad(vc, worldMat, x0 - edge, y0, x0 + edge, y1, zFace, glowArgb, pos);
				emitGeoStripQuad(vc, worldMat, x1 - edge, y0, x1 + edge, y1, zFace, glowArgb, pos);
			}
		);
	}

	private static void emitGeoStripQuad(
		VertexConsumer vc,
		Matrix4f worldMat,
		float x0, float y0, float x1, float y1, float z,
		int argb,
		Vector3f pos
	) {
		float[] xs = {x1, x0, x0, x1};
		float[] ys = {y1, y1, y0, y0};
		for (int i = 0; i < 4; i++) {
			worldMat.transformPosition(pos.set(xs[i], ys[i], z));
			vc.addVertex(pos.x, pos.y, pos.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 0.0f, 1.0f);
		}
		for (int i = 3; i >= 0; i--) {
			worldMat.transformPosition(pos.set(xs[i], ys[i], z));
			vc.addVertex(pos.x, pos.y, pos.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 0.0f, -1.0f);
		}
	}

	public static void submitEquipmentModel(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		EquipmentAssets assets,
		Map<String, Matrix4f> boneMats,
		int packedLight,
		int tintArgb,
		String ledBoneName,
		int ledArgb,
		String screenBoneName,
		int screenArgb
	) {
		if (assets == null) {
			return;
		}
		submitGeoEquipmentModel(
			poseStack, collector, assets.geo(), assets.textureId(), assets.unitsPerMeter(),
			boneMats, Set.of(), packedLight, tintArgb, ledBoneName, ledArgb, screenBoneName, screenArgb, false
		);
	}

	private static void submitGeoEquipmentModel(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		GeoModel geo,
		Identifier textureId,
		float unitsPerMeter,
		Map<String, Matrix4f> boneMats,
		Set<String> hiddenBones,
		int packedLight,
		int tintArgb,
		String ledBoneName,
		int ledArgb,
		String screenBoneName,
		int screenArgb,
		boolean texturedScreen
	) {
		if (geo == null || textureId == null || boneMats == null || boneMats.isEmpty()) {
			return;
		}
		Set<String> hidden = hiddenBones != null ? hiddenBones : Set.of();
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(textureId),
			(pose, vc) -> {
				Matrix4f basePose = pose.pose();
				Matrix3f baseNorm = pose.normal();
				Matrix4f worldMat = new Matrix4f();
				Matrix3f normalMat = new Matrix3f();
				Matrix3f boneRot = new Matrix3f();
				Vector3f pos = new Vector3f();
				Vector3f norm = new Vector3f();
				for (GeoBone bone : geo.bones()) {
					String name = bone.name();
					if (hidden.contains(name) || name.equals(ledBoneName) || name.equals(screenBoneName)) {
						continue;
					}
					Matrix4f bm = boneMats.get(name);
					if (bm == null || bone.quads().isEmpty()) {
						continue;
					}
					worldMat.set(basePose).mul(bm);
					boneRot.set(bm);
					normalMat.set(baseNorm).mul(boneRot).scale(unitsPerMeter);
					Sector0WorldRenderer.emitQuads(vc, bone.quads(), worldMat, normalMat, packedLight, tintArgb, pos, norm);
				}
			}
		);

		if (ledBoneName != null && !hidden.contains(ledBoneName)) {
			submitEmissiveSingleBone(
				poseStack, collector, geo, boneMats, unitsPerMeter,
				resolveSolidWhiteTexture(), ledBoneName, ledArgb
			);
		}
		if (screenBoneName != null && !hidden.contains(screenBoneName)) {
			Identifier screenTex = texturedScreen ? textureId : resolveSolidWhiteTexture();
			submitEmissiveSingleBone(
				poseStack, collector, geo, boneMats, unitsPerMeter,
				screenTex, screenBoneName, screenArgb
			);
		}
	}

	private static void submitEmissiveSingleBone(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		GeoModel geo,
		Map<String, Matrix4f> boneMats,
		float unitsPerMeter,
		Identifier textureId,
		String boneName,
		int argb
	) {
		GeoBone bone = geo.findBone(boneName).orElse(null);
		Matrix4f mat = boneMats.get(boneName);
		if (bone == null || mat == null || bone.quads().isEmpty()) {
			return;
		}
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(textureId),
			(pose, vc) -> {
				Matrix4f worldMat = new Matrix4f(pose.pose()).mul(mat);
				Matrix3f normalMat = new Matrix3f(pose.normal()).mul(new Matrix3f(mat)).scale(unitsPerMeter);
				Sector0WorldRenderer.emitQuads(
					vc, bone.quads(), worldMat, normalMat, LightCoordsUtil.FULL_BRIGHT, argb, new Vector3f(), new Vector3f()
				);
			}
		);
	}

	private static void submitBatteryPackMesh(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight
	) {
		Identifier whiteTex = resolveSolidWhiteTexture();
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(whiteTex),
			(pose, vc) -> {
				Matrix4f mat = pose.pose();
				Matrix3f normMat = pose.normal();
				Vector3f p = new Vector3f();
				Vector3f n = new Vector3f();
				emitAxisBox(vc, mat, normMat, -0.065f, 0.000f, -0.105f, 0.065f, 0.075f, 0.105f, 0xFF3A4246, packedLight, p, n);
				emitAxisBox(vc, mat, normMat, -0.068f, -0.002f, -0.024f, 0.068f, 0.078f, 0.024f, 0xFF1F2225, packedLight, p, n);
				emitAxisBox(vc, mat, normMat, -0.067f, 0.048f, -0.098f, 0.067f, 0.062f, -0.042f, 0xFFE8B428, packedLight, p, n);
				emitAxisBox(vc, mat, normMat, -0.024f, 0.022f, -0.122f, 0.024f, 0.056f, -0.105f, 0xFFE4AE20, packedLight, p, n);
				emitAxisBox(vc, mat, normMat, -0.018f, 0.028f, -0.128f, -0.004f, 0.048f, -0.122f, 0xFFD43228, packedLight, p, n);
				emitAxisBox(vc, mat, normMat, 0.004f, 0.028f, -0.128f, 0.018f, 0.048f, -0.122f, 0xFF242428, packedLight, p, n);
			}
		);
	}

	private static void emitAxisBox(
		VertexConsumer vc,
		Matrix4f mat,
		Matrix3f normMat,
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		int argb,
		int light,
		Vector3f p,
		Vector3f n
	) {
		emitQuad(vc, mat, normMat, x0, y1, z0, x0, y1, z1, x1, y1, z1, x1, y1, z0, 0, 1, 0, argb, light, p, n);
		emitQuad(vc, mat, normMat, x0, y0, z0, x1, y0, z0, x1, y0, z1, x0, y0, z1, 0, -1, 0, argb, light, p, n);
		emitQuad(vc, mat, normMat, x0, y0, z0, x0, y1, z0, x1, y1, z0, x1, y0, z0, 0, 0, -1, argb, light, p, n);
		emitQuad(vc, mat, normMat, x0, y0, z1, x1, y0, z1, x1, y1, z1, x0, y1, z1, 0, 0, 1, argb, light, p, n);
		emitQuad(vc, mat, normMat, x0, y0, z0, x0, y0, z1, x0, y1, z1, x0, y1, z0, -1, 0, 0, argb, light, p, n);
		emitQuad(vc, mat, normMat, x1, y0, z0, x1, y1, z0, x1, y1, z1, x1, y0, z1, 1, 0, 0, argb, light, p, n);
	}

	private static void emitQuad(
		VertexConsumer vc,
		Matrix4f mat,
		Matrix3f normMat,
		float ax, float ay, float az,
		float bx, float by, float bz,
		float cx, float cy, float cz,
		float dx, float dy, float dz,
		float nx, float ny, float nz,
		int argb,
		int light,
		Vector3f p,
		Vector3f n
	) {
		normMat.transform(n.set(nx, ny, nz)).normalize();
		mat.transformPosition(p.set(ax, ay, az));
		vc.addVertex(p.x, p.y, p.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, n.x, n.y, n.z);
		mat.transformPosition(p.set(bx, by, bz));
		vc.addVertex(p.x, p.y, p.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, n.x, n.y, n.z);
		mat.transformPosition(p.set(cx, cy, cz));
		vc.addVertex(p.x, p.y, p.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, n.x, n.y, n.z);
		mat.transformPosition(p.set(dx, dy, dz));
		vc.addVertex(p.x, p.y, p.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, n.x, n.y, n.z);
	}

	private static void spawnEwDestructionSparks(double[] worldPos) {
		MuzzleBlastPool pool = Sector0ClientMod.muzzleBlastPool();
		if (pool == null || worldPos == null || worldPos.length < 3) {
			return;
		}
		double px = worldPos[0];
		double py = worldPos[1] + 0.18;
		double pz = worldPos[2];
		for (int i = 0; i < 18; i++) {
			double phi = (i * 2.399963) + (i & 3) * 0.25;
			float speed = 2.8f + (i % 5) * 1.15f;
			float vx = (float) Math.cos(phi) * speed;
			float vz = (float) Math.sin(phi) * speed;
			float vy = 1.8f + (i % 4) * 1.15f;
			int sparkRgb = (i % 3 == 0) ? 0xFFF4FBFF : (i % 3 == 1 ? 0xFF7CE8FF : 0xFFB8F2FF);
			pool.spawnSpark(px, py, pz, vx, vy, vz, 0.34f + (i % 3) * 0.12f, sparkRgb);
		}
	}

	private static void spawnLocalGrenadeSpoonDebris(String grenadeId) {
		Minecraft mc = Minecraft.getInstance();
		if (mc != null && mc.player != null) {
			Vec3 eye = mc.player.getEyePosition(1.0f);
			Vec3 look = mc.player.getViewVector(1.0f);
			Vec3 right = look.cross(new Vec3(0.0, 1.0, 0.0));
			if (right.lengthSqr() < 1e-6) {
				right = new Vec3(1.0, 0.0, 0.0);
			} else {
				right = right.normalize();
			}
			Vec3 spawnPos = eye.add(look.scale(0.45)).add(right.scale(0.24)).add(0.0, -0.22, 0.0);
			Vec3 eject = right.scale(2.4).add(look.scale(0.8)).add(0.0, 2.3, 0.0);
			spawnSpoonDebrisAt(
				grenadeId,
				spawnPos.x, spawnPos.y, spawnPos.z,
				(float) eject.x, (float) eject.y, (float) eject.z
			);
			return;
		}
		spawnSpoonDebrisAt(grenadeId, 0.0, 1.4, 0.0, 1.8f, 2.2f, 0.5f);
	}

	private static void spawnSpoonDebrisForEntityId(int entityId, String grenadeId) {
		Minecraft mc = Minecraft.getInstance();
		if (mc != null && mc.level != null) {
			Entity ent = mc.level.getEntity(entityId);
			if (ent != null) {
				double px = ent.getX();
				double py = ent.getY() + 1.25;
				double pz = ent.getZ();
				float yaw = (float) Math.toRadians(ent.getYRot());
				float rx = (float) Math.cos(yaw);
				float rz = (float) Math.sin(yaw);
				spawnSpoonDebrisAt(grenadeId, px + rx * 0.28, py, pz + rz * 0.28, rx * 2.1f, 2.2f, rz * 2.1f);
			}
		}
	}

	private static void spawnSpoonDebrisAt(
		String grenadeId,
		double x, double y, double z,
		float vx, float vy, float vz
	) {
		while (SPOON_DEBRIS.size() >= MAX_SPOON_DEBRIS) {
			SPOON_DEBRIS.pollFirst();
		}
		SPOON_DEBRIS.addLast(new GrenadeSpoonDebris(grenadeId, x, y, z, vx, vy, vz, 14.0f, -22.0f));
	}

	private static void stepGogglesSmoothPitch(int entityId, boolean lowered, float dtS) {
		float target = computeFpvGogglesVisorPitchDeg(lowered);
		float prev = GOGGLES_SMOOTH_PITCH_DEG.getOrDefault(entityId, target);
		float alpha = Math.clamp(1.0f - (float) Math.exp(-16.0f * dtS), 0.0f, 1.0f);
		float next = prev + (target - prev) * alpha;
		if (Math.abs(target - next) < 0.05f) {
			next = target;
		}
		GOGGLES_SMOOTH_PITCH_DEG.put(entityId, next);
	}

	private static int resolveLocalPlayerId() {
		Minecraft mc = Minecraft.getInstance();
		if (mc != null && mc.player != null) {
			return mc.player.getId();
		}
		return Sector0ClientMod.worldState().localPlayerEntityId();
	}

	private static float clampStickAxis(float v) {
		return Float.isFinite(v) ? Math.clamp(v, -1.0f, 1.0f) : 0.0f;
	}

	private static Identifier resolveSolidWhiteTexture() {
		if (Minecraft.getInstance() != null) {
			DecalTextureAtlas atlas = Sector0ClientMod.decalAtlas();
			atlas.ensureUploaded();
			return atlas.solidWhiteTextureId();
		}
		return FALLBACK_SOLID_WHITE_TEX;
	}

	public static Quaternionf orientationFromNormalAndYaw(float nx, float ny, float nz, float yawRad) {
		Vector3f n = new Vector3f(nx, ny, nz);
		if (!n.isFinite() || n.lengthSquared() < 1e-6f) {
			n.set(0.0f, 1.0f, 0.0f);
		} else {
			n.normalize();
		}
		float safeYaw = Float.isFinite(yawRad) ? yawRad : 0.0f;
		Quaternionf tilt = n.y < -0.9999f
			? new Quaternionf().rotateX((float) Math.PI)
			: new Quaternionf().rotationTo(0.0f, 1.0f, 0.0f, n.x, n.y, n.z);
		return tilt.rotateY(safeYaw);
	}

	private static int resolveLocalPlayerLight(Minecraft mc, PlayerRenderState state) {
		if (mc != null && mc.level != null && mc.player != null) {
			return sampleBlockLight(mc.level, mc.player.getX(), mc.player.getEyeY(), mc.player.getZ());
		}
		return LightCoordsUtil.FULL_BRIGHT;
	}

	private static int sampleBlockLight(ClientLevel level, double wx, double wy, double wz) {
		if (level == null || !Double.isFinite(wx) || !Double.isFinite(wy) || !Double.isFinite(wz)) {
			return LightCoordsUtil.FULL_BRIGHT;
		}
		BlockPos bp = BlockPos.containing(wx, wy, wz);
		int block = level.getBrightness(LightLayer.BLOCK, bp);
		int sky = level.getBrightness(LightLayer.SKY, bp);
		return LightCoordsUtil.pack(block, sky);
	}
}
