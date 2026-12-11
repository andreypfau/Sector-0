package com.sector0.client.radio;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.math.Axis;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.audio.MedicalAudioController;
import com.sector0.client.gear.GearWorldRenderer;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalAssetRegistry.MedicalModelAssets;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.MedicalPoseAnimator;
import com.sector0.client.medical.MedicalPoseAnimator.FirstPersonHandOffset;
import com.sector0.client.medical.MedicalPoseAnimator.ProvisionLoopController;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.OrdnanceAssetRegistry;
import com.sector0.client.model.OrdnanceAssetRegistry.OrdnanceAssets;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec.CabRadioDef;
import com.sector0.client.model.VehicleSpec.CabRadioStyle;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.DetailedZoneEntry;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.GrenadeEvent;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.PeerMedicalVisualSync;
import com.sector0.client.protocol.Sector0Messages.PeerRadioVisual;
import com.sector0.client.protocol.Sector0Messages.PeerUavVisualEntry;
import com.sector0.client.protocol.Sector0Messages.PeerUavVisualSync;
import com.sector0.client.protocol.Sector0Messages.RadioSpectrumSnapshot;
import com.sector0.client.protocol.Sector0Messages.ServerMessage;
import com.sector0.client.protocol.Sector0Messages.WoundWireEntry;
import com.sector0.client.radio.EquipmentAssetRegistry.EquipmentAssets;
import com.sector0.client.radio.RadioInteractionResolver.VehicleMountHit;
import com.sector0.client.render.ArticulatedPlayerRenderer.ArticulatedSkeleton11;
import com.sector0.client.render.HeldItemPoseLibrary;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.uav.UavAssetRegistry;
import com.sector0.client.uav.UavAssetRegistry.UavAssets;
import com.sector0.client.uav.UavWorldRenderer;
import com.sector0.client.vfx.DecalTextureAtlas;
import com.sector0.client.vfx.MuzzleBlastPool;
import com.sector0.client.weapon.FirstPersonArmRenderer;
import com.sector0.client.weapon.WeaponAssetRegistry;
import com.sector0.client.weapon.WeaponClientState;
import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
import com.sector0.client.weapon.WeaponWorldRenderer;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.OptionalDouble;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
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
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.entity.player.PlayerModelType;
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
	public record BoneMotion(
		float dx,
		float dy,
		float dz,
		float rotXRad,
		float rotYRad,
		float rotZRad,
		float scaleX,
		float scaleY,
		float scaleZ
	) {
		public static final BoneMotion ZERO = new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 1.0f, 1.0f, 1.0f);

		public BoneMotion(float dx, float dy, float dz, float rotXRad, float rotYRad, float rotZRad) {
			this(dx, dy, dz, rotXRad, rotYRad, rotZRad, 1.0f, 1.0f, 1.0f);
		}

		public static BoneMotion ofTranslateScale(float dx, float dy, float dz, float sx, float sy, float sz) {
			return new BoneMotion(dx, dy, dz, 0.0f, 0.0f, 0.0f, sx, sy, sz);
		}
	}

	public record GrenadeHandPose(boolean pinPulled, float pinPullProgress01, boolean spoonPopped) {
		public static final GrenadeHandPose IDLE = new GrenadeHandPose(false, 0.0f, false);
	}

	/**
	 * Explicit 1st-person 2-hand grenade animation phases for Option-1 RMB controls.
	 */
	public enum GrenadeAnimPhase {
		IDLE,
		PIN_PULLING,
		PIN_HELD,
		PIN_REINSERTING,
		THROW_WINDUP,
		THROW_FOLLOW_THROUGH
	}

	/**
	 * Pure-math 1st-person 2-hand grenade pose (view space, camera at origin looking along {@code -Z})
	 * driving both 2-point IK arms, the grenade body, and the independently tracked {@code pin_ring}.
	 */
	public record GrenadeFirstPersonPose(
		GrenadeAnimPhase phase,
		Vector3f grenadePos,
		float grenadePitchDeg,
		float grenadeYawDeg,
		float grenadeRollDeg,
		float grenadeScale,
		boolean grenadeVisible,
		boolean spoonVisible,
		Vector3f fuzeHeadViewPos,
		Vector3f pinRingViewPos,
		float pinRingPitchDeg,
		float pinRingYawDeg,
		float pinRingRollDeg,
		boolean pinRingVisible,
		Vector3f mainHandShoulder,
		Vector3f mainHandWrist,
		float mainHandTwistDeg,
		Vector3f offHandShoulder,
		Vector3f offHandWrist,
		float offHandTwistDeg,
		boolean offHandVisible,
		Vector3f mainHandTremor,
		Vector3f offHandTremor
	) {
		public GrenadeFirstPersonPose {
			phase = phase != null ? phase : GrenadeAnimPhase.IDLE;
			grenadePos = grenadePos != null ? new Vector3f(grenadePos) : new Vector3f();
			fuzeHeadViewPos = fuzeHeadViewPos != null ? new Vector3f(fuzeHeadViewPos) : new Vector3f();
			pinRingViewPos = pinRingViewPos != null ? new Vector3f(pinRingViewPos) : new Vector3f();
			mainHandShoulder = mainHandShoulder != null ? new Vector3f(mainHandShoulder) : new Vector3f();
			mainHandWrist = mainHandWrist != null ? new Vector3f(mainHandWrist) : new Vector3f();
			offHandShoulder = offHandShoulder != null ? new Vector3f(offHandShoulder) : new Vector3f();
			offHandWrist = offHandWrist != null ? new Vector3f(offHandWrist) : new Vector3f();
			mainHandTremor = mainHandTremor != null ? new Vector3f(mainHandTremor) : new Vector3f();
			offHandTremor = offHandTremor != null ? new Vector3f(offHandTremor) : new Vector3f();
		}

		@Override public Vector3f grenadePos() { return new Vector3f(grenadePos); }
		@Override public Vector3f fuzeHeadViewPos() { return new Vector3f(fuzeHeadViewPos); }
		@Override public Vector3f pinRingViewPos() { return new Vector3f(pinRingViewPos); }
		@Override public Vector3f mainHandShoulder() { return new Vector3f(mainHandShoulder); }
		@Override public Vector3f mainHandWrist() { return new Vector3f(mainHandWrist); }
		@Override public Vector3f offHandShoulder() { return new Vector3f(offHandShoulder); }
		@Override public Vector3f offHandWrist() { return new Vector3f(offHandWrist); }
		@Override public Vector3f mainHandTremor() { return new Vector3f(mainHandTremor); }
		@Override public Vector3f offHandTremor() { return new Vector3f(offHandTremor); }
	}

	public record GeoBounds(
		float minX,
		float minY,
		float minZ,
		float maxX,
		float maxY,
		float maxZ
	) {
		public static final GeoBounds ZERO = new GeoBounds(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f);

		public float centerX() { return (minX + maxX) * 0.5f; }
		public float centerY() { return (minY + maxY) * 0.5f; }
		public float centerZ() { return (minZ + maxZ) * 0.5f; }
		public float spanX() { return Math.max(0.0f, maxX - minX); }
		public float spanY() { return Math.max(0.0f, maxY - minY); }
		public float spanZ() { return Math.max(0.0f, maxZ - minZ); }
		public float halfSpanX() { return spanX() * 0.5f; }
		public float halfSpanY() { return spanY() * 0.5f; }
		public float halfSpanZ() { return spanZ() * 0.5f; }
		public float maxSpan() { return Math.max(spanX(), Math.max(spanY(), spanZ())); }
	}

	/**
	 * First-person centroid-centered pose and model-space 2-point IK grip anchors for held UAVs,
	 * controllers, launchers, and single-hand parts/equipment.
	 */
	public record FirstPersonItemFraming(
		float baseX,
		float baseY,
		float baseZ,
		float pitchDeg,
		float yawDeg,
		float rollDeg,
		float scale,
		float breatheRollMul,
		boolean twoHanded,
		Vector3f leftGripModelM,
		Vector3f rightGripModelM,
		float leftTwistDeg,
		float rightTwistDeg,
		float armScale
	) {
		public FirstPersonItemFraming {
			leftGripModelM = leftGripModelM != null ? new Vector3f(leftGripModelM) : null;
			rightGripModelM = rightGripModelM != null ? new Vector3f(rightGripModelM) : new Vector3f();
		}

		@Override
		public Vector3f leftGripModelM() {
			return leftGripModelM != null ? new Vector3f(leftGripModelM) : null;
		}

		@Override
		public Vector3f rightGripModelM() {
			return new Vector3f(rightGripModelM);
		}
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
	public static final float GRENADE_PIN_PULL_DURATION_S = 0.40f;
	public static final double LAUNCHER_PLACE_MAX_DIST_M = 3.5;

	private static final float GRAVITY_MPS2 = 9.81f;
	private static final GeoBounds BATTERY_PACK_BOUNDS = new GeoBounds(
		-0.068f, -0.002f, -0.128f,
		0.068f, 0.078f, 0.105f
	);
	private static final ConcurrentHashMap<String, GeoBounds> GEO_BOUNDS_CACHE = new ConcurrentHashMap<>();
	private static final float SPOON_DEBRIS_LIFETIME_S = 3.2f;
	private static final float SPOON_DEBRIS_SCALE = 0.28f;
	private static final int MAX_SPOON_DEBRIS = 32;
	private static final long LOCAL_SPOON_DEBRIS_DEDUP_NS = 600_000_000L;
	private static final double SHAHED_MAX_SLOPE_COS = Math.cos(Math.toRadians(12.0));
	private static final double LANCET_MAX_SLOPE_COS = Math.cos(Math.toRadians(15.0));
	private static final Identifier FALLBACK_SOLID_WHITE_TEX = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID,
		"vfx/solid_white"
	);

	/**
	 * Tactile 1st-person action animations for non-firearm Sector-0 equipment (EW jammer throw/mount/toggle,
	 * UAV Puma hand-launch, launcher/quad ground placement, UAV/EW recovery, radio knob click, FPV visor flip).
	 */
	public enum EquipmentActionKind {
		NONE(0.0f),
		THROW_HEAVE(0.55f),
		PUMA_LAUNCH(0.65f),
		PLACE_MOUNT(0.60f),
		RECOVER_HOIST(0.52f),
		SWITCH_TOGGLE(0.36f),
		RADIO_KNOB_CLICK(0.36f),
		GOGGLES_FLIP(0.46f);

		private final float durationS;

		EquipmentActionKind(float durationS) {
			this.durationS = durationS;
		}

		public float durationS() {
			return durationS;
		}
	}

	private static EquipmentActionKind localEquipActionKind = EquipmentActionKind.NONE;
	private static String localEquipActionItemId = "";
	private static long localEquipActionStartNs;
	private static float localRadioTxBlend01;
	private static long lastRadioTxStepNs;

	public static void triggerEquipmentAction(EquipmentActionKind kind, String itemId) {
		if (kind == null || kind == EquipmentActionKind.NONE) {
			return;
		}
		localEquipActionKind = kind;
		localEquipActionItemId = itemId != null ? itemId : "";
		localEquipActionStartNs = System.nanoTime();
	}

	public static EquipmentActionKind activeLocalEquipmentActionKind() {
		if (localEquipActionKind == EquipmentActionKind.NONE) {
			return EquipmentActionKind.NONE;
		}
		float elapsed = (System.nanoTime() - localEquipActionStartNs) * 1e-9f;
		if (!Float.isFinite(elapsed) || elapsed >= localEquipActionKind.durationS()) {
			localEquipActionKind = EquipmentActionKind.NONE;
			localEquipActionItemId = "";
			return EquipmentActionKind.NONE;
		}
		return localEquipActionKind;
	}

	public static float activeLocalEquipmentActionProgress01() {
		EquipmentActionKind kind = activeLocalEquipmentActionKind();
		if (kind == EquipmentActionKind.NONE || kind.durationS() <= 1e-4f) {
			return 0.0f;
		}
		return Math.clamp(((System.nanoTime() - localEquipActionStartNs) * 1e-9f) / kind.durationS(), 0.0f, 1.0f);
	}

	private static float stepLocalRadioTxBlend(boolean tx) {
		long now = System.nanoTime();
		float dt = lastRadioTxStepNs == 0L ? 0.016f : Math.clamp((now - lastRadioTxStepNs) * 1e-9f, 0.0f, 0.05f);
		lastRadioTxStepNs = now;
		float target = tx ? 1.0f : 0.0f;
		float rate = tx ? 7.5f : 5.5f;
		localRadioTxBlend01 = Mth.lerp(Math.clamp(dt * rate, 0.0f, 1.0f), localRadioTxBlend01, target);
		if (Math.abs(localRadioTxBlend01 - target) < 0.002f) {
			localRadioTxBlend01 = target;
		}
		return localRadioTxBlend01;
	}

	private static final Set<Integer> SEEN_DESTROYED_SPARK_IDS = new HashSet<>();
	private static final ArrayDeque<GrenadeSpoonDebris> SPOON_DEBRIS = new ArrayDeque<>(MAX_SPOON_DEBRIS);
	private static final Map<Integer, EntityGrenadeAnimState> ENTITY_GRENADE_STATES = new HashMap<>();
	private static final Map<Integer, Float> GOGGLES_SMOOTH_PITCH_DEG = new HashMap<>();
	private static final Map<Integer, Long> GOGGLES_LAST_RENDER_NS = new HashMap<>();
	private static final int MAX_PLAYER_BLOOD_STAINS = 18;
	private static final Map<Integer, List<PlayerBodyBloodStain>> PLAYER_BLOOD_STAINS = new HashMap<>();

	/**
	 * Armor-coverage hook for future wearable player armor. Returns {@code true} when
	 * {@code (zone, surfaceSide)} is covered by intact armor, suppressing blood traces on that surface.
	 */
	@FunctionalInterface
	public interface PlayerArmorPredicate {
		boolean isArmored(int entityId, BodyZone zone, int surfaceSide);
	}

	public static boolean isPlayerZoneArmored(int entityId, BodyZone zone, int surfaceSide) {
		var sync = Sector0ClientMod.worldState().playerGear(entityId).orElse(null);
		if (sync == null || zone == null) {
			return false;
		}
		return switch (zone) {
			case HEAD -> !sync.helmetId().isEmpty() && sync.helmetDurQ() > 0 && surfaceSide != 0;
			case THORAX -> (!sync.vestId().isEmpty() && sync.vestDurQ() > 0)
				|| (surfaceSide == 0 && !sync.frontPlateId().isEmpty() && sync.frontPlateDurQ() > 0)
				|| (surfaceSide == 1 && !sync.backPlateId().isEmpty() && sync.backPlateDurQ() > 0);
			case STOMACH -> EquipmentAssetRegistry.ID_VEST_6B45.equals(sync.vestId()) && sync.vestDurQ() > 0;
			default -> false;
		};
	}

	/**
	 * Persistent 3rd-person body blood stain anchored to an unarmored {@link BodyZone} surface.
	 */
	public record PlayerBodyBloodStain(
		BodyZone zone,
		int surfaceSide,
		float surfaceU,
		float surfaceV,
		boolean isExit,
		boolean heavy
	) {
	}

	private static float localStickLeftX;
	private static float localStickLeftY;
	private static float localStickRightX;
	private static float localStickRightY;
	private static String localGrenadeId;
	private static GrenadeAnimPhase localGrenadePhase = GrenadeAnimPhase.IDLE;
	private static float localGrenadePhaseElapsedS;
	private static float localGrenadePhaseDurationS = 0.38f;
	private static float localGrenadePinPullProgress01;
	private static boolean localGrenadeSpoonPopped;
	private static boolean localGrenadeSpoonDebrisSpawned;
	private static long localGrenadeSpoonDebrisAtNs;
	private static long localGrenadeCookStartMs;
	private static boolean localGrenadeUnderhand;
	private static float localGrenadeReinsertStartPull01 = 1.0f;
	private static boolean localGrenadeReinsertStow;
	private static boolean localGrenadeInOffHand;
	private static long localGrenadeTickSyncNs;
	private static boolean localFpvGogglesLowered;
	private static BooleanSupplier localFpvGogglesLoweredSupplier = () -> false;

	private EquipmentWorldRenderer() {
	}

	public static void clearEphemeralState() {
		SEEN_DESTROYED_SPARK_IDS.clear();
		SPOON_DEBRIS.clear();
		ENTITY_GRENADE_STATES.clear();
		GOGGLES_SMOOTH_PITCH_DEG.clear();
		GOGGLES_LAST_RENDER_NS.clear();
		PLAYER_BLOOD_STAINS.clear();
		localStickLeftX = 0.0f;
		localStickLeftY = 0.0f;
		localStickRightX = 0.0f;
		localStickRightY = 0.0f;
		localGrenadeId = null;
		localGrenadePhase = GrenadeAnimPhase.IDLE;
		localGrenadePhaseElapsedS = 0.0f;
		localGrenadePhaseDurationS = GRENADE_PIN_PULL_DURATION_S;
		localGrenadePinPullProgress01 = 0.0f;
		localGrenadeSpoonPopped = false;
		localGrenadeSpoonDebrisSpawned = false;
		localGrenadeSpoonDebrisAtNs = 0L;
		localGrenadeCookStartMs = 0L;
		localGrenadeUnderhand = false;
		localGrenadeReinsertStartPull01 = 1.0f;
		localGrenadeReinsertStow = false;
		localGrenadeInOffHand = false;
		localGrenadeTickSyncNs = 0L;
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

	public static boolean localGrenadeUnderhand() {
		return localGrenadeUnderhand;
	}

	public static float localGrenadePinPullProgressSmooth01() {
		if (localGrenadePhase == GrenadeAnimPhase.IDLE) {
			return 0.0f;
		}
		float sub = localGrenadeTickSyncNs > 0L
			? Math.clamp((System.nanoTime() - localGrenadeTickSyncNs) * 1.0e-9f, 0.0f, 0.06f)
			: 0.0f;
		float dur = Math.max(0.05f, localGrenadePhaseDurationS);
		if (localGrenadePhase == GrenadeAnimPhase.PIN_PULLING) {
			return Math.clamp((localGrenadePhaseElapsedS + sub) / dur, 0.0f, 1.0f);
		}
		if (localGrenadePhase == GrenadeAnimPhase.PIN_REINSERTING) {
			float frac = Math.clamp((localGrenadePhaseElapsedS + sub) / dur, 0.0f, 1.0f);
			return localGrenadeReinsertStartPull01 * (1.0f - frac);
		}
		return localGrenadePinPullProgress01;
	}

	/** 144 Hz smooth normalized progress {@code [0..1]} of the active local grenade phase (windup / follow-through / reinsert). */
	public static float localGrenadePhaseProgressSmooth01() {
		if (localGrenadePhase == GrenadeAnimPhase.IDLE) {
			return 0.0f;
		}
		float sub = localGrenadeTickSyncNs > 0L
			? Math.clamp((System.nanoTime() - localGrenadeTickSyncNs) * 1.0e-9f, 0.0f, 0.06f)
			: 0.0f;
		float dur = Math.max(0.05f, localGrenadePhaseDurationS);
		return Math.clamp((localGrenadePhaseElapsedS + sub) / dur, 0.0f, 1.0f);
	}

	public static boolean isLocalGrenadeReinsertStowing() {
		return localGrenadePhase == GrenadeAnimPhase.PIN_REINSERTING && localGrenadeReinsertStow;
	}

	public static void setLocalGrenadeHandState(String grenadeId, float pinPullProgress01, boolean spoonPopped) {
		String cleanId = EquipmentAssetRegistry.isGrenadeItemId(grenadeId) ? grenadeId : null;
		float clamped = Float.isFinite(pinPullProgress01) ? Math.clamp(pinPullProgress01, 0.0f, 1.0f) : 0.0f;
		GrenadeAnimPhase mappedPhase = cleanId == null
			? GrenadeAnimPhase.IDLE
			: ((clamped >= 0.999f || spoonPopped) ? GrenadeAnimPhase.PIN_HELD : GrenadeAnimPhase.PIN_PULLING);
		setLocalGrenadeAnimState(
			cleanId, mappedPhase, clamped * GRENADE_PIN_PULL_DURATION_S, GRENADE_PIN_PULL_DURATION_S, clamped, spoonPopped, false, 1.0f, false
		);
	}

	public static void setLocalGrenadeAnimState(
		String grenadeId,
		GrenadeAnimPhase phase,
		float phaseElapsedS,
		float phaseDurationS,
		float pinPullProgress01,
		boolean spoonPopped,
		boolean underhand,
		float reinsertStartPull01,
		boolean reinsertStow
	) {
		setLocalGrenadeAnimState(
			grenadeId, phase, phaseElapsedS, phaseDurationS,
			pinPullProgress01, spoonPopped, underhand, reinsertStartPull01, reinsertStow, false
		);
	}

	public static void setLocalGrenadeAnimState(
		String grenadeId,
		GrenadeAnimPhase phase,
		float phaseElapsedS,
		float phaseDurationS,
		float pinPullProgress01,
		boolean spoonPopped,
		boolean underhand,
		float reinsertStartPull01,
		boolean reinsertStow,
		boolean inOffHand
	) {
		String cleanId = EquipmentAssetRegistry.isGrenadeItemId(grenadeId) ? grenadeId : null;
		GrenadeAnimPhase cleanPhase = (cleanId == null || phase == null) ? GrenadeAnimPhase.IDLE : phase;
		float clampedPull = Float.isFinite(pinPullProgress01) ? Math.clamp(pinPullProgress01, 0.0f, 1.0f) : 0.0f;
		boolean triggerDebris = cleanId != null && spoonPopped && !localGrenadeSpoonDebrisSpawned;
		boolean wasCooked = localGrenadeSpoonPopped;
		localGrenadeId = cleanPhase == GrenadeAnimPhase.IDLE ? null : cleanId;
		localGrenadePhase = cleanPhase;
		localGrenadePhaseElapsedS = Float.isFinite(phaseElapsedS) ? Math.max(0.0f, phaseElapsedS) : 0.0f;
		localGrenadePhaseDurationS = (Float.isFinite(phaseDurationS) && phaseDurationS > 1e-4f) ? phaseDurationS : GRENADE_PIN_PULL_DURATION_S;
		localGrenadePinPullProgress01 = cleanPhase == GrenadeAnimPhase.IDLE ? 0.0f : clampedPull;
		localGrenadeSpoonPopped = cleanPhase != GrenadeAnimPhase.IDLE && spoonPopped;
		localGrenadeUnderhand = underhand;
		localGrenadeReinsertStartPull01 = Float.isFinite(reinsertStartPull01) ? Math.clamp(reinsertStartPull01, 0.0f, 1.0f) : 1.0f;
		localGrenadeReinsertStow = reinsertStow;
		localGrenadeInOffHand = cleanPhase != GrenadeAnimPhase.IDLE && inOffHand;
		long nowNs = System.nanoTime();
		localGrenadeTickSyncNs = nowNs;
		if (cleanPhase == GrenadeAnimPhase.IDLE || !spoonPopped || cleanId == null) {
			if (cleanPhase == GrenadeAnimPhase.IDLE || !spoonPopped) {
				localGrenadeSpoonDebrisSpawned = false;
				localGrenadeCookStartMs = 0L;
			}
			return;
		}
		if (!wasCooked) {
			localGrenadeCookStartMs = System.currentTimeMillis();
		}
		if (triggerDebris) {
			markLocalGrenadeSpoonDebrisSpawned(nowNs);
			spawnLocalGrenadeSpoonDebris(cleanId);
		}
	}

	public static void triggerLocalGrenadeSpoonDebris(String grenadeId) {
		String cleanId = EquipmentAssetRegistry.isGrenadeItemId(grenadeId) ? grenadeId : null;
		if (cleanId != null && !localGrenadeSpoonDebrisSpawned) {
			markLocalGrenadeSpoonDebrisSpawned(System.nanoTime());
			spawnLocalGrenadeSpoonDebris(cleanId);
		}
	}

	private static void markLocalGrenadeSpoonDebrisSpawned(long nowNs) {
		localGrenadeSpoonDebrisSpawned = true;
		// Reserve 0L as "never spawned / reset" so negative or near-zero nanoTime() never false-matches.
		localGrenadeSpoonDebrisAtNs = nowNs == 0L ? 1L : nowNs;
	}

	private static boolean isLocalSpoonDebrisAlreadySpawned(long nowNs) {
		if (localGrenadeSpoonDebrisSpawned) {
			return true;
		}
		long lastAtNs = localGrenadeSpoonDebrisAtNs;
		if (lastAtNs == 0L) {
			return false;
		}
		long elapsedNs = nowNs - lastAtNs;
		return elapsedNs >= 0L && elapsedNs < LOCAL_SPOON_DEBRIS_DEDUP_NS;
	}

	public static String localGrenadeId() {
		return localGrenadeId;
	}

	public static GrenadeAnimPhase localGrenadeAnimPhase() {
		return localGrenadePhase;
	}

	public static boolean isLocalGrenadeInOffHand() {
		return localGrenadePhase != GrenadeAnimPhase.IDLE && localGrenadeInOffHand;
	}

	public static float localGrenadePhaseProgress01() {
		if (localGrenadePhase == GrenadeAnimPhase.IDLE) {
			return 0.0f;
		}
		return Math.clamp(localGrenadePhaseElapsedS / Math.max(1e-4f, localGrenadePhaseDurationS), 0.0f, 1.0f);
	}

	public static boolean isLocalGrenadePinPulled() {
		return localGrenadeId != null
			&& (localGrenadePhase == GrenadeAnimPhase.PIN_PULLING
				|| localGrenadePhase == GrenadeAnimPhase.PIN_HELD
				|| localGrenadePhase == GrenadeAnimPhase.THROW_WINDUP);
	}

	public static boolean isLocalGrenadeCooked() {
		return isLocalGrenadePinPulled() && localGrenadeSpoonPopped;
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
		// Keep pin_ring fully seated while off-hand reaches in [0..0.36]; micro-tug [0.36..0.50];
		// pull straight out clear of the fuze collar [0.50..0.72] before seamless handoff to off-hand!
		if (p <= 0.36f) {
			return Map.of();
		}
		float slide;
		float twist;
		if (p < 0.50f) {
			float u = (p - 0.36f) / 0.14f;
			float e = u * u * (3.0f - 2.0f * u);
			slide = 0.16f * e;
			twist = 0.25f * e;
		} else {
			float u = Math.clamp((p - 0.50f) / 0.22f, 0.0f, 1.0f);
			float e = u * u * (3.0f - 2.0f * u);
			slide = 0.16f + 0.84f * e;
			twist = 0.25f + 0.75f * e;
		}
		return Map.of(
			"pin_ring",
			new BoneMotion(
				-7.8f * slide,
				1.1f * slide * slide,
				0.0f,
				0.0f,
				(float) Math.toRadians(-34.0f * twist),
				(float) Math.toRadians(28.0f * twist)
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
				boolean alreadySpawnedLocally = (throwerId == localId)
					&& isLocalSpoonDebrisAlreadySpawned(System.nanoTime());
				if (!state.spoonDebrisSpawned) {
					state.spoonDebrisSpawned = true;
					if (!alreadySpawnedLocally) {
						double[] p = event.pos();
						spawnSpoonDebrisAt(state.grenadeId, p[0], p[1], p[2], 1.6f, 2.2f, 0.8f);
					}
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
				boolean alreadyLocal = (entry.entityId() == localId)
					&& isLocalSpoonDebrisAlreadySpawned(System.nanoTime());
				if (!wasPopped && !state.spoonDebrisSpawned) {
					state.spoonDebrisSpawned = true;
					if (!alreadyLocal) {
						spawnSpoonDebrisForEntityId(entry.entityId(), state.grenadeId);
					}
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
		// For the local player, NEVER fall through to lagged server ENTITY_GRENADE_STATES (echo race on throw/cancel!).
		if (isLocal) {
			if (localGrenadeId == null || localGrenadePhase == GrenadeAnimPhase.IDLE
				|| localGrenadePhase == GrenadeAnimPhase.THROW_FOLLOW_THROUGH
				|| localGrenadeReinsertStow) {
				return GrenadeHandPose.IDLE;
			}
			float smoothPull = localGrenadePinPullProgressSmooth01();
			boolean pinOut = localGrenadePhase != GrenadeAnimPhase.PIN_REINSERTING || smoothPull > 0.02f;
			return new GrenadeHandPose(pinOut, smoothPull, localGrenadeSpoonPopped);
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
		long nowNs = System.nanoTime();
		boolean localDown = isLocalFpvGogglesLowered()
			|| Sector0ClientMod.worldState().peerUavVisual(localId).map(PeerUavVisualEntry::gogglesDown).orElse(false);
		if (!isGogglesRenderDriven(localId, nowNs)) {
			stepGogglesSmoothPitch(localId, localDown, dtSeconds);
		}
		for (PeerUavVisualEntry peer : Sector0ClientMod.worldState().peerUavVisuals()) {
			if (peer.entityId() != localId && !isGogglesRenderDriven(peer.entityId(), nowNs)) {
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
		boolean[] hidden = new boolean[bones.size()];
		Map<String, BoneMotion> safeMotions = motions == null ? Map.of() : motions;

		for (int i = 0; i < bones.size(); i++) {
			resolveBoneRecursive(i, geo, bones, safeMotions, visiting, hidden, cache);
		}
		Map<String, Matrix4f> out = new LinkedHashMap<>(bones.size());
		for (int i = 0; i < bones.size(); i++) {
			if (!hidden[i] && cache[i] != null) {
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
		boolean[] hidden,
		Matrix4f[] cache
	) {
		if (hidden[idx]) {
			return null;
		}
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
				Matrix4f resolved = resolveBoneRecursive(parentIdx, geo, bones, motions, visiting, hidden, cache);
				if (hidden[parentIdx]) {
					visiting[idx] = false;
					hidden[idx] = true;
					return null;
				}
				if (resolved != null) {
					parentMat = resolved;
				}
			}
		}
		visiting[idx] = false;

		BoneMotion motion = motions.getOrDefault(bone.name(), BoneMotion.ZERO);
		float sx = Float.isFinite(motion.scaleX()) ? motion.scaleX() : 1.0f;
		float sy = Float.isFinite(motion.scaleY()) ? motion.scaleY() : 1.0f;
		float sz = Float.isFinite(motion.scaleZ()) ? motion.scaleZ() : 1.0f;
		if (sx <= 0.001f || sy <= 0.001f || sz <= 0.001f) {
			hidden[idx] = true;
			return null;
		}
		Quaternionf liveRot = new Quaternionf()
			.rotationZYX(motion.rotZRad(), motion.rotYRad(), motion.rotXRad());
		Quaternionf totalRot = liveRot.mul(bone.restRotationQuat());
		float[] pivot = bone.pivot();
		Matrix4f local = new Matrix4f()
			.translation(pivot[0] + motion.dx(), pivot[1] + motion.dy(), pivot[2] + motion.dz())
			.rotate(totalRot)
			.scale(sx, sy, sz)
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
	private static long lastMedAnimStepNs;

	/**
	 * Advances medical-use and provision animations unconditionally once per live render frame so
	 * opening MedicalInspection/BlisterPack/SyringeDose/MagPacking screens never freezes hands in Pass A.
	 */
	public static void stepMedicalAndProvisionAnimationsUnconditional(Minecraft mc) {
		if (mc == null || mc.level == null || mc.isPaused()) {
			return;
		}
		long frameNs = Sector0WorldRenderer.frameTimeNs();
		long nowNs = frameNs != 0L ? frameNs : System.nanoTime();
		if (lastMedAnimStepNs != 0L && Math.abs(nowNs - lastMedAnimStepNs) < 500_000L) {
			return;
		}
		lastMedAnimStepNs = nowNs;
		Sector0ClientMod.medicalUseAnimController().stepFrame();
		var provCtrl = Sector0ClientMod.provisionLoopController();
		if (provCtrl.isActive()) {
			provCtrl.stepRenderFrame(nowNs);
		}
	}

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
		stepMedicalAndProvisionAnimationsUnconditional(Minecraft.getInstance());
		var useAnim = Sector0ClientMod.medicalUseAnimController();
		var provCtrl = Sector0ClientMod.provisionLoopController();

		ItemStack mainStack = fph.mainHandItem == null ? ItemStack.EMPTY : fph.mainHandItem;
		ItemStack offStack = fph.offHandItem == null ? ItemStack.EMPTY : fph.offHandItem;
		Minecraft mc = Minecraft.getInstance();
		boolean unified1P = mc != null && mc.player != null
			&& com.sector0.client.render.ArticulatedPlayerRenderer.isUnifiedFirstPersonBodyActive(
				mc.player, Sector0ClientMod.worldState()
			);
		if (unified1P) {
			// Unified 1P = 3P body owns empty hands, ALL gear actions (on-chest vest/plate/backpack/helmet),
			// parkour, and ALL 66 non-firearm Sector-0 items directly in Pass A (zero detached client arms!).
			if (GearWorldRenderer.isActiveGearAnimationOrOpenBackpack()
				|| Sector0ClientMod.parkourController().isActive()) {
				Sector0ClientMod.weaponClientState().clearProjectedOcularLens();
				return;
			}
			// Use the live selected hotbar stack (NOT vanilla ItemInHandRenderer's stale decaying fph.mainHandItem)
			// so finishing PUT_AWAY never pops the old rifle back upright for ~1 s while vanilla handHeight resets!
			ItemStack liveMainStack = mc.player.getMainHandItem();
			if (!ItemStack.isSameItemSameComponents(liveMainStack, mainStack)) {
				fph.mainHandItem = liveMainStack;
			}
			String liveMainId = EquipmentAssetRegistry.resolveHeldItemId(liveMainStack).orElse(null);
			if (WeaponAssetRegistry.isWeaponId(liveMainId)) {
				WeaponWorldRenderer.submitFirstPersonWeapon(partialTicks, poseStack, collector, playerState, fph);
				return;
			}
			Sector0ClientMod.weaponClientState().clearProjectedOcularLens();
			if (!com.sector0.client.render.ArticulatedPlayerRenderer.isLocalHoldingVanillaOnlyItem(
				mc.player, Sector0ClientMod.weaponClientState(), false
			)) {
				return;
			}
			vanillaRenderer.submitHandsWithItems(partialTicks, poseStack, collector, playerState, fph);
			return;
		}

		if (GearWorldRenderer.shouldHandleFirstPersonGear(mainStack, offStack)) {
			GearWorldRenderer.submitFirstPersonGear(partialTicks, poseStack, collector, playerState, fph);
			return;
		}
		if (WeaponWorldRenderer.shouldHandleFirstPerson(mainStack, offStack)) {
			WeaponWorldRenderer.submitFirstPersonWeapon(partialTicks, poseStack, collector, playerState, fph);
			return;
		}
		boolean activeMedUseAnim = useAnim.isActive()
			&& MedicalAssetRegistry.isMedicalOrProvision(useAnim.itemId());
		boolean activeProvAnim = !activeMedUseAnim && provCtrl.isActive()
			&& MedicalAssetRegistry.isProvisionItem(provCtrl.itemId());
		String rawMainId = EquipmentAssetRegistry.resolveHeldItemId(mainStack).orElse(null);
		String rawOffId = EquipmentAssetRegistry.resolveHeldItemId(offStack).orElse(null);
		String mainId = EquipmentAssetRegistry.isSector0ItemId(rawMainId) ? rawMainId : null;
		String offId = EquipmentAssetRegistry.isSector0ItemId(rawOffId) ? rawOffId : null;
		boolean hasMedMain = MedicalAssetRegistry.isMedicalOrProvision(rawMainId);
		boolean hasMedOff = MedicalAssetRegistry.isMedicalOrProvision(rawOffId);
		boolean mainStandaloneWeaponProp = WeaponAssetRegistry.isFirearmRelatedItem(rawMainId) && !WeaponAssetRegistry.isWeaponId(rawMainId);
		boolean offStandaloneWeaponProp = WeaponAssetRegistry.isFirearmRelatedItem(rawOffId) && !WeaponAssetRegistry.isWeaponId(rawOffId);
		EquipmentActionKind activeEquipAct = activeLocalEquipmentActionKind();
		boolean activeEquipFollowThrough = activeEquipAct != EquipmentActionKind.NONE
			&& activeEquipAct != EquipmentActionKind.RADIO_KNOB_CLICK
			&& activeEquipAct != EquipmentActionKind.SWITCH_TOGGLE;
		boolean activeGrenadeAnim = localGrenadePhase != GrenadeAnimPhase.IDLE
			&& EquipmentAssetRegistry.isGrenadeItemId(localGrenadeId)
			&& (!localGrenadeReinsertStow
				|| (localGrenadeInOffHand
					? (offStack.isEmpty() || EquipmentAssetRegistry.isGrenadeItemId(offId))
					: (mainStack.isEmpty() || EquipmentAssetRegistry.isGrenadeItemId(mainId))));
		if (mainId == null && offId == null && !hasMedMain && !hasMedOff && !mainStandaloneWeaponProp && !offStandaloneWeaponProp
			&& !activeMedUseAnim && !activeProvAnim && !activeGrenadeAnim && !activeEquipFollowThrough) {
			vanillaRenderer.submitHandsWithItems(partialTicks, poseStack, collector, playerState, fph);
			return;
		}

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

		if (activeEquipFollowThrough && twoHandedId == null && !activeMedUseAnim && !activeProvAnim && !activeGrenadeAnim) {
			submitFirstPersonEquipmentFollowThrough(
				activeEquipAct, activeLocalEquipmentActionProgress01(),
				poseStack, collector, avatarState, skinTex, packedLight
			);
			poseStack.popPose();
			return;
		}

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
			ItemStack animStack = useAnim.itemId().equals(rawMainId) ? mainStack
				: (useAnim.itemId().equals(rawOffId) ? offStack : ItemStack.EMPTY);
			submitFirstPersonMedicalHand(
				poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
				avatarState.mainArm, useAnim.itemId(), animStack, 0.0f, 0.0f, nowMs
			);
			poseStack.popPose();
			return;
		}
		if (activeProvAnim) {
			ItemStack provStack = provCtrl.itemId().equals(rawMainId) ? mainStack : ItemStack.EMPTY;
			submitFirstPersonProvision(
				poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
				avatarState.mainArm, provCtrl.itemId(), provStack, provCtrl, nowMs
			);
			poseStack.popPose();
			return;
		}

		if (activeGrenadeAnim) {
			HumanoidArm grenadeArm = localGrenadeInOffHand ? avatarState.mainArm.getOpposite() : avatarState.mainArm;
			submitFirstPersonGrenadeHand(
				localGrenadeId, poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
				grenadeArm, 0.0f, 0.0f, nowMs, true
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
					avatarState.mainArm, rawMainId, mainStack, equipProgress, swing, nowMs
				);
			} else if (mainStandaloneWeaponProp) {
				WeaponWorldRenderer.submitFirstPersonStandalonePropHand(
					poseStack, collector, avatarState, skinTex, packedLight,
					avatarState.mainArm, rawMainId, mainStack, equipProgress,
					Sector0ClientMod.weaponClientState()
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
					avatarState.mainArm.getOpposite(), rawOffId, offStack, equipProgress, swing, nowMs
				);
			} else if (offStandaloneWeaponProp) {
				WeaponWorldRenderer.submitFirstPersonStandalonePropHand(
					poseStack, collector, avatarState, skinTex, packedLight,
					avatarState.mainArm.getOpposite(), rawOffId, offStack, equipProgress,
					Sector0ClientMod.weaponClientState()
				);
			}
		}
		poseStack.popPose();

		// Preserve vanilla rendering ONLY for an opposite hand holding an unrelated non-Sector-0/non-medical/non-weapon item.
		boolean needVanillaMain = mainId == null && !hasMedMain && !mainStandaloneWeaponProp && !mainStack.isEmpty()
			&& (fph.handRenderSelection == null || fph.handRenderSelection.renderMainHand);
		boolean needVanillaOff = offId == null && !hasMedOff && !offStandaloneWeaponProp && !offStack.isEmpty()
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

	public static GeoBounds computeBatteryPackBounds() {
		return BATTERY_PACK_BOUNDS;
	}

	public static GeoBounds computeGeoModelBounds(GeoModel model) {
		return computeGeoModelBounds(model, EquipmentAssetRegistry.EQUIPMENT_UNITS_PER_METER, Map.of());
	}

	public static GeoBounds computeGeoModelBounds(GeoModel model, Map<String, BoneMotion> boneMotions) {
		return computeGeoModelBounds(model, EquipmentAssetRegistry.EQUIPMENT_UNITS_PER_METER, boneMotions);
	}

	/**
	 * Computes the exact AABB in rendered model meters (after {@code diag(-1/u, 1/u, 1/u)} and all
	 * bone pivots, rest rotations, and live {@link BoneMotion} transforms). Static rest poses are cached.
	 */
	public static GeoBounds computeGeoModelBounds(
		GeoModel model,
		float unitsPerMeter,
		Map<String, BoneMotion> boneMotions
	) {
		if (model == null) {
			return GeoBounds.ZERO;
		}
		float safeUnits = Float.isFinite(unitsPerMeter) && unitsPerMeter > 0.0f
			? unitsPerMeter
			: EquipmentAssetRegistry.EQUIPMENT_UNITS_PER_METER;
		if (boneMotions == null || boneMotions.isEmpty()) {
			String key = model.identifier() + "|" + safeUnits;
			return GEO_BOUNDS_CACHE.computeIfAbsent(
				key, ignored -> computeGeoModelBoundsUncached(model, safeUnits, Map.of())
			);
		}
		return computeGeoModelBoundsUncached(model, safeUnits, boneMotions);
	}

	private static GeoBounds computeGeoModelBoundsUncached(
		GeoModel model,
		float unitsPerMeter,
		Map<String, BoneMotion> boneMotions
	) {
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(model, unitsPerMeter, boneMotions);
		float minX = Float.POSITIVE_INFINITY, minY = Float.POSITIVE_INFINITY, minZ = Float.POSITIVE_INFINITY;
		float maxX = Float.NEGATIVE_INFINITY, maxY = Float.NEGATIVE_INFINITY, maxZ = Float.NEGATIVE_INFINITY;
		Vector3f p = new Vector3f();
		for (GeoBone bone : model.bones()) {
			Matrix4f bm = boneMats.get(bone.name());
			if (bm == null || bone.quads().isEmpty()) {
				continue;
			}
			for (BakedQuad q : bone.quads()) {
				for (BakedVertex v : q.vertices()) {
					bm.transformPosition(p.set(v.x(), v.y(), v.z()));
					if (p.x < minX) minX = p.x;
					if (p.y < minY) minY = p.y;
					if (p.z < minZ) minZ = p.z;
					if (p.x > maxX) maxX = p.x;
					if (p.y > maxY) maxY = p.y;
					if (p.z > maxZ) maxZ = p.z;
				}
			}
		}
		if (!Float.isFinite(minX)) {
			return GeoBounds.ZERO;
		}
		return new GeoBounds(minX, minY, minZ, maxX, maxY, maxZ);
	}

	private static GeoBounds resolveCachedFirstPersonBounds(String itemId, GeoModel geo, float unitsPerMeter) {
		if (geo == null) {
			return GeoBounds.ZERO;
		}
		if (EquipmentAssetRegistry.ID_MAVIC_3T.equals(itemId)) {
			float safeUnits = Float.isFinite(unitsPerMeter) && unitsPerMeter > 0.0f
				? unitsPerMeter
				: EquipmentAssetRegistry.EQUIPMENT_UNITS_PER_METER;
			String key = geo.identifier() + "|folded|" + safeUnits;
			return GEO_BOUNDS_CACHE.computeIfAbsent(
				key, ignored -> computeGeoModelBoundsUncached(geo, safeUnits, UavWorldRenderer.computeMavicArmMotions(1.0f))
			);
		}
		return computeGeoModelBounds(geo, unitsPerMeter, Map.of());
	}

	private static GeoBounds resolveFirstPersonBoundsById(String itemId) {
		if (EquipmentAssetRegistry.ID_UAV_BATTERY.equals(itemId)) {
			return BATTERY_PACK_BOUNDS;
		}
		if (EquipmentAssetRegistry.isSupportedEquipmentModelId(itemId)) {
			EquipmentAssets eq = Sector0ClientMod.equipmentAssetRegistry().tryGet(itemId).orElse(null);
			if (eq != null) {
				return resolveCachedFirstPersonBounds(itemId, eq.geo(), eq.unitsPerMeter());
			}
		}
		UavAssets uav = Sector0ClientMod.uavAssetRegistry().tryGet(itemId).orElse(null);
		if (uav != null) {
			return resolveCachedFirstPersonBounds(itemId, uav.geo(), uav.unitsPerMeter());
		}
		OrdnanceAssets ord = OrdnanceAssetRegistry.shared().tryGet(itemId).orElse(null);
		if (ord != null) {
			return resolveCachedFirstPersonBounds(itemId, ord.geo(), ord.meta().unitsPerMeter());
		}
		return GeoBounds.ZERO;
	}

	/**
	 * Resolves the centroid-centered 1st-person pose and model-space 2-point IK grip anchors
	 * for every two-handed UAV/controller/launcher/EW dome and every single-hand drone part/equipment item.
	 */
	public static FirstPersonItemFraming computeFirstPersonItemFraming(String itemId, GeoBounds bounds) {
		GeoBounds b = bounds != null ? bounds : GeoBounds.ZERO;
		if (itemId == null) {
			return new FirstPersonItemFraming(
				0.30f, -0.22f, -0.60f, 12.0f, 162.0f, -8.0f, 0.45f, 0.35f, false,
				null, new Vector3f(b.centerX(), b.centerY(), b.centerZ()), 0.0f, 16.0f, 0.62f
			);
		}
		// Under yaw ~ 140..180 deg, model +X maps to screen-LEFT (view -X) and model -X maps to screen-RIGHT (view +X).
		return switch (itemId) {
			case EquipmentAssetRegistry.ID_MAVIC_3T -> new FirstPersonItemFraming(
				0.0f, -0.21f, -0.70f, 20.0f, 155.0f, 0.0f, 0.42f, 0.4f, true,
				new Vector3f(0.185f, 0.055f, 0.035f), new Vector3f(-0.165f, 0.055f, -0.010f),
				-14.0f, 14.0f, 0.44f
			);
			case EquipmentAssetRegistry.ID_FPV_QUAD_10 -> new FirstPersonItemFraming(
				0.0f, -0.19f, -0.76f, 20.0f, 155.0f, 0.0f, 0.30f, 0.4f, true,
				new Vector3f(0.340f, 0.060f, 0.020f), new Vector3f(-0.340f, 0.060f, 0.020f),
				-14.0f, 14.0f, 0.44f
			);
			case EquipmentAssetRegistry.ID_RQ20_PUMA -> new FirstPersonItemFraming(
				0.0f, -0.22f, -0.82f, 18.0f, 140.0f, 0.0f, 0.22f, 0.4f, true,
				new Vector3f(0.200f, -0.130f, -0.340f), new Vector3f(-0.160f, -0.130f, 0.320f),
				-16.0f, 16.0f, 0.44f
			);
			case EquipmentAssetRegistry.ID_SHAHED_136 -> new FirstPersonItemFraming(
				0.0f, -0.23f, -0.84f, 18.0f, 140.0f, 0.0f, 0.16f, 0.4f, true,
				new Vector3f(0.520f, -0.200f, -0.220f), new Vector3f(-0.520f, -0.200f, 0.260f),
				-16.0f, 16.0f, 0.44f
			);
			case EquipmentAssetRegistry.ID_LANCET_3 -> new FirstPersonItemFraming(
				0.0f, -0.22f, -0.80f, 16.0f, 140.0f, 0.0f, 0.24f, 0.4f, true,
				new Vector3f(0.320f, -0.445f, -0.180f), new Vector3f(-0.280f, -0.435f, 0.460f),
				-16.0f, 16.0f, 0.44f
			);
			case EquipmentAssetRegistry.ID_SHAHED_LAUNCHER_RAIL -> new FirstPersonItemFraming(
				0.0f, -0.25f, -0.84f, 12.0f, 142.0f, 0.0f, 0.13f, 0.4f, true,
				new Vector3f(0.850f, 0.500f, -0.350f), new Vector3f(-0.820f, 0.500f, 0.350f),
				-16.0f, 16.0f, 0.46f
			);
			case EquipmentAssetRegistry.ID_LANCET_3_CATAPULT -> new FirstPersonItemFraming(
				0.0f, -0.24f, -0.82f, 12.0f, 142.0f, 0.0f, 0.21f, 0.4f, true,
				new Vector3f(0.450f, 0.500f, -0.400f), new Vector3f(-0.450f, 0.500f, 0.250f),
				-16.0f, 16.0f, 0.46f
			);
			case EquipmentAssetRegistry.ID_FPV_CONTROLLER -> new FirstPersonItemFraming(
				0.0f, -0.145f, -0.64f, -22.0f, 180.0f, 0.0f, 0.52f, 0.5f, true,
				new Vector3f(0.320f, 0.175f, 0.030f), new Vector3f(-0.320f, 0.175f, 0.030f),
				-12.0f, 12.0f, 0.48f
			);
			case EquipmentAssetRegistry.ID_MAVIC_RC -> new FirstPersonItemFraming(
				0.0f, -0.145f, -0.64f, -22.0f, 180.0f, 0.0f, 0.50f, 0.5f, true,
				new Vector3f(0.335f, 0.180f, 0.025f), new Vector3f(-0.335f, 0.180f, 0.025f),
				-12.0f, 12.0f, 0.48f
			);
			case EquipmentAssetRegistry.ID_UAV_TABLET -> new FirstPersonItemFraming(
				0.0f, -0.14f, -0.66f, -20.0f, 180.0f, 0.0f, 0.46f, 0.5f, true,
				new Vector3f(0.365f, 0.245f, 0.018f), new Vector3f(-0.365f, 0.245f, 0.018f),
				-10.0f, 10.0f, 0.48f
			);
			case EquipmentAssetRegistry.ID_EW_JAMMER_DOME -> new FirstPersonItemFraming(
				0.0f, -0.15f, -0.70f, 16.0f, 180.0f, 0.0f, 0.50f, 1.0f, true,
				new Vector3f(0.275f, 0.130f, 0.010f), new Vector3f(-0.275f, 0.130f, 0.010f),
				-14.0f, 14.0f, 0.48f
			);
			// Single-hand drone parts & equipment (right-hand canonical pose; mirrored for left hand via sideSign).
			case EquipmentAssetRegistry.ID_PG7VL_WARHEAD -> new FirstPersonItemFraming(
				0.30f, -0.22f, -0.60f, 22.0f, 32.0f, -10.0f, 0.46f, 0.35f, false,
				null, new Vector3f(0.030f, -0.055f, 0.060f), 0.0f, 18.0f, 0.46f
			);
			case EquipmentAssetRegistry.ID_OG7V_WARHEAD -> new FirstPersonItemFraming(
				0.30f, -0.22f, -0.60f, 22.0f, 32.0f, -10.0f, 0.48f, 0.35f, false,
				null, new Vector3f(0.025f, -0.045f, 0.055f), 0.0f, 18.0f, 0.46f
			);
			case EquipmentAssetRegistry.ID_FIBER_SPOOL_MODULE -> new FirstPersonItemFraming(
				0.30f, -0.23f, -0.60f, 22.0f, 30.0f, -8.0f, 0.66f, 0.35f, false,
				null, new Vector3f(0.038f, -0.060f, 0.050f), 0.0f, 16.0f, 0.46f
			);
			case EquipmentAssetRegistry.ID_VOG_17_DROP -> new FirstPersonItemFraming(
				0.28f, -0.17f, -0.58f, 10.0f, 162.0f, -8.0f, 0.46f, 0.35f, false,
				null, new Vector3f(-0.045f, 0.155f, 0.025f), 0.0f, 16.0f, 0.44f
			);
			case EquipmentAssetRegistry.ID_HEDP_DROP_MUN -> new FirstPersonItemFraming(
				0.28f, -0.17f, -0.58f, 10.0f, 162.0f, -8.0f, 0.44f, 0.35f, false,
				null, new Vector3f(-0.050f, 0.175f, 0.030f), 0.0f, 16.0f, 0.44f
			);
			case EquipmentAssetRegistry.ID_UAV_BATTERY -> new FirstPersonItemFraming(
				0.30f, -0.20f, -0.62f, 20.0f, -28.0f, -8.0f, 1.05f, 0.35f, false,
				null, new Vector3f(0.045f, 0.005f, 0.035f), 0.0f, 16.0f, 0.44f
			);
			case EquipmentAssetRegistry.ID_FPV_GOGGLES -> new FirstPersonItemFraming(
				0.30f, -0.21f, -0.64f, -10.0f, 144.0f, -6.0f, 0.44f, 0.35f, false,
				null, new Vector3f(-0.265f, 0.165f, 0.015f), 0.0f, 14.0f, 0.46f
			);
			case EquipmentAssetRegistry.ID_TACTICAL_RADIO -> new FirstPersonItemFraming(
				0.27f, -0.165f, -0.56f, 6.0f, 160.0f, -6.0f, 0.46f, 0.35f, false,
				null, new Vector3f(-0.088f, 0.145f, 0.024f), 0.0f, 16.0f, 0.48f
			);
			default -> {
				boolean is2h = EquipmentAssetRegistry.isTwoHandedItemId(itemId);
				float span = Math.max(0.15f, b.maxSpan());
				float autoScale = Math.clamp((is2h ? 0.32f : 0.26f) / span, 0.12f, 1.20f);
				if (is2h) {
					yield new FirstPersonItemFraming(
						0.0f, -0.22f, -0.72f, 16.0f, 160.0f, 0.0f, autoScale, 0.4f, true,
						new Vector3f(b.centerX() + b.halfSpanX() * 0.85f, b.centerY(), b.centerZ()),
						new Vector3f(b.centerX() - b.halfSpanX() * 0.85f, b.centerY(), b.centerZ()),
						-14.0f, 14.0f, 0.44f
					);
				}
				yield new FirstPersonItemFraming(
					0.30f, -0.22f, -0.60f, 12.0f, 162.0f, -8.0f, autoScale, 0.35f, false,
					null, new Vector3f(b.centerX(), b.centerY() - b.halfSpanY() * 0.35f, b.centerZ()),
					0.0f, 16.0f, 0.44f
				);
			}
		};
	}

	public static Matrix4f computeFirstPersonItemMatrix(
		FirstPersonItemFraming framing,
		GeoBounds bounds,
		float sideSign
	) {
		return buildFirstPersonItemMatrix(framing, bounds, sideSign, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f);
	}

	private static Matrix4f buildFirstPersonItemMatrix(
		FirstPersonItemFraming framing,
		GeoBounds bounds,
		float sideSign,
		float offsetX,
		float offsetY,
		float offsetZ,
		float extraPitchDeg,
		float extraYawDeg,
		float extraRollDeg
	) {
		GeoBounds b = bounds != null ? bounds : GeoBounds.ZERO;
		float sign = framing.twoHanded() ? 1.0f : (sideSign < 0.0f ? -1.0f : 1.0f);
		float tx = sign * framing.baseX() + offsetX;
		float ty = framing.baseY() + offsetY;
		float tz = framing.baseZ() + offsetZ;
		float pitch = framing.pitchDeg() + extraPitchDeg;
		float yaw = sign * framing.yawDeg() + extraYawDeg;
		float roll = sign * framing.rollDeg() + extraRollDeg;
		float s = framing.scale();
		return new Matrix4f()
			.translate(tx, ty, tz)
			.rotateX((float) Math.toRadians(pitch))
			.rotateY((float) Math.toRadians(yaw))
			.rotateZ((float) Math.toRadians(roll))
			.scale(s, s, s)
			.translate(-b.centerX(), -b.centerY(), -b.centerZ());
	}

	private static void applyFirstPersonItemPoseStack(
		PoseStack poseStack,
		FirstPersonItemFraming framing,
		GeoBounds bounds,
		float sideSign,
		float offsetX,
		float offsetY,
		float offsetZ,
		float extraPitchDeg,
		float extraYawDeg,
		float extraRollDeg
	) {
		GeoBounds b = bounds != null ? bounds : GeoBounds.ZERO;
		float sign = framing.twoHanded() ? 1.0f : (sideSign < 0.0f ? -1.0f : 1.0f);
		poseStack.translate(sign * framing.baseX() + offsetX, framing.baseY() + offsetY, framing.baseZ() + offsetZ);
		poseStack.rotateDegrees(Axis.XP, framing.pitchDeg() + extraPitchDeg);
		poseStack.rotateDegrees(Axis.YP, sign * framing.yawDeg() + extraYawDeg);
		poseStack.rotateDegrees(Axis.ZP, sign * framing.rollDeg() + extraRollDeg);
		poseStack.scale(framing.scale(), framing.scale(), framing.scale());
		poseStack.translate(-b.centerX(), -b.centerY(), -b.centerZ());
	}

	/**
	 * Transforms the item's model-space grip anchor through {@code itemMatrix} into 1st-person view space.
	 * For single-hand items held in the left hand ({@code sideSign < 0}), mirrors model X around {@code bounds.centerX()}
	 * to match the mirrored yaw/roll pose.
	 */
	public static Vector3f computeFirstPersonGripViewPos(
		FirstPersonItemFraming framing,
		GeoBounds bounds,
		Matrix4f itemMatrix,
		boolean rightHand,
		float sideSign
	) {
		GeoBounds b = bounds != null ? bounds : GeoBounds.ZERO;
		Vector3f anchor;
		if (framing.twoHanded()) {
			Vector3f src = rightHand ? framing.rightGripModelM() : framing.leftGripModelM();
			anchor = src != null ? new Vector3f(src) : new Vector3f(b.centerX(), b.centerY(), b.centerZ());
		} else {
			Vector3f src = framing.rightGripModelM();
			anchor = src != null ? new Vector3f(src) : new Vector3f(b.centerX(), b.centerY(), b.centerZ());
			if (sideSign < 0.0f) {
				anchor.x = 2.0f * b.centerX() - anchor.x;
			}
		}
		return itemMatrix.transformPosition(anchor);
	}

	/**
	 * Offsets the arm centerline outward, downward, and slightly back from the model contact point
	 * by the hand half-thickness so the blocky Minecraft forearm cradles the item from outside/underneath
	 * instead of piercing through wings, frames, or slender ordnance bodies.
	 */
	public static Vector3f computeFirstPersonArmFistPos(
		FirstPersonItemFraming framing,
		GeoBounds bounds,
		Matrix4f itemMatrix,
		boolean rightHand,
		float sideSign
	) {
		Vector3f contact = computeFirstPersonGripViewPos(framing, bounds, itemMatrix, rightHand, sideSign);
		float armHalfWidth = 0.125f * framing.armScale();
		if (framing.twoHanded()) {
			float handSign = rightHand ? 1.0f : -1.0f;
			return contact.add(handSign * armHalfWidth * 0.64f, -armHalfWidth * 1.02f, 0.018f);
		}
		float handSign = sideSign < 0.0f ? -1.0f : 1.0f;
		return contact.add(handSign * armHalfWidth * 0.68f, -armHalfWidth * 0.68f, 0.022f);
	}

	/**
	 * Extends a 2-segment forearm wrist joint forward by the blocky hand's knuckle reach (~4.5 cm)
	 * along the forearm approach axis so the flat wrist end-cap hugs exterior item rims with zero air gap.
	 */
	private static Vector3f extendFistTipTowardGrip(Vector3f shoulder, Vector3f wrist, float reachM) {
		Vector3f dir = new Vector3f(wrist).sub(shoulder);
		if (dir.lengthSquared() < 1e-6f) {
			return new Vector3f(wrist);
		}
		return new Vector3f(wrist).fma(reachM, dir.normalize());
	}

	/**
	 * Projects the 1st-person left or right hand IK grip anchor into NDC {@code [ndcX, ndcY]}
	 * using the exact same centroid-centered model matrix as {@link #submitFirstPersonTwoHandedItem}.
	 */
	public static float[] computeTwoHandedWristNdc(
		String itemId,
		boolean rightHand,
		float fovDeg,
		float aspect
	) {
		GeoBounds bounds = resolveFirstPersonBoundsById(itemId);
		FirstPersonItemFraming framing = computeFirstPersonItemFraming(itemId, bounds);
		Matrix4f itemMat = computeFirstPersonItemMatrix(framing, bounds, 1.0f);
		Vector3f viewWrist = computeFirstPersonGripViewPos(framing, bounds, itemMat, rightHand, 1.0f);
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
		float breatheY = (float) Math.sin(tSec * 2.2) * 0.007f;
		float breatheRoll = (float) Math.cos(tSec * 1.6) * 0.85f;

		EquipmentAssets eqAssets = null;
		UavAssets uavAssets = null;
		GeoBounds bounds;
		if (EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(itemId)
			|| EquipmentAssetRegistry.isSupportedEquipmentModelId(itemId)) {
			eqAssets = Sector0ClientMod.equipmentAssetRegistry().tryGet(itemId).orElse(null);
			bounds = eqAssets != null
				? resolveCachedFirstPersonBounds(itemId, eqAssets.geo(), eqAssets.unitsPerMeter())
				: GeoBounds.ZERO;
		} else {
			uavAssets = Sector0ClientMod.uavAssetRegistry().tryGet(itemId).orElse(null);
			bounds = uavAssets != null
				? resolveCachedFirstPersonBounds(itemId, uavAssets.geo(), uavAssets.unitsPerMeter())
				: GeoBounds.ZERO;
		}

		FirstPersonItemFraming framing = computeFirstPersonItemFraming(itemId, bounds);
		EquipmentActionKind equipAct = activeLocalEquipmentActionKind();
		float equipActU = activeLocalEquipmentActionProgress01();
		float actX = 0.0f;
		float actY = 0.0f;
		float actZ = 0.0f;
		float actPitch = 0.0f;
		float actRoll = 0.0f;
		boolean switchClickLeft = false;
		if (equipAct == EquipmentActionKind.THROW_HEAVE) {
			float wind = smoothstep01(equipActU / 0.28f) * (1.0f - smoothstep01((equipActU - 0.28f) / 0.22f));
			float heave = smoothstep01((equipActU - 0.25f) / 0.35f) * (1.0f - smoothstep01((equipActU - 0.65f) / 0.35f));
			actY = -0.06f * wind + 0.12f * heave;
			actZ = 0.10f * wind - 0.22f * heave;
			actPitch = 14.0f * wind - 22.0f * heave;
		} else if (equipAct == EquipmentActionKind.PUMA_LAUNCH) {
			float lift = (float) Math.sin(Math.clamp(equipActU / 0.65f, 0.0f, 1.0f) * Math.PI);
			float push = smoothstep01((equipActU - 0.30f) / 0.35f) * (1.0f - smoothstep01((equipActU - 0.72f) / 0.28f));
			actY = 0.18f * lift;
			actZ = 0.08f * lift - 0.26f * push;
			actPitch = -16.0f * lift - 8.0f * push;
		} else if (equipAct == EquipmentActionKind.PLACE_MOUNT) {
			float dip = (float) Math.sin(equipActU * Math.PI);
			actY = -0.15f * dip;
			actZ = -0.16f * dip;
			actPitch = 20.0f * dip;
		} else if (equipAct == EquipmentActionKind.RECOVER_HOIST) {
			float lift = 1.0f - smoothstep01(equipActU);
			actY = -0.22f * lift;
			actZ = -0.14f * lift;
			actPitch = 14.0f * lift;
		} else if (equipAct == EquipmentActionKind.SWITCH_TOGGLE && EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(itemId)) {
			float dip = (float) Math.sin(equipActU * Math.PI);
			actY = -0.018f * dip;
			actRoll = 5.0f * dip;
			switchClickLeft = true;
		}
		float offsetY = -equipProgress * 0.72f + breatheY + actY;
		float extraRollDeg = breatheRoll * framing.breatheRollMul() + actRoll;
		Matrix4f itemMat = buildFirstPersonItemMatrix(
			framing, bounds, 1.0f, actX, offsetY, actZ, actPitch, 0.0f, extraRollDeg
		);

		// Drive both 2-segment bent-elbow arms cradling the model strictly outside bounds (zero wing/frame/screen piercing).
		Vector3f leftShoulder = new Vector3f(-0.56f, -0.66f - equipProgress * 0.28f, -0.16f);
		Vector3f rightShoulder = new Vector3f(0.56f, -0.66f - equipProgress * 0.28f, -0.16f);
		Vector3f leftFist = extendFistTipTowardGrip(
			leftShoulder, computeFirstPersonArmFistPos(framing, bounds, itemMat, false, 1.0f), 0.048f
		);
		Vector3f rightFist = extendFistTipTowardGrip(
			rightShoulder, computeFirstPersonArmFistPos(framing, bounds, itemMat, true, 1.0f), 0.048f
		);
		if (switchClickLeft) {
			float tap = (float) Math.sin(equipActU * Math.PI);
			Vector3f topSwitch = itemMat.transformPosition(new Vector3f(0.0f, bounds.maxY() + 0.02f, bounds.centerZ()));
			leftFist = lerpVec(leftFist, topSwitch.add(-0.03f, 0.01f, 0.02f), tap);
		}
		submitFirstPersonArmBetween(
			poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
			leftShoulder, leftFist, framing.leftTwistDeg(), framing.armScale(), false
		);
		submitFirstPersonArmBetween(
			poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
			rightShoulder, rightFist, framing.rightTwistDeg(), framing.armScale(), true
		);

		poseStack.pushPose();
		applyFirstPersonItemPoseStack(
			poseStack, framing, bounds, 1.0f, actX, offsetY, actZ, actPitch, 0.0f, extraRollDeg
		);

		if (EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(itemId)) {
			if (eqAssets != null) {
				Minecraft mc = Minecraft.getInstance();
				RadioClientState radioState = Sector0ClientMod.radioClientState();
				int localEntityId = mc != null && mc.player != null
					? mc.player.getId()
					: Sector0ClientMod.worldState().localPlayerEntityId();
				EwJammerEntry carried = radioState.carriedJammer(localEntityId).orElse(null);
				boolean active = carried != null && carried.active();
				int jamMode = carried != null ? carried.jamMode() : RadioClientState.JAM_MODE_UAV_ONLY;
				int ledArgb = ewJammerLedArgb(active, jamMode, false, nowMs);
				Map<String, Matrix4f> boneMats = resolveEquipmentBones(eqAssets.geo(), eqAssets.unitsPerMeter(), Map.of());
				submitEquipmentModel(poseStack, collector, eqAssets, boneMats, packedLight, 0xFFFFFFFF, "led_status", ledArgb, null, 0);
			}
			poseStack.popPose();
			return;
		}

		if (eqAssets != null) {
			Map<String, BoneMotion> motions = (EquipmentAssetRegistry.ID_FPV_CONTROLLER.equals(itemId)
				|| EquipmentAssetRegistry.ID_MAVIC_RC.equals(itemId))
				? buildControllerMotions(localStickLeftX, localStickLeftY, localStickRightX, localStickRightY)
				: Map.of();
			Map<String, Matrix4f> boneMats = resolveEquipmentBones(eqAssets.geo(), eqAssets.unitsPerMeter(), motions);
			submitGeoEquipmentModel(
				poseStack, collector, eqAssets.geo(), eqAssets.textureId(), eqAssets.unitsPerMeter(),
				boneMats, Set.of(), packedLight, 0xFFFFFFFF, null, 0, "screen", 0xFFFFFFFF, true
			);
			poseStack.popPose();
			return;
		}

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
		float sideSign = arm == HumanoidArm.RIGHT ? 1.0f : -1.0f;
		float swingSqrt = Mth.sqrt(swingProgress);
		float swingSin = Mth.sin(swingProgress * (float) Math.PI);
		float swingSqrtSin = Mth.sin(swingSqrt * (float) Math.PI);

		if (EquipmentAssetRegistry.isGrenadeItemId(itemId)) {
			submitFirstPersonGrenadeHand(
				itemId, poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
				arm, equipProgress, swingProgress, nowMs, false
			);
			return;
		}

		double tSec = (nowMs & 0xFFFFFL) * 0.001;
		float breatheY = (float) Math.sin(tSec * 2.1) * 0.005f;
		float breatheRoll = (float) Math.cos(tSec * 1.5) * 0.65f;

		if (EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(itemId)) {
			submitFirstPersonTacticalRadioHand(
				poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight, arm,
				equipProgress, swingSin, swingSqrtSin, breatheY, breatheRoll, nowMs
			);
			return;
		}

		EquipmentAssets eqAssets = null;
		OrdnanceAssets ordAssets = null;
		GeoBounds bounds;
		if (EquipmentAssetRegistry.ID_UAV_BATTERY.equals(itemId)) {
			bounds = BATTERY_PACK_BOUNDS;
		} else if (EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(itemId)) {
			eqAssets = Sector0ClientMod.equipmentAssetRegistry().tryGet(itemId).orElse(null);
			if (eqAssets == null) {
				return;
			}
			bounds = resolveCachedFirstPersonBounds(itemId, eqAssets.geo(), eqAssets.unitsPerMeter());
		} else {
			ordAssets = OrdnanceAssetRegistry.shared().tryGet(itemId).orElse(null);
			if (ordAssets == null) {
				return;
			}
			bounds = resolveCachedFirstPersonBounds(itemId, ordAssets.geo(), ordAssets.meta().unitsPerMeter());
		}

		FirstPersonItemFraming framing = computeFirstPersonItemFraming(itemId, bounds);
		float offsetX = -sideSign * swingSqrtSin * 0.12f;
		float offsetY = -equipProgress * 0.55f + swingSin * 0.09f + breatheY;
		float offsetZ = -swingSqrtSin * 0.14f;
		float extraRollDeg = breatheRoll * framing.breatheRollMul();
		Matrix4f itemMat = buildFirstPersonItemMatrix(
			framing, bounds, sideSign, offsetX, offsetY, offsetZ, 0.0f, 0.0f, extraRollDeg
		);

		Vector3f shoulder = new Vector3f(sideSign * 0.62f, -0.74f - equipProgress * 0.25f, -0.24f);
		float reachM = (EquipmentAssetRegistry.ID_VOG_17_DROP.equals(itemId) || EquipmentAssetRegistry.ID_HEDP_DROP_MUN.equals(itemId))
			? 0.068f
			: 0.048f;
		Vector3f fist = extendFistTipTowardGrip(
			shoulder, computeFirstPersonArmFistPos(framing, bounds, itemMat, arm == HumanoidArm.RIGHT, sideSign), reachM
		);
		submitFirstPersonArmBetween(
			poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
			shoulder, fist, sideSign * framing.rightTwistDeg(), framing.armScale(), arm == HumanoidArm.RIGHT
		);

		poseStack.pushPose();
		applyFirstPersonItemPoseStack(
			poseStack, framing, bounds, sideSign, offsetX, offsetY, offsetZ, 0.0f, 0.0f, extraRollDeg
		);
		if (EquipmentAssetRegistry.ID_UAV_BATTERY.equals(itemId)) {
			submitBatteryPackMesh(poseStack, collector, packedLight);
		} else if (eqAssets != null) {
			Map<String, Matrix4f> boneMats = resolveEquipmentBones(eqAssets.geo(), eqAssets.unitsPerMeter(), Map.of());
			submitEquipmentModel(poseStack, collector, eqAssets, boneMats, packedLight, 0xFFFFFFFF, null, 0, null, 0);
		} else if (ordAssets != null) {
			Map<String, Matrix4f> boneMats = resolveEquipmentBones(ordAssets.geo(), ordAssets.meta().unitsPerMeter(), Map.of());
			submitGeoEquipmentModel(
				poseStack, collector, ordAssets.geo(), ordAssets.textureId(), ordAssets.meta().unitsPerMeter(),
				boneMats, Set.of(), packedLight, 0xFFFFFFFF, null, 0, null, 0, false
			);
		}
		poseStack.popPose();
	}

	private static float grenadeScaleFor(String grenadeId) {
		return EquipmentAssetRegistry.ID_F1_GRENADE.equals(grenadeId) ? 0.39f : 0.44f;
	}

	private static Vector3f grenadeCentroidModelM(String grenadeId) {
		return EquipmentAssetRegistry.ID_F1_GRENADE.equals(grenadeId)
			? new Vector3f(0.0f, 0.26f, 0.0f)
			: new Vector3f(0.0f, 0.22f, 0.0f);
	}

	private static Vector3f grenadePinSocketModelM(String grenadeId) {
		// Rest pivot of pin_ring in local X-mirrored meters (-pivotX/16, pivotY/16, pivotZ/16).
		return EquipmentAssetRegistry.ID_F1_GRENADE.equals(grenadeId)
			? new Vector3f(0.050f, 0.5125f, 0.0f)
			: new Vector3f(0.05625f, 0.41875f, 0.0f);
	}

	private static Vector3f grenadeBodyGripModelM(String grenadeId) {
		// Side of grenade body opposite pin_ring (spoon/palm side, -X_model).
		return EquipmentAssetRegistry.ID_F1_GRENADE.equals(grenadeId)
			? new Vector3f(-0.068f, 0.215f, 0.0f)
			: new Vector3f(-0.075f, 0.185f, 0.0f);
	}

	private static float grenadeYawDeg(float relYawDeg, float sideSign) {
		return sideSign > 0.0f ? (180.0f + relYawDeg) : (-relYawDeg);
	}

	private static Matrix4f buildGrenadeViewMatrix(
		Vector3f pos,
		float pitchDeg,
		float yawDeg,
		float rollDeg,
		float scale,
		Vector3f centroid
	) {
		return new Matrix4f()
			.translate(pos.x, pos.y, pos.z)
			.rotateX((float) Math.toRadians(pitchDeg))
			.rotateY((float) Math.toRadians(yawDeg))
			.rotateZ((float) Math.toRadians(rollDeg))
			.scale(scale, scale, scale)
			.translate(-centroid.x, -centroid.y, -centroid.z);
	}

	private static float easeInOutCubic(float u) {
		float c = Math.clamp(u, 0.0f, 1.0f);
		return c < 0.5f ? 4.0f * c * c * c : 1.0f - (float) Math.pow(-2.0f * c + 2.0f, 3.0) * 0.5f;
	}

	private static float easeOutCubic(float u) {
		float c = 1.0f - Math.clamp(u, 0.0f, 1.0f);
		return 1.0f - c * c * c;
	}

	private static float easeInCubic(float u) {
		float c = Math.clamp(u, 0.0f, 1.0f);
		return c * c * c;
	}

	private static float smoothstepRange(float edge0, float edge1, float x) {
		float u = Math.clamp((x - edge0) / Math.max(1e-5f, edge1 - edge0), 0.0f, 1.0f);
		return u * u * (3.0f - 2.0f * u);
	}

	private static float lerpf(float a, float b, float t) {
		return a + (b - a) * t;
	}

	private static Vector3f quadBezier(Vector3f p0, Vector3f p1, Vector3f p2, float u) {
		float omt = 1.0f - u;
		float a = omt * omt;
		float b = 2.0f * omt * u;
		float c = u * u;
		return new Vector3f(
			a * p0.x + b * p1.x + c * p2.x,
			a * p0.y + b * p1.y + c * p2.y,
			a * p0.z + b * p1.z + c * p2.z
		);
	}

	private static Vector3f computeGrenadeAdrenalineTremor(float timeS, boolean cooked, float phaseOffset, float weight) {
		if (weight <= 1e-5f || !Float.isFinite(timeS)) {
			return new Vector3f();
		}
		// Bounded multi-frequency continuous tremor (max 3D norm <= 0.0096m when cooked, <= 0.0066m uncooked).
		float ampXY = (cooked ? 0.0064f : 0.0044f) * weight;
		float ampZ = (cooked ? 0.0032f : 0.0022f) * weight;
		float sx = (float) (Math.sin(timeS * 13.7 + phaseOffset) * 0.55
			+ Math.sin(timeS * 21.3 + 1.1 + phaseOffset * 1.3) * 0.30
			+ Math.cos(timeS * 7.9 + 2.4 + phaseOffset * 0.7) * 0.15);
		float sy = (float) (Math.cos(timeS * 15.1 + 0.6 + phaseOffset) * 0.55
			+ Math.sin(timeS * 23.7 + 2.0 + phaseOffset * 1.1) * 0.30
			+ Math.sin(timeS * 8.3 + 1.4 + phaseOffset * 0.9) * 0.15);
		float sz = (float) (Math.sin(timeS * 11.3 + 1.9 + phaseOffset) * 0.50
			+ Math.cos(timeS * 19.1 + 0.5 + phaseOffset * 1.2) * 0.35
			+ Math.sin(timeS * 6.7 + 2.8 + phaseOffset * 0.6) * 0.15);
		return new Vector3f(sx * ampXY, sy * ampXY, sz * ampZ);
	}

	/**
	 * Computes the pure-math 1st-person 2-hand grenade pose across all 6 Option-1 animation phases
	 * for both {@code m67_frag_grenade} and {@code f1_frag_grenade} (supporting right- and left-handed arms).
	 */
	public static GrenadeFirstPersonPose computeGrenadePose(
		String grenadeId,
		GrenadeAnimPhase phase,
		float phaseT,
		float timeS,
		boolean cooked,
		boolean underhand,
		float sideSign
	) {
		return computeGrenadePose(grenadeId, phase, phaseT, timeS, cooked, underhand, sideSign, 1.0f, false);
	}

	public static GrenadeFirstPersonPose computeGrenadePose(
		String grenadeId,
		GrenadeAnimPhase phase,
		float phaseT,
		float timeS,
		boolean cooked,
		boolean underhand,
		float sideSign,
		float reinsertStartPull01,
		boolean reinsertStow
	) {
		GrenadeAnimPhase p = phase != null ? phase : GrenadeAnimPhase.IDLE;
		float s = sideSign < 0.0f ? -1.0f : 1.0f;
		float t = Float.isFinite(phaseT) ? Math.clamp(phaseT, 0.0f, 1.0f) : 0.0f;
		float safeTime = Float.isFinite(timeS) ? timeS : 0.0f;
		float startPull = Float.isFinite(reinsertStartPull01) ? Math.clamp(reinsertStartPull01, 0.0f, 1.0f) : 1.0f;

		float scale = grenadeScaleFor(grenadeId);
		Vector3f centroid = grenadeCentroidModelM(grenadeId);
		Vector3f pinSocket = grenadePinSocketModelM(grenadeId);
		Vector3f bodyGrip = grenadeBodyGripModelM(grenadeId);

		// Canonical anchor poses in view space (mirrored cleanly by sideSign s).
		float idleBreatheY = (float) Math.sin(safeTime * 2.1) * 0.004f;
		Vector3f idlePos = new Vector3f(0.30f * s, -0.26f + (p == GrenadeAnimPhase.IDLE ? idleBreatheY : 0.0f), -0.58f);
		float idlePitch = 8.0f;
		float idleRelYaw = 14.0f;
		float idleRoll = -6.0f * s;

		Vector3f armedPos = new Vector3f(0.15f * s, -0.16f, -0.52f);
		float armedPitch = cooked ? -8.0f : 6.0f;
		float armedRelYaw = 20.0f;
		float armedRoll = 10.0f * s;

		Vector3f offRestWrist = new Vector3f(-0.44f * s, -0.68f, -0.40f);
		Vector3f offHeldPinPos = new Vector3f(-0.14f * s, -0.17f, -0.50f);
		Vector3f offWristFromPin = new Vector3f(-0.042f * s, -0.036f, 0.026f);
		float offHeldPinPitch = 14.0f;
		float offHeldPinYaw = grenadeYawDeg(28.0f, s);
		float offHeldPinRoll = -24.0f * s;

		Vector3f overApexPos = new Vector3f(0.48f * s, 0.02f, -0.44f);
		float overApexPitch = -34.0f;
		float overApexRelYaw = -12.0f;
		float overApexRoll = -26.0f * s;

		Vector3f underApexPos = new Vector3f(0.32f * s, -0.40f, -0.46f);
		float underApexPitch = 30.0f;
		float underApexRelYaw = 6.0f;
		float underApexRoll = -8.0f * s;

		Vector3f mainShoulder = new Vector3f(0.62f * s, -0.74f, -0.24f);
		Vector3f offShoulder = new Vector3f(-0.62f * s, -0.74f, -0.24f);
		float mainTwist = 16.0f * s;
		float offTwist = -18.0f * s;

		// Tremor weight per phase (continuous across every boundary).
		float tremorWeight = switch (p) {
			case PIN_PULLING -> smoothstepRange(0.65f, 1.0f, t);
			case PIN_HELD -> 1.0f;
			case PIN_REINSERTING -> 1.0f - smoothstepRange(0.0f, 0.25f, t);
			case THROW_WINDUP -> 1.0f - smoothstepRange(0.0f, 0.30f, t);
			case IDLE, THROW_FOLLOW_THROUGH -> 0.0f;
		};
		Vector3f mainTremor = computeGrenadeAdrenalineTremor(safeTime, cooked, 0.0f, tremorWeight);
		Vector3f offTremor = computeGrenadeAdrenalineTremor(safeTime, cooked, 1.85f, tremorWeight);

		Vector3f gPos = new Vector3f(idlePos);
		float gPitch = idlePitch;
		float gYaw = grenadeYawDeg(idleRelYaw, s);
		float gRoll = idleRoll;
		boolean grenadeVisible = true;
		boolean spoonVisible = !cooked;

		switch (p) {
			case IDLE -> {
				// Base idle pose already set.
			}
			case PIN_PULLING -> {
				float raiseU = easeInOutCubic(Math.clamp(t / 0.55f, 0.0f, 1.0f));
				float popKick = (float) Math.sin(smoothstepRange(0.54f, 0.76f, t) * Math.PI) * 0.014f * s;
				gPos = lerpVec(idlePos, armedPos, raiseU).add(popKick, 0.0f, 0.0f).add(mainTremor);
				gPitch = lerpf(idlePitch, armedPitch, raiseU);
				gYaw = grenadeYawDeg(lerpf(idleRelYaw, armedRelYaw, raiseU), s);
				gRoll = lerpf(idleRoll, armedRoll, raiseU);
			}
			case PIN_HELD -> {
				gPos = new Vector3f(armedPos).add(mainTremor);
				gPitch = armedPitch;
				gYaw = grenadeYawDeg(armedRelYaw, s);
				gRoll = armedRoll;
			}
			case PIN_REINSERTING -> {
				float returnU = t <= 0.70f ? 0.0f : easeInOutCubic((t - 0.70f) / 0.30f);
				float stowY = reinsertStow ? (-0.34f * easeInCubic(returnU)) : 0.0f;
				gPos = lerpVec(armedPos, idlePos, returnU).add(0.0f, stowY, 0.0f).add(mainTremor);
				gPitch = lerpf(armedPitch, idlePitch, returnU);
				gYaw = grenadeYawDeg(lerpf(armedRelYaw, idleRelYaw, returnU), s);
				gRoll = lerpf(armedRoll, idleRoll, returnU);
			}
			case THROW_WINDUP -> {
				float u = easeInOutCubic(t);
				Vector3f targetPos = underhand ? underApexPos : overApexPos;
				float targetPitch = underhand ? underApexPitch : overApexPitch;
				float targetRelYaw = underhand ? underApexRelYaw : overApexRelYaw;
				float targetRoll = underhand ? underApexRoll : overApexRoll;
				gPos = lerpVec(armedPos, targetPos, u).add(mainTremor);
				gPitch = lerpf(armedPitch, targetPitch, u);
				gYaw = grenadeYawDeg(lerpf(armedRelYaw, targetRelYaw, u), s);
				gRoll = lerpf(armedRoll, targetRoll, u);
				if (!underhand) {
					mainShoulder.set(lerpf(0.62f * s, 0.68f * s, u), lerpf(-0.74f, -0.34f, u), lerpf(-0.24f, -0.14f, u));
					mainTwist = lerpf(16.0f * s, 28.0f * s, u);
				} else {
					mainTwist = lerpf(16.0f * s, 6.0f * s, u);
				}
			}
			case THROW_FOLLOW_THROUGH -> {
				grenadeVisible = false;
				spoonVisible = false;
				gPos = underhand ? new Vector3f(underApexPos) : new Vector3f(overApexPos);
				gPitch = underhand ? underApexPitch : overApexPitch;
				gYaw = grenadeYawDeg(underhand ? underApexRelYaw : overApexRelYaw, s);
				gRoll = underhand ? underApexRoll : overApexRoll;
			}
		}

		Matrix4f grenadeMat = buildGrenadeViewMatrix(gPos, gPitch, gYaw, gRoll, scale, centroid);
		Vector3f fuzeHeadViewPos = grenadeMat.transformPosition(new Vector3f(pinSocket));
		// Offset arm centerline outward, downward, and slightly back so the palm cradles the lower grenade body cleanly.
		Vector3f mainWrist = grenadeMat.transformPosition(new Vector3f(bodyGrip))
			.add(0.046f * s, -0.048f, 0.032f);

		if (p == GrenadeAnimPhase.THROW_FOLLOW_THROUGH) {
			float u = easeOutCubic(t);
			Vector3f startWrist = new Vector3f(mainWrist);
			if (!underhand) {
				Vector3f midCtrl = new Vector3f(0.14f * s, -0.14f, -0.96f);
				Vector3f endWrist = new Vector3f(-0.04f * s, -0.48f, -0.58f);
				mainWrist = quadBezier(startWrist, midCtrl, endWrist, u);
				mainShoulder.set(lerpf(0.68f * s, 0.62f * s, u), lerpf(-0.34f, -0.74f, u), lerpf(-0.14f, -0.24f, u));
				mainTwist = lerpf(28.0f * s, -14.0f * s, u);
			} else {
				Vector3f midCtrl = new Vector3f(0.24f * s, -0.12f, -0.84f);
				Vector3f endWrist = new Vector3f(0.18f * s, -0.34f, -0.64f);
				mainWrist = quadBezier(startWrist, midCtrl, endWrist, u);
				mainTwist = lerpf(6.0f * s, 18.0f * s, u);
			}
		}

		// Off-hand and independently tracked pin_ring choreography.
		Vector3f pinPos = new Vector3f(fuzeHeadViewPos);
		float pinPitch = gPitch;
		float pinYaw = gYaw;
		float pinRoll = gRoll;
		boolean pinVisible = true;
		Vector3f offWrist = new Vector3f(offRestWrist);
		boolean offHandVisible = false;

		switch (p) {
			case IDLE -> {
				offHandVisible = false;
				pinVisible = true;
			}
			case PIN_PULLING -> {
				offHandVisible = true;
				pinVisible = true;
				Vector3f seatedGripWrist = new Vector3f(fuzeHeadViewPos).add(offWristFromPin);
				Vector3f heldPinWithTremor = new Vector3f(offHeldPinPos).add(offTremor);
				if (t < 0.40f) {
					float u = easeOutCubic(t / 0.40f);
					offWrist = lerpVec(offRestWrist, seatedGripWrist, u);
				} else if (t < 0.55f) {
					float pullFrac = 0.06f * smoothstepRange(0.40f, 0.55f, t);
					pinPos = lerpVec(fuzeHeadViewPos, heldPinWithTremor, pullFrac);
					pinPitch = lerpf(gPitch, offHeldPinPitch, pullFrac);
					pinYaw = lerpf(gYaw, offHeldPinYaw, pullFrac);
					pinRoll = lerpf(gRoll, offHeldPinRoll, pullFrac);
					offWrist = new Vector3f(pinPos).add(offWristFromPin);
				} else {
					float pullFrac = lerpf(0.06f, 1.0f, easeInOutCubic((t - 0.55f) / 0.45f));
					pinPos = lerpVec(fuzeHeadViewPos, heldPinWithTremor, pullFrac);
					pinPitch = lerpf(gPitch, offHeldPinPitch, pullFrac);
					pinYaw = lerpf(gYaw, offHeldPinYaw, pullFrac);
					pinRoll = lerpf(gRoll, offHeldPinRoll, pullFrac);
					offWrist = new Vector3f(pinPos).add(offWristFromPin);
				}
			}
			case PIN_HELD -> {
				offHandVisible = true;
				pinVisible = true;
				pinPos = new Vector3f(offHeldPinPos).add(offTremor);
				pinPitch = offHeldPinPitch;
				pinYaw = offHeldPinYaw;
				pinRoll = offHeldPinRoll;
				offWrist = new Vector3f(pinPos).add(offWristFromPin);
			}
			case PIN_REINSERTING -> {
				offHandVisible = true;
				pinVisible = true;
				Vector3f heldPinWithTremor = new Vector3f(offHeldPinPos).add(offTremor);
				if (t <= 0.70f) {
					float u = easeInOutCubic(t / 0.70f);
					float pullFrac = startPull * (1.0f - u);
					pinPos = lerpVec(fuzeHeadViewPos, heldPinWithTremor, pullFrac);
					pinPitch = lerpf(gPitch, offHeldPinPitch, pullFrac);
					pinYaw = lerpf(gYaw, offHeldPinYaw, pullFrac);
					pinRoll = lerpf(gRoll, offHeldPinRoll, pullFrac);
					offWrist = new Vector3f(pinPos).add(offWristFromPin);
				} else {
					float u = easeInOutCubic((t - 0.70f) / 0.30f);
					Vector3f seatedGripWrist = new Vector3f(fuzeHeadViewPos).add(offWristFromPin);
					offWrist = lerpVec(seatedGripWrist, offRestWrist, u);
				}
			}
			case THROW_WINDUP -> {
				if (t <= 0.65f) {
					float uOff = easeInCubic(t / 0.65f);
					Vector3f startPin = new Vector3f(offHeldPinPos).add(offTremor);
					Vector3f startWrist = new Vector3f(startPin).add(offWristFromPin);
					offHandVisible = true;
					offWrist = lerpVec(startWrist, new Vector3f(-0.36f * s, -0.58f, -0.44f), uOff);
					float dropU = Math.clamp((t - 0.08f) / 0.57f, 0.0f, 1.0f);
					pinVisible = true;
					pinPos = new Vector3f(
						lerpf(startPin.x, -0.34f * s, dropU),
						startPin.y - 0.14f * dropU - 0.38f * dropU * dropU,
						lerpf(startPin.z, -0.46f, dropU)
					);
					pinPitch = offHeldPinPitch + 110.0f * dropU;
					pinYaw = offHeldPinYaw - 45.0f * s * dropU;
					pinRoll = offHeldPinRoll - 150.0f * s * dropU;
				} else {
					offHandVisible = false;
					pinVisible = false;
					pinPos = new Vector3f(-0.34f * s, -0.69f, -0.46f);
				}
			}
			case THROW_FOLLOW_THROUGH -> {
				offHandVisible = false;
				pinVisible = false;
				pinPos = new Vector3f(-0.34f * s, -0.69f, -0.46f);
			}
		}

		return new GrenadeFirstPersonPose(
			p,
			gPos, gPitch, gYaw, gRoll, scale,
			grenadeVisible, spoonVisible,
			fuzeHeadViewPos,
			pinPos, pinPitch, pinYaw, pinRoll, pinVisible,
			mainShoulder, mainWrist, mainTwist,
			offShoulder, offWrist, offTwist, offHandVisible,
			mainTremor, offTremor
		);
	}

	private static void submitFirstPersonGrenadeHand(
		String grenadeId,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderer<?> avatarRenderer,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		HumanoidArm arm,
		float equipProgress,
		float swingProgress,
		long nowMs,
		boolean activeAnim
	) {
		OrdnanceAssets ord = OrdnanceAssetRegistry.shared().tryGet(grenadeId).orElse(null);
		if (ord == null) {
			return;
		}
		float sideSign = arm == HumanoidArm.RIGHT ? 1.0f : -1.0f;
		GrenadeAnimPhase phase = activeAnim ? localGrenadePhase : GrenadeAnimPhase.IDLE;
		float phaseT = 0.0f;
		if (activeAnim && phase != GrenadeAnimPhase.IDLE) {
			float subTickDtS = localGrenadeTickSyncNs > 0L
				? Math.clamp((System.nanoTime() - localGrenadeTickSyncNs) * 1e-9f, 0.0f, 0.05f)
				: 0.0f;
			float smoothElapsed = localGrenadePhaseElapsedS + subTickDtS;
			phaseT = Math.clamp(smoothElapsed / Math.max(1e-4f, localGrenadePhaseDurationS), 0.0f, 1.0f);
		}
		float timeS = (float) ((nowMs & 0xFFFFFL) * 0.001);
		GrenadeFirstPersonPose pose = computeGrenadePose(
			grenadeId, phase, phaseT, timeS,
			activeAnim && localGrenadeSpoonPopped,
			activeAnim && localGrenadeUnderhand,
			sideSign,
			localGrenadeReinsertStartPull01,
			activeAnim && localGrenadeReinsertStow
		);

		float drawOffsetY = (!activeAnim && phase == GrenadeAnimPhase.IDLE) ? (-equipProgress * 0.55f) : 0.0f;
		float shoulderDrawY = (!activeAnim && phase == GrenadeAnimPhase.IDLE) ? (-equipProgress * 0.25f) : 0.0f;
		Vector3f mainShoulder = pose.mainHandShoulder().add(0.0f, shoulderDrawY, 0.0f);
		Vector3f mainWrist = pose.mainHandWrist().add(0.0f, drawOffsetY, 0.0f);

		submitFirstPersonArmBetween(
			poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
			mainShoulder, mainWrist, pose.mainHandTwistDeg(), 0.46f, arm == HumanoidArm.RIGHT
		);
		if (pose.offHandVisible()) {
			submitFirstPersonArmBetween(
				poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
				pose.offHandShoulder(), pose.offHandWrist(), pose.offHandTwistDeg(), 0.44f, arm != HumanoidArm.RIGHT
			);
		}

		Map<String, Matrix4f> restMats = resolveEquipmentBones(ord.geo(), ord.meta().unitsPerMeter(), Map.of());
		Vector3f centroid = grenadeCentroidModelM(grenadeId);

		if (pose.grenadeVisible()) {
			Set<String> hiddenBodyBones = pose.spoonVisible()
				? Set.of("pin_ring")
				: Set.of("pin_ring", "safety_spoon");
			Vector3f gPos = pose.grenadePos().add(0.0f, drawOffsetY, 0.0f);
			poseStack.pushPose();
			poseStack.translate(gPos.x, gPos.y, gPos.z);
			poseStack.rotateDegrees(Axis.XP, pose.grenadePitchDeg());
			poseStack.rotateDegrees(Axis.YP, pose.grenadeYawDeg());
			poseStack.rotateDegrees(Axis.ZP, pose.grenadeRollDeg());
			poseStack.scale(pose.grenadeScale(), pose.grenadeScale(), pose.grenadeScale());
			poseStack.translate(-centroid.x, -centroid.y, -centroid.z);
			submitGeoEquipmentModel(
				poseStack, collector, ord.geo(), ord.textureId(), ord.meta().unitsPerMeter(),
				restMats, hiddenBodyBones, packedLight, 0xFFFFFFFF, null, 0, null, 0, false
			);
			poseStack.popPose();
		}

		if (pose.pinRingVisible()) {
			Vector3f pinPos = pose.pinRingViewPos().add(0.0f, drawOffsetY, 0.0f);
			submitGrenadePinRingOnly(
				poseStack, collector, ord, restMats, grenadePinSocketModelM(grenadeId),
				pinPos, pose.pinRingPitchDeg(), pose.pinRingYawDeg(), pose.pinRingRollDeg(),
				pose.grenadeScale(), packedLight
			);
		}
	}

	private static void submitGrenadePinRingOnly(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		OrdnanceAssets ord,
		Map<String, Matrix4f> restMats,
		Vector3f pinSocketModelM,
		Vector3f viewPos,
		float pitchDeg,
		float yawDeg,
		float rollDeg,
		float scale,
		int packedLight
	) {
		GeoBone pinBone = ord.geo().findBone("pin_ring").orElse(null);
		Matrix4f pinRestMat = restMats.get("pin_ring");
		if (pinBone == null || pinRestMat == null || pinBone.quads().isEmpty()) {
			return;
		}
		final float unitsPerMeter = ord.meta().unitsPerMeter();
		poseStack.pushPose();
		poseStack.translate(viewPos.x, viewPos.y, viewPos.z);
		poseStack.rotateDegrees(Axis.XP, pitchDeg);
		poseStack.rotateDegrees(Axis.YP, yawDeg);
		poseStack.rotateDegrees(Axis.ZP, rollDeg);
		poseStack.scale(scale, scale, scale);
		poseStack.translate(-pinSocketModelM.x, -pinSocketModelM.y, -pinSocketModelM.z);
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(ord.textureId()),
			(p, vc) -> {
				Matrix4f worldMat = new Matrix4f(p.pose()).mul(pinRestMat);
				Matrix3f normalMat = new Matrix3f(p.normal()).mul(new Matrix3f(pinRestMat)).scale(unitsPerMeter);
				Sector0WorldRenderer.emitQuads(
					vc, pinBone.quads(), worldMat, normalMat, packedLight, 0xFFFFFFFF, new Vector3f(), new Vector3f()
				);
			}
		);
		poseStack.popPose();
	}

	private static void submitFirstPersonEquipmentFollowThrough(
		EquipmentActionKind kind,
		float u,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight
	) {
		if (avatarState == null || avatarState.isInvisible || skinTex == null) {
			return;
		}
		float arch = (float) Math.sin(Math.clamp(u, 0.0f, 1.0f) * Math.PI);
		if (kind == EquipmentActionKind.GOGGLES_FLIP) {
			Vector3f lSh = new Vector3f(-0.46f, -0.58f, -0.10f);
			Vector3f lWr = new Vector3f(
				Mth.lerp(arch, -0.34f, -0.14f),
				Mth.lerp(arch, -0.58f, 0.14f),
				Mth.lerp(arch, -0.36f, -0.44f)
			);
			FirstPersonArmRenderer.submitFirstPersonSingleTwoSegmentArm(
				poseStack, collector, avatarState, skinTex, packedLight,
				lSh, lWr, 22.0f * arch, 0.54f, false
			);
			return;
		}
		float yOff;
		float zOff;
		float spread = 0.18f;
		if (kind == EquipmentActionKind.THROW_HEAVE || kind == EquipmentActionKind.PUMA_LAUNCH) {
			float thrust = smoothstep01(u / 0.42f) * (1.0f - smoothstep01((u - 0.50f) / 0.50f));
			yOff = -0.36f + 0.24f * thrust;
			zOff = -0.44f - 0.30f * thrust;
			spread = 0.16f + 0.06f * thrust;
		} else if (kind == EquipmentActionKind.PLACE_MOUNT) {
			yOff = -0.32f - 0.24f * arch;
			zOff = -0.44f - 0.24f * arch;
			spread = 0.20f;
		} else {
			// RECOVER_HOIST
			float lift = smoothstep01(u);
			yOff = -0.52f + 0.26f * lift - 0.08f * (1.0f - arch);
			zOff = -0.66f + 0.22f * lift;
			spread = 0.19f;
		}
		FirstPersonArmRenderer.submitFirstPersonTwoSegmentArms(
			poseStack, collector, avatarState, skinTex, packedLight,
			new Vector3f(0.46f, -0.56f, -0.08f), new Vector3f(spread, yOff, zOff),
			new Vector3f(-0.46f, -0.56f, -0.08f), new Vector3f(-spread, yOff, zOff),
			0.0f, false
		);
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
		float swingSin,
		float swingSqrtSin,
		float breatheY,
		float breatheRoll,
		long nowMs
	) {
		EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(EquipmentAssetRegistry.ID_TACTICAL_RADIO).orElse(null);
		if (assets == null) {
			return;
		}
		float sideSign = arm == HumanoidArm.RIGHT ? 1.0f : -1.0f;
		RadioClientState radioState = Sector0ClientMod.radioClientState();
		boolean tx = radioState.handheldTx();
		boolean rx = radioState.isHandheldReceiving(nowMs);
		RadioSpectrumSnapshot snap = radioState.spectrumSnapshot(RadioClientState.DEVICE_HANDHELD).orElse(null);
		boolean jammed = radioState.handheldPower() && snap != null && snap.jammer01() > 0.35f;
		int ledArgb = tacticalRadioLedArgb(radioState.handheldPower(), tx, rx, jammed, nowMs);

		GeoBounds bounds = resolveCachedFirstPersonBounds(
			EquipmentAssetRegistry.ID_TACTICAL_RADIO, assets.geo(), assets.unitsPerMeter()
		);
		FirstPersonItemFraming framing = computeFirstPersonItemFraming(EquipmentAssetRegistry.ID_TACTICAL_RADIO, bounds);
		float txSmooth = smoothstep01(stepLocalRadioTxBlend(tx));
		float offsetX = -sideSign * (swingSqrtSin * 0.12f + 0.085f * txSmooth);
		float offsetY = -equipProgress * 0.55f + swingSin * 0.09f + breatheY + 0.072f * txSmooth;
		float offsetZ = -swingSqrtSin * 0.14f + 0.045f * txSmooth;
		float extraPitchDeg = -11.0f * txSmooth;
		float extraYawDeg = sideSign * 14.0f * txSmooth;
		float extraRollDeg = breatheRoll * framing.breatheRollMul() - sideSign * 7.0f * txSmooth;
		Matrix4f itemMat = buildFirstPersonItemMatrix(
			framing, bounds, sideSign, offsetX, offsetY, offsetZ, extraPitchDeg, extraYawDeg, extraRollDeg
		);

		Vector3f shoulder = new Vector3f(sideSign * 0.56f, -0.66f - equipProgress * 0.22f, -0.14f);
		Vector3f fist = extendFistTipTowardGrip(
			shoulder, computeFirstPersonArmFistPos(framing, bounds, itemMat, arm == HumanoidArm.RIGHT, sideSign), 0.044f
		);
		submitFirstPersonArmBetween(
			poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
			shoulder, fist, sideSign * framing.rightTwistDeg(), framing.armScale(), arm == HumanoidArm.RIGHT
		);
		if (activeLocalEquipmentActionKind() == EquipmentActionKind.RADIO_KNOB_CLICK) {
			float tap = (float) Math.sin(activeLocalEquipmentActionProgress01() * Math.PI);
			Vector3f knobPos = itemMat.transformPosition(new Vector3f(0.0f, bounds.maxY() * 0.55f, bounds.centerZ()));
			Vector3f offSh = new Vector3f(-sideSign * 0.58f, -0.68f, -0.16f);
			Vector3f offRest = new Vector3f(-sideSign * 0.42f, -0.78f, -0.34f);
			Vector3f offWr = lerpVec(offRest, knobPos.add(-sideSign * 0.05f, -0.02f, 0.03f), tap);
			submitFirstPersonArmBetween(
				poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
				offSh, offWr, -sideSign * 16.0f, 0.46f, arm != HumanoidArm.RIGHT
			);
		}

		Map<String, Matrix4f> boneMats = resolveEquipmentBones(
			assets.geo(), assets.unitsPerMeter(), buildLocalTacticalRadioMotions(radioState, nowMs)
		);
		poseStack.pushPose();
		applyFirstPersonItemPoseStack(
			poseStack, framing, bounds, sideSign, offsetX, offsetY, offsetZ, extraPitchDeg, extraYawDeg, extraRollDeg
		);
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
		submitThirdPersonPlayerEquipment(
			model, poseStack, collector, packedLight, state, radioState, worldState, nowMs, false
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
		long nowMs,
		boolean skipWeapons
	) {
		submitThirdPersonPlayerEquipment(
			model, poseStack, collector, packedLight, state, radioState, worldState, nowMs, skipWeapons, false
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
		long nowMs,
		boolean skipWeapons,
		boolean skipHeldItems
	) {
		if (model == null || state == null || state.isInvisible) {
			return;
		}
		// Render persistent 3D blood traces on unarmored body zones first, then dressings layered over them.
		submitThirdPersonBodyBloodStains(model, poseStack, collector, packedLight, state, worldState);
		submitThirdPersonBodyDressings(model, poseStack, collector, packedLight, state);
		if (skipHeldItems) {
			return;
		}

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
		if (!skipWeapons && WeaponWorldRenderer.submitThirdPersonWeapon(model, poseStack, collector, packedLight, state, nowMs)) {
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
			submitThirdPersonMedicalItem(model, poseStack, collector, packedLight, state, HumanoidArm.RIGHT, rawRightId, state.rightHandItemStack, peerAnim, nowMs);
		}
		if (renderedLeftMed) {
			submitThirdPersonMedicalItem(model, poseStack, collector, packedLight, state, HumanoidArm.LEFT, rawLeftId, state.leftHandItemStack, peerAnim, nowMs);
		}
		if (!renderedRightMed && !renderedLeftMed && rightId == null && leftId == null
			&& peerAnim != MedicalClientState.ANIM_NONE
			&& MedicalAssetRegistry.isMedicalOrProvision(peerMed.heldItemId())) {
			ItemStack peerStack = state.mainArm == HumanoidArm.RIGHT ? state.rightHandItemStack : state.leftHandItemStack;
			submitThirdPersonMedicalItem(model, poseStack, collector, packedLight, state, state.mainArm, peerMed.heldItemId(), peerStack, peerAnim, nowMs);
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

	/**
	 * Computes the exterior distal fist-front socket offset in {@code rArmLM}/{@code lArmLM} local space.
	 * The articulated forearm cube (with 2nd-layer sleeve) ends distally at {@code Y = -0.390625 m}.
	 * Placing the item center at {@code Y = -(0.391 + postRotHalfY)} seats its back face flush against
	 * the front knuckles of the fist — strictly outside the forearm skin &amp; sleeve box with zero embedding.
	 */
	public static Vector3f computeThirdPersonWristSocketLocal(
		float halfSpanY,
		float halfSpanZ,
		float scale,
		float pitchDeg,
		float sideSign
	) {
		float rad = (float) Math.toRadians(pitchDeg);
		float absCos = Math.abs((float) Math.cos(rad));
		float absSin = Math.abs((float) Math.sin(rad));
		float bodyHalfY = Math.min(Math.max(0.0f, halfSpanY) * scale, 0.064f);
		float bodyHalfZ = Math.min(Math.max(0.0f, halfSpanZ) * scale, 0.064f);
		float postRotHalfY = Math.clamp(bodyHalfY * absCos + bodyHalfZ * absSin, 0.024f, 0.068f);
		return new Vector3f(-sideSign * 0.015f, -(0.391f + postRotHalfY), -0.015f);
	}

	/**
	 * True for any non-firearm Sector-0 held item that renders with a 3D model in 3rd-person
	 * (equipment, UAVs, grenades, Block 5 gear, medical/provisions, magazines, ammo boxes, and attachments).
	 */
	public static boolean isAnySector0VisualItemId(String id) {
		if (id == null || id.isEmpty()) {
			return false;
		}
		return EquipmentAssetRegistry.isSector0ItemId(id)
			|| MedicalAssetRegistry.isMedicalOrProvision(id)
			|| (WeaponAssetRegistry.isFirearmRelatedItem(id) && !WeaponAssetRegistry.isWeaponId(id));
	}

	/**
	 * Renders head-mounted FPV goggles and ALL non-firearm held Sector-0 items directly on the
	 * 11-bone {@link ArticulatedSkeleton11} ({@code headM}, {@code rArmLM}/{@code lArmLM} wrist sockets,
	 * and two-hand wrist-midpoint cradles) so every item moves 100% locked to the bending elbows &amp; forearms
	 * with zero detachment, floating, or arm-clipping.
	 */
	public static void submitThirdPersonArticulatedHeldItems(
		ArticulatedSkeleton11 skel,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		AvatarRenderState state,
		RadioClientState radioState,
		ClientWorldState worldState,
		long nowMs,
		boolean gearHandsBusy,
		boolean holdingFirearm,
		int bodyActionKind,
		int hurtTint
	) {
		submitThirdPersonArticulatedHeldItems(
			skel, poseStack, collector, packedLight, state, radioState, worldState,
			nowMs, gearHandsBusy, holdingFirearm, bodyActionKind, hurtTint, false
		);
	}

	public static void submitThirdPersonArticulatedHeldItems(
		ArticulatedSkeleton11 skel,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		AvatarRenderState state,
		RadioClientState radioState,
		ClientWorldState worldState,
		long nowMs,
		boolean gearHandsBusy,
		boolean holdingFirearm,
		int bodyActionKind,
		int hurtTint,
		boolean firstPersonLocalBody
	) {
		if (skel == null || state == null || state.isInvisible) {
			return;
		}
		int localId = resolveLocalPlayerId();
		boolean isLocal = state.id == localId;
		PeerUavVisualEntry peerUav = worldState != null ? worldState.peerUavVisual(state.id).orElse(null) : null;

		// 1) Head-mounted FPV goggles welded directly to skel.headM() (in 1P only draw while actively flipping!)
		String headId = EquipmentAssetRegistry.resolveHeldItemId(state.headEquipment).orElse(null);
		boolean gogglesLowered = isLocal
			? (isLocalFpvGogglesLowered() || (peerUav != null && peerUav.gogglesDown()))
			: (peerUav != null && peerUav.gogglesDown());
		boolean gogglesVisible = EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(headId)
			|| (peerUav != null && (peerUav.gogglesWorn() || peerUav.gogglesDown()))
			|| gogglesLowered;
		if (gogglesVisible && (!firstPersonLocalBody || bodyActionKind == Sector0Messages.BODY_ACTION_GOGGLES_TOGGLE)) {
			submitArticulatedHeadGoggles(skel, poseStack, collector, packedLight, state.id, gogglesLowered);
		}
		if (gearHandsBusy) {
			return;
		}

		String rawRightId = EquipmentAssetRegistry.resolveHeldItemId(state.rightHandItemStack).orElse(null);
		String rawLeftId = EquipmentAssetRegistry.resolveHeldItemId(state.leftHandItemStack).orElse(null);
		PeerRadioVisual peerRadio = radioState != null ? radioState.peerVisual(state.id).orElse(null) : null;

		// Keep local active grenade mesh visible in hand even after server consumes the last stack on StartCook,
		// and hide the thrown grenade cleanly during THROW_FOLLOW_THROUGH once released into flight!
		if (isLocal && localGrenadeId != null && localGrenadePhase != GrenadeAnimPhase.IDLE) {
			boolean grenOnRight = (state.mainArm == HumanoidArm.RIGHT) ^ localGrenadeInOffHand;
			if (localGrenadePhase == GrenadeAnimPhase.THROW_FOLLOW_THROUGH) {
				if (grenOnRight && EquipmentAssetRegistry.isGrenadeItemId(rawRightId)) {
					rawRightId = null;
				} else if (!grenOnRight && EquipmentAssetRegistry.isGrenadeItemId(rawLeftId)) {
					rawLeftId = null;
				}
			} else if (localGrenadePhase != GrenadeAnimPhase.PIN_REINSERTING || !localGrenadeReinsertStow) {
				if (grenOnRight && rawRightId == null) {
					rawRightId = localGrenadeId;
				} else if (!grenOnRight && rawLeftId == null) {
					rawLeftId = localGrenadeId;
				}
			}
		}

		if (!isLocal && rawRightId == null && rawLeftId == null) {
			if (peerUav != null && isAnySector0VisualItemId(peerUav.heldItemId())) {
				if (state.mainArm == HumanoidArm.RIGHT) {
					rawRightId = peerUav.heldItemId();
				} else {
					rawLeftId = peerUav.heldItemId();
				}
			} else if (peerRadio != null && peerRadio.jammerHeld()) {
				rawRightId = EquipmentAssetRegistry.ID_EW_JAMMER_DOME;
			} else if (peerRadio != null && peerRadio.radioHeld()) {
				if (state.mainArm == HumanoidArm.RIGHT) {
					rawRightId = EquipmentAssetRegistry.ID_TACTICAL_RADIO;
				} else {
					rawLeftId = EquipmentAssetRegistry.ID_TACTICAL_RADIO;
				}
			}
		}

		// Resolve active medical visual (local live controller for F5 + synced PeerMedicalVisualSync for remote peers)
		PeerMedicalVisualSync peerMed = worldState != null
			? worldState.peerMedicalVisual(state.id).orElse(null)
			: Sector0ClientMod.worldState().peerMedicalVisual(state.id).orElse(null);
		int medAnim = peerMed != null ? peerMed.animKind() : MedicalClientState.ANIM_NONE;
		String medAnimItem = peerMed != null ? peerMed.heldItemId() : "";
		if (isLocal) {
			var localUse = Sector0ClientMod.medicalUseAnimController();
			var localProv = Sector0ClientMod.provisionLoopController();
			if (localUse.isActive()) {
				medAnimItem = localUse.itemId();
				medAnim = switch (localUse.kind()) {
					case SYRINGE_INJECT -> MedicalClientState.ANIM_SELF_INJECT;
					case PILL_SWALLOW -> MedicalClientState.ANIM_SELF_PILLS;
					case BANDAGE_FINISH -> MedicalAssetRegistry.ID_CMS_KIT.equals(medAnimItem)
						? MedicalClientState.ANIM_SELF_SURGERY
						: MedicalClientState.ANIM_SELF_BANDAGE;
					default -> medAnim;
				};
			} else if (localProv.isActive()) {
				medAnim = MedicalClientState.ANIM_SELF_EAT_DRINK;
				medAnimItem = localProv.itemId();
			} else if (medAnim == MedicalClientState.ANIM_SELF_INJECT) {
				// Never play self-inject locally while merely dialing the syringe dose menu; only commit triggers localUse.
				medAnim = MedicalClientState.ANIM_NONE;
			}
		}

		// When holding a firearm, WeaponWorldRenderer owns both articulated hands and the rifle mesh.
		if (holdingFirearm) {
			return;
		}

		// 2) Two-handed items welded cleanly between skel.rightWristPos() and skel.leftWristPos()!
		String twoHandId = HeldItemPoseLibrary.isTwoHandedHeldItem(rawRightId) ? rawRightId
			: (HeldItemPoseLibrary.isTwoHandedHeldItem(rawLeftId) ? rawLeftId : null);
		if (twoHandId == null && peerRadio != null && peerRadio.jammerHeld()) {
			twoHandId = EquipmentAssetRegistry.ID_EW_JAMMER_DOME;
		}
		if (twoHandId != null) {
			if (EquipmentAssetRegistry.isGearItemId(twoHandId)) {
				GearWorldRenderer.submitThirdPersonHeldGearArticulated(
					skel, poseStack, collector, twoHandId, packedLight, hurtTint
				);
			} else if (MedicalAssetRegistry.isMedicalOrProvision(twoHandId)) {
				ItemStack medStack = twoHandId.equals(rawRightId) ? state.rightHandItemStack : state.leftHandItemStack;
				submitArticulatedTwoHandMedical(
					skel, poseStack, collector, packedLight, twoHandId, medStack, medAnim, isLocal, state.id, worldState, nowMs
				);
			} else {
				submitArticulatedTwoHandEquipment(
					skel, poseStack, collector, packedLight, state.id, twoHandId, radioState, isLocal, peerUav, nowMs
				);
			}
			return;
		}

		// 3) Active 3P magazine packing: always show magazine in left articulated wrist & ammo box (lid animated!) in right wrist!
		if (bodyActionKind == Sector0Messages.BODY_ACTION_MAG_PACK) {
			String primary = rawRightId != null ? rawRightId : rawLeftId;
			String magId = WeaponAssetRegistry.defaultMagIdForAmmoBox(primary);
			String boxId = WeaponAssetRegistry.ammoBoxIdForWeaponOrMag(primary);
			float packP = worldState != null
				? worldState.bodyAnimState(state.id).map(b -> b.actionProgressQ() / 255.0f).orElse(0.5f)
				: 0.5f;
			WeaponWorldRenderer.submitThirdPersonStandalonePropArticulated(
				skel, poseStack, collector, packedLight, HumanoidArm.LEFT, magId, bodyActionKind, packP
			);
			WeaponWorldRenderer.submitThirdPersonStandalonePropArticulated(
				skel, poseStack, collector, packedLight, HumanoidArm.RIGHT, boxId, bodyActionKind, packP
			);
			return;
		}

		// 4) One-handed items welded directly onto skel.rArmLM() and/or skel.lArmLM() wrist sockets!
		boolean renderedAny = false;
		if (rawRightId != null && !WeaponAssetRegistry.isWeaponId(rawRightId)) {
			renderedAny |= submitArticulatedSingleHandAny(
				skel, poseStack, collector, packedLight, state, HumanoidArm.RIGHT, rawRightId,
				state.rightHandItemStack, radioState, peerRadio, peerUav, worldState, bodyActionKind, medAnim, isLocal, nowMs, hurtTint
			);
		}
		if (rawLeftId != null && !WeaponAssetRegistry.isWeaponId(rawLeftId)) {
			renderedAny |= submitArticulatedSingleHandAny(
				skel, poseStack, collector, packedLight, state, HumanoidArm.LEFT, rawLeftId,
				state.leftHandItemStack, radioState, peerRadio, peerUav, worldState, bodyActionKind, medAnim, isLocal, nowMs, hurtTint
			);
		}
		if (!renderedAny && medAnim != MedicalClientState.ANIM_NONE && MedicalAssetRegistry.isMedicalOrProvision(medAnimItem)) {
			ItemStack st = state.mainArm == HumanoidArm.RIGHT ? state.rightHandItemStack : state.leftHandItemStack;
			if (HeldItemPoseLibrary.isTwoHandedHeldItem(medAnimItem)) {
				submitArticulatedTwoHandMedical(
					skel, poseStack, collector, packedLight, medAnimItem, st, medAnim, isLocal, state.id, worldState, nowMs
				);
			} else {
				submitArticulatedSingleHandMedical(
					skel, poseStack, collector, packedLight, state.mainArm, medAnimItem, st, medAnim, isLocal, state.id, worldState, nowMs
				);
			}
		}
	}

	private static void submitArticulatedHeadGoggles(
		ArticulatedSkeleton11 skel,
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
		float pitchDeg = stepGogglesSmoothPitchRender(entityId, gogglesLowered, resolveRenderClockNs());
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(
			assets.geo(), assets.unitsPerMeter(), buildFpvGogglesMotions(pitchDeg)
		);
		poseStack.pushPose();
		poseStack.mulPose(skel.headM());
		// Head extends 0 -> +0.50 m (+Y); eye line sits around Y = +0.28 m facing -Z
		poseStack.translate(0.0f, 0.14f, -0.02f);
		poseStack.scale(1.06f, 1.04f, 1.24f);
		submitEquipmentModel(poseStack, collector, assets, boneMats, packedLight, 0xFFFFFFFF, null, 0, null, 0);
		poseStack.popPose();
	}

	private static Quaternionf computeTwoHandCradleBasis(ArticulatedSkeleton11 skel, Vector3f outMid, Vector3f outFwd) {
		Vector3f rWrist = skel.rightWristPos();
		Vector3f lWrist = skel.leftWristPos();
		outMid.set(rWrist).add(lWrist).mul(0.5f);
		Vector3f fwd = skel.torsoForwardDir();
		Vector3f up = skel.torsoUpDir();
		Vector3f right = new Vector3f(rWrist).sub(lWrist);
		if (right.lengthSquared() < 1e-4f) {
			right.set(fwd).cross(up);
		}
		right.normalize();
		Vector3f orthoFwd = new Vector3f(up).cross(right);
		if (orthoFwd.lengthSquared() < 1e-4f) {
			orthoFwd.set(fwd);
		} else {
			orthoFwd.normalize();
		}
		if (orthoFwd.dot(fwd) < 0.0f) {
			orthoFwd.negate();
		}
		Vector3f orthoUp = new Vector3f(right).cross(orthoFwd).normalize();
		outFwd.set(orthoFwd);
		// Basis maps model +X -> right, +Y -> up, -Z -> forward (matching GeoModel entity convention)
		return new Quaternionf().setFromNormalized(new Matrix3f(right, orthoUp, new Vector3f(orthoFwd).negate()));
	}

	private static void submitArticulatedTwoHandEquipment(
		ArticulatedSkeleton11 skel,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		int entityId,
		String itemId,
		RadioClientState radioState,
		boolean isLocal,
		PeerUavVisualEntry peerUav,
		long nowMs
	) {
		Vector3f mid = new Vector3f();
		Vector3f fwd = new Vector3f();
		Quaternionf basisRot = computeTwoHandCradleBasis(skel, mid, fwd);

		if (EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(itemId)) {
			EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(itemId).orElse(null);
			if (assets == null) {
				return;
			}
			GeoBounds b = resolveCachedFirstPersonBounds(itemId, assets.geo(), assets.unitsPerMeter());
			EwJammerEntry carried = radioState != null ? radioState.carriedJammer(entityId).orElse(null) : null;
			int ledArgb = ewJammerLedArgb(
				carried != null && carried.active(),
				carried != null ? carried.jamMode() : RadioClientState.JAM_MODE_UAV_ONLY,
				false, nowMs
			);
			float scale = 0.78f;
			mid.fma(b.halfSpanZ() * scale + 0.02f, fwd);
			Map<String, Matrix4f> boneMats = resolveEquipmentBones(assets.geo(), assets.unitsPerMeter(), Map.of());
			poseStack.pushPose();
			poseStack.translate(mid.x, mid.y, mid.z);
			poseStack.rotate(basisRot);
			poseStack.rotateDegrees(Axis.XP, 10.0f);
			poseStack.scale(scale, scale, scale);
			poseStack.translate(-b.centerX(), -b.centerY(), -b.centerZ());
			submitEquipmentModel(poseStack, collector, assets, boneMats, packedLight, 0xFFFFFFFF, "led_status", ledArgb, null, 0);
			poseStack.popPose();
			return;
		}

		if (EquipmentAssetRegistry.isSupportedEquipmentModelId(itemId)) {
			EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(itemId).orElse(null);
			if (assets == null) {
				return;
			}
			GeoBounds b = resolveCachedFirstPersonBounds(itemId, assets.geo(), assets.unitsPerMeter());
			Map<String, BoneMotion> motions = Map.of();
			if (EquipmentAssetRegistry.ID_FPV_CONTROLLER.equals(itemId) || EquipmentAssetRegistry.ID_MAVIC_RC.equals(itemId)) {
				float slx = isLocal ? localStickLeftX : (peerUav != null ? peerUav.stickLeftX() : 0.0f);
				float sly = isLocal ? localStickLeftY : (peerUav != null ? peerUav.stickLeftY() : 0.0f);
				float srx = isLocal ? localStickRightX : (peerUav != null ? peerUav.stickRightX() : 0.0f);
				float sry = isLocal ? localStickRightY : (peerUav != null ? peerUav.stickRightY() : 0.0f);
				motions = buildControllerMotions(slx, sly, srx, sry);
			}
			float scale = EquipmentAssetRegistry.ID_UAV_TABLET.equals(itemId) ? 0.56f : 0.62f;
			mid.fma(b.halfSpanZ() * scale + 0.025f, fwd);
			Map<String, Matrix4f> boneMats = resolveEquipmentBones(assets.geo(), assets.unitsPerMeter(), motions);
			poseStack.pushPose();
			poseStack.translate(mid.x, mid.y + 0.02f, mid.z);
			poseStack.rotate(basisRot);
			poseStack.rotateDegrees(Axis.YP, 180.0f);
			poseStack.rotateDegrees(Axis.XP, -30.0f);
			poseStack.scale(scale, scale, scale);
			poseStack.translate(-b.centerX(), -b.centerY(), -b.centerZ());
			submitGeoEquipmentModel(
				poseStack, collector, assets.geo(), assets.textureId(), assets.unitsPerMeter(),
				boneMats, Set.of(), packedLight, 0xFFFFFFFF, null, 0, "screen", 0xFFFFFFFF, true
			);
			poseStack.popPose();
			return;
		}

		// Long RPG warheads carried diagonally across both forearms
		if (EquipmentAssetRegistry.ID_PG7VL_WARHEAD.equals(itemId) || EquipmentAssetRegistry.ID_OG7V_WARHEAD.equals(itemId)) {
			OrdnanceAssets ord = OrdnanceAssetRegistry.shared().tryGet(itemId).orElse(null);
			if (ord == null) {
				return;
			}
			GeoBounds b = resolveCachedFirstPersonBounds(itemId, ord.geo(), ord.meta().unitsPerMeter());
			float scale = 0.64f;
			mid.fma(0.045f, fwd);
			Map<String, Matrix4f> boneMats = resolveEquipmentBones(ord.geo(), ord.meta().unitsPerMeter(), Map.of());
			poseStack.pushPose();
			poseStack.translate(mid.x, mid.y + 0.01f, mid.z);
			poseStack.rotate(basisRot);
			poseStack.rotateDegrees(Axis.YP, 78.0f);
			poseStack.rotateDegrees(Axis.XP, 10.0f);
			poseStack.scale(scale, scale, scale);
			poseStack.translate(-b.centerX(), -b.centerY(), -b.centerZ());
			submitGeoEquipmentModel(
				poseStack, collector, ord.geo(), ord.textureId(), ord.meta().unitsPerMeter(),
				boneMats, Set.of(), packedLight, 0xFFFFFFFF, null, 0, null, 0, false
			);
			poseStack.popPose();
			return;
		}

		UavAssets uavAssets = Sector0ClientMod.uavAssetRegistry().tryGet(itemId).orElse(null);
		if (uavAssets != null) {
			GeoBounds b = resolveCachedFirstPersonBounds(itemId, uavAssets.geo(), uavAssets.unitsPerMeter());
			Map<String, BoneMotion> motions = EquipmentAssetRegistry.ID_MAVIC_3T.equals(itemId)
				? UavWorldRenderer.computeMavicArmMotions(1.0f)
				: Map.of();
			Map<String, Matrix4f> boneMats = resolveEquipmentBones(uavAssets.geo(), uavAssets.unitsPerMeter(), motions);
			float scale = switch (itemId) {
				case EquipmentAssetRegistry.ID_SHAHED_LAUNCHER_RAIL -> 0.22f;
				case EquipmentAssetRegistry.ID_LANCET_3_CATAPULT -> 0.32f;
				case EquipmentAssetRegistry.ID_RQ20_PUMA -> 0.36f;
				case EquipmentAssetRegistry.ID_SHAHED_136 -> 0.24f;
				case EquipmentAssetRegistry.ID_LANCET_3 -> 0.36f;
				case EquipmentAssetRegistry.ID_FPV_QUAD_10 -> 0.46f;
				case EquipmentAssetRegistry.ID_MAVIC_3T -> 0.54f;
				default -> 0.38f;
			};
			mid.fma(Math.min(b.halfSpanZ() * scale, 0.16f) + 0.03f, fwd);
			poseStack.pushPose();
			poseStack.translate(mid.x, mid.y + 0.02f, mid.z);
			poseStack.rotate(basisRot);
			poseStack.rotateDegrees(Axis.XP, 12.0f);
			poseStack.scale(scale, scale, scale);
			poseStack.translate(-b.centerX(), -b.centerY(), -b.centerZ());
			submitGeoEquipmentModel(
				poseStack, collector, uavAssets.geo(), uavAssets.textureId(), uavAssets.unitsPerMeter(),
				boneMats, Set.of(), packedLight, 0xFFFFFFFF, null, 0, null, 0, false
			);
			poseStack.popPose();
		}
	}

	private record ResolvedProvisionTiming(ProvisionLoopController.Phase phase, float phaseU, int remainingCharges, int portionsCommitted) {
	}

	private static ResolvedProvisionTiming resolveProvisionTimingForEntity(
		String itemId,
		int peerAnimKind,
		boolean isLocal,
		int entityId,
		ClientWorldState worldState,
		long nowMs
	) {
		if (peerAnimKind != MedicalClientState.ANIM_SELF_EAT_DRINK) {
			return new ResolvedProvisionTiming(ProvisionLoopController.Phase.IDLE, 0.0f, -1, 0);
		}
		if (isLocal) {
			ProvisionLoopController prov = Sector0ClientMod.provisionLoopController();
			if (prov.isActive()) {
				float dur = Math.max(0.05f, prov.currentPhaseDurationS());
				float u = Math.clamp(prov.renderPhaseTimeS() / dur, 0.0f, 1.0f);
				return new ResolvedProvisionTiming(prov.phase(), u, prov.localRemainingCharges(), prov.portionsCommitted());
			}
		}
		float elapsedS = worldState != null
			? worldState.peerMedicalVisualElapsedSec(entityId, System.nanoTime())
			: ((nowMs % 3000L) * 0.001f);
		float openDur = Math.max(0.05f, ProvisionLoopController.phaseDurationS(itemId, ProvisionLoopController.Phase.OPENING));
		if (elapsedS < openDur) {
			return new ResolvedProvisionTiming(ProvisionLoopController.Phase.OPENING, Math.clamp(elapsedS / openDur, 0.0f, 1.0f), -1, 0);
		}
		float consumeDur = Math.max(0.05f, ProvisionLoopController.phaseDurationS(itemId, ProvisionLoopController.Phase.CONSUMING));
		float postOpen = Math.max(0.0f, elapsedS - openDur);
		int portions = (int) (postOpen / consumeDur);
		float cycU = (postOpen % consumeDur) / consumeDur;
		return new ResolvedProvisionTiming(ProvisionLoopController.Phase.CONSUMING, Math.clamp(cycU, 0.0f, 1.0f), -1, portions);
	}

	private static void submitArticulatedTwoHandMedical(
		ArticulatedSkeleton11 skel,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		String itemId,
		ItemStack stack,
		int peerAnimKind,
		boolean isLocal,
		int entityId,
		ClientWorldState worldState,
		long nowMs
	) {
		MedicalModelAssets med = Sector0ClientMod.medicalAssetRegistry().tryGetByItemId(itemId).orElse(null);
		if (med == null) {
			return;
		}
		float animTime = (nowMs & 0xFFFFFL) * 0.001f;
		float traumaP = 0.0f;
		boolean activeTrauma = peerAnimKind == MedicalClientState.ANIM_SELF_BANDAGE
			|| peerAnimKind == MedicalClientState.ANIM_SELF_SURGERY
			|| peerAnimKind == MedicalClientState.ANIM_TREAT_ALLY_KNEEL;
		if (activeTrauma) {
			if (isLocal && Sector0ClientMod.medicalUseAnimController().isActive()) {
				traumaP = Sector0ClientMod.medicalUseAnimController().progress01();
			} else {
				float elapsedS = worldState != null
					? worldState.peerMedicalVisualElapsedSec(entityId, System.nanoTime())
					: ((nowMs % 2800L) * 0.001f);
				traumaP = Math.clamp((elapsedS % 2.8f) / 2.8f, 0.0f, 1.0f);
			}
		}
		String clip = pickMedicalClip(med, itemId, peerAnimKind, traumaP);
		if (activeTrauma) {
			float localU = MedicalPoseAnimator.FirstPersonUseAnimController.resolveTraumaPhaseLocalU(itemId, traumaP);
			float clipLen = med.animations().findClip(clip).map(c -> c.lengthSec() > 1e-4f ? c.lengthSec() : 0.65f).orElse(0.65f);
			animTime = localU * clipLen;
		}
		ResolvedProvisionTiming provTiming = null;
		if (MedicalAssetRegistry.isProvisionItem(itemId)) {
			provTiming = resolveProvisionTimingForEntity(itemId, peerAnimKind, isLocal, entityId, worldState, nowMs);
			if (provTiming.phase() != ProvisionLoopController.Phase.IDLE) {
				clip = ProvisionLoopController.clipNameFor(itemId, provTiming.phase());
				float phaseDur = Math.max(0.05f, ProvisionLoopController.phaseDurationS(itemId, provTiming.phase()));
				float clipLen = med.animations().findClip(clip).map(c -> c.lengthSec() > 1e-4f ? c.lengthSec() : phaseDur).orElse(phaseDur);
				animTime = provTiming.phaseU() * clipLen;
			}
		}
		Map<String, BoneMotion> motions = new LinkedHashMap<>(med.animations().sampleAll(clip, animTime));
		motions.remove("root");
		if (provTiming != null) {
			applyProvisionStateBoneMotions(
				motions, itemId, stack, provTiming.remainingCharges(),
				provTiming.phase(), provTiming.phaseU(), provTiming.portionsCommitted(), 1.0f
			);
		}
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(med.geo(), med.unitsPerMeter(), motions);
		GeoBounds b = computeGeoModelBounds(med.geo(), med.unitsPerMeter(), Map.of());

		// Anchor MRE pouch steadily to the right hand so lifting the left spoon hand to the mouth
		// never drags or tilts the entire MRE pouch diagonally across the screen!
		if (MedicalAssetRegistry.ID_MRE_RATION.equals(itemId)) {
			float scale = 0.72f;
			float pitchDeg = -84.0f;
			Vector3f sock = computeThirdPersonWristSocketLocal(b.halfSpanY(), b.halfSpanZ(), scale, pitchDeg, 1.0f);
			poseStack.pushPose();
			poseStack.mulPose(skel.rArmLM());
			poseStack.translate(sock.x, sock.y, sock.z);
			poseStack.rotateDegrees(Axis.XP, pitchDeg);
			poseStack.rotateDegrees(Axis.YP, 16.0f);
			poseStack.scale(scale, scale, scale);
			poseStack.translate(-b.centerX(), -b.centerY(), -b.centerZ());
			submitMedicalGeoModel(poseStack, collector, med, boneMats, packedLight);
			poseStack.popPose();
			return;
		}

		Vector3f mid = new Vector3f();
		Vector3f fwd = new Vector3f();
		Quaternionf basisRot = computeTwoHandCradleBasis(skel, mid, fwd);
		float scale = MedicalAssetRegistry.ID_ALU_SPLINT.equals(itemId) ? 0.68f : 0.78f;
		mid.fma(Math.min(b.halfSpanZ() * scale, 0.08f) + 0.03f, fwd);

		poseStack.pushPose();
		poseStack.translate(mid.x, mid.y + 0.01f, mid.z);
		poseStack.rotate(basisRot);
		if (MedicalAssetRegistry.ID_ALU_SPLINT.equals(itemId)) {
			poseStack.rotateDegrees(Axis.YP, 90.0f);
		} else {
			poseStack.rotateDegrees(Axis.YP, 180.0f);
			poseStack.rotateDegrees(Axis.XP, -14.0f);
		}
		poseStack.scale(scale, scale, scale);
		poseStack.translate(-b.centerX(), -b.centerY(), -b.centerZ());
		submitMedicalGeoModel(poseStack, collector, med, boneMats, packedLight);
		poseStack.popPose();
	}

	private static boolean submitArticulatedSingleHandAny(
		ArticulatedSkeleton11 skel,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		AvatarRenderState state,
		HumanoidArm arm,
		String itemId,
		ItemStack stack,
		RadioClientState radioState,
		PeerRadioVisual peerRadio,
		PeerUavVisualEntry peerUav,
		ClientWorldState worldState,
		int bodyActionKind,
		int peerAnimKind,
		boolean isLocal,
		long nowMs,
		int hurtTint
	) {
		if (EquipmentAssetRegistry.isGearItemId(itemId)) {
			return GearWorldRenderer.submitThirdPersonHeldGearArticulated(
				skel, poseStack, collector, itemId, packedLight, hurtTint
			);
		}
		if (WeaponAssetRegistry.isFirearmRelatedItem(itemId)) {
			return WeaponWorldRenderer.submitThirdPersonStandalonePropArticulated(
				skel, poseStack, collector, packedLight, arm, itemId
			);
		}
		if (MedicalAssetRegistry.isMedicalOrProvision(itemId)) {
			submitArticulatedSingleHandMedical(
				skel, poseStack, collector, packedLight, arm, itemId, stack, peerAnimKind, isLocal, state.id, worldState, nowMs
			);
			return true;
		}
		if (!EquipmentAssetRegistry.isSector0ItemId(itemId)) {
			return false;
		}
		float sideSign = arm == HumanoidArm.RIGHT ? 1.0f : -1.0f;
		Matrix4f foreM = arm == HumanoidArm.RIGHT ? skel.rArmLM() : skel.lArmLM();

		if (EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(itemId)) {
			EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(itemId).orElse(null);
			if (assets == null) {
				return false;
			}
			GeoBounds b = resolveCachedFirstPersonBounds(itemId, assets.geo(), assets.unitsPerMeter());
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
			float scale = 0.72f;
			float pitchDeg = -86.0f;
			// Radio whip antenna reaches Y=11.4u while chassis body spans Y=[0..5.9u]; grip around chassis center (~28% height), not antenna base!
			float radioSpanY = b.halfSpanY() * 2.0f;
			float radioBodyHalfY = radioSpanY * 0.24f;
			float radioBodyCenterY = (b.centerY() - b.halfSpanY()) + radioSpanY * 0.22f;
			Vector3f sock = computeThirdPersonWristSocketLocal(radioBodyHalfY, b.halfSpanZ(), scale, pitchDeg, sideSign);
			poseStack.pushPose();
			poseStack.mulPose(foreM);
			poseStack.translate(sock.x, sock.y, sock.z);
			poseStack.rotateDegrees(Axis.XP, pitchDeg);
			poseStack.rotateDegrees(Axis.YP, sideSign * 14.0f);
			poseStack.scale(scale, scale, scale);
			poseStack.translate(-b.centerX(), -radioBodyCenterY, -b.centerZ());
			submitEquipmentModel(poseStack, collector, assets, boneMats, packedLight, 0xFFFFFFFF, "led_status", ledArgb, null, 0);
			poseStack.popPose();
			return true;
		}

		if (EquipmentAssetRegistry.ID_UAV_BATTERY.equals(itemId)) {
			GeoBounds b = BATTERY_PACK_BOUNDS;
			float scale = 0.85f;
			float pitchDeg = -86.0f;
			Vector3f sock = computeThirdPersonWristSocketLocal(b.halfSpanY(), b.halfSpanZ(), scale, pitchDeg, sideSign);
			poseStack.pushPose();
			poseStack.mulPose(foreM);
			poseStack.translate(sock.x, sock.y, sock.z);
			poseStack.rotateDegrees(Axis.XP, pitchDeg);
			poseStack.scale(scale, scale, scale);
			poseStack.translate(-b.centerX(), -b.centerY(), -b.centerZ());
			submitBatteryPackMesh(poseStack, collector, packedLight);
			poseStack.popPose();
			return true;
		}

		if (EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(itemId)) {
			EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(itemId).orElse(null);
			if (assets == null) {
				return false;
			}
			GeoBounds b = resolveCachedFirstPersonBounds(itemId, assets.geo(), assets.unitsPerMeter());
			Map<String, Matrix4f> boneMats = resolveEquipmentBones(assets.geo(), assets.unitsPerMeter(), Map.of());
			float scale = 0.48f;
			float pitchDeg = -82.0f;
			Vector3f sock = computeThirdPersonWristSocketLocal(b.halfSpanY(), b.halfSpanZ(), scale, pitchDeg, sideSign);
			poseStack.pushPose();
			poseStack.mulPose(foreM);
			poseStack.translate(sock.x, sock.y, sock.z);
			poseStack.rotateDegrees(Axis.XP, pitchDeg);
			poseStack.scale(scale, scale, scale);
			poseStack.translate(-b.centerX(), -b.centerY(), -b.centerZ());
			submitEquipmentModel(poseStack, collector, assets, boneMats, packedLight, 0xFFFFFFFF, null, 0, null, 0);
			poseStack.popPose();
			return true;
		}

		OrdnanceAssets ord = OrdnanceAssetRegistry.shared().tryGet(itemId).orElse(null);
		if (ord == null) {
			return false;
		}
		GeoBounds b = resolveCachedFirstPersonBounds(itemId, ord.geo(), ord.meta().unitsPerMeter());
		poseStack.pushPose();
		poseStack.mulPose(foreM);
		if (EquipmentAssetRegistry.isGrenadeItemId(itemId)) {
			GrenadeHandPose gPose = resolveEntityGrenadeHandPose(state.id, isLocal, peerUav, nowMs);
			float pinP = gPose.pinPullProgress01();
			boolean spoonOff = gPose.spoonPopped();
			if (!isLocal) {
				if (bodyActionKind == Sector0Messages.BODY_ACTION_GRENADE_PIN) {
					float bodyP = worldState != null
						? worldState.bodyAnimState(state.id).map(body -> body.actionProgressQ() / 255.0f).orElse(0.5f)
						: 0.5f;
					pinP = Math.max(pinP, bodyP);
				} else if (bodyActionKind == Sector0Messages.BODY_ACTION_GRENADE_COOK
					|| bodyActionKind == Sector0Messages.BODY_ACTION_GRENADE_WINDUP_UNDERHAND) {
					pinP = 1.0f;
					spoonOff = true;
				}
			}
			// Keep pin_ring seated during reach [0..0.36], sliding visibly out of fuze head [0.36..0.72],
			// then transfer cleanly onto the off-hand fingertips once pulled free (pinP >= 0.72)!
			boolean pinDetached = pinP >= 0.72f || spoonOff;
			boolean showPinInOffHand = pinDetached
				&& (!isLocal
					? (bodyActionKind == Sector0Messages.BODY_ACTION_GRENADE_PIN
						|| bodyActionKind == Sector0Messages.BODY_ACTION_GRENADE_COOK
						|| bodyActionKind == Sector0Messages.BODY_ACTION_GRENADE_WINDUP_UNDERHAND
						|| gPose.pinPulled())
					: (localGrenadePhase == GrenadeAnimPhase.PIN_PULLING
						|| localGrenadePhase == GrenadeAnimPhase.PIN_HELD
						|| localGrenadePhase == GrenadeAnimPhase.THROW_WINDUP
						|| (localGrenadePhase == GrenadeAnimPhase.PIN_REINSERTING && !localGrenadeReinsertStow)));
			Map<String, BoneMotion> motions = pinDetached ? Map.of() : buildGrenadeHandMotions(pinP);
			Map<String, Matrix4f> restMats = resolveEquipmentBones(ord.geo(), ord.meta().unitsPerMeter(), Map.of());
			Map<String, Matrix4f> boneMats = pinDetached ? restMats : resolveEquipmentBones(ord.geo(), ord.meta().unitsPerMeter(), motions);
			Set<String> hidden = spoonOff
				? Set.of("safety_spoon", "pin_ring")
				: (pinDetached ? Set.of("pin_ring") : Set.of());
			float scale = 0.36f;
			float pitchDeg = -86.0f;
			float pinPresent01 = Math.clamp(pinP / 0.36f, 0.0f, 1.0f);
			float grenYawDeg = sideSign * 14.0f * pinPresent01;
			float grenRollDeg = sideSign * 18.0f * pinPresent01;
			Vector3f sock = computeThirdPersonWristSocketLocal(b.halfSpanY(), b.halfSpanZ(), scale, pitchDeg, sideSign);
			poseStack.translate(sock.x, sock.y, sock.z);
			poseStack.rotateDegrees(Axis.XP, pitchDeg);
			poseStack.rotateDegrees(Axis.YP, grenYawDeg);
			poseStack.rotateDegrees(Axis.ZP, grenRollDeg);
			poseStack.scale(scale, scale, scale);
			poseStack.translate(-b.centerX(), -b.centerY(), -b.centerZ());
			submitGeoEquipmentModel(
				poseStack, collector, ord.geo(), ord.textureId(), ord.meta().unitsPerMeter(),
				boneMats, hidden, packedLight, 0xFFFFFFFF, null, 0, null, 0, false
			);
			poseStack.popPose();

			// Render the detached pin_ring cleanly outside the -0.391 m forearm/sleeve cap on the opposite hand (Unified 1P = 3P)!
			if (showPinInOffHand) {
				Matrix4f otherForeM = (arm == HumanoidArm.RIGHT) ? skel.lArmLM() : skel.rArmLM();
				float otherSign = (arm == HumanoidArm.RIGHT) ? -1.0f : 1.0f;
				Vector3f pinSock = grenadePinSocketModelM(itemId);
				poseStack.pushPose();
				poseStack.mulPose(otherForeM);
				submitGrenadePinRingOnly(
					poseStack, collector, ord, restMats, pinSock,
					new Vector3f(-otherSign * 0.018f, -0.415f, -0.038f),
					-76.0f, otherSign * 22.0f, otherSign * 18.0f,
					0.46f, packedLight
				);
				poseStack.popPose();
			}
			return true;
		} else {
			Map<String, Matrix4f> boneMats = resolveEquipmentBones(ord.geo(), ord.meta().unitsPerMeter(), Map.of());
			float scale = (EquipmentAssetRegistry.ID_VOG_17_DROP.equals(itemId) || EquipmentAssetRegistry.ID_HEDP_DROP_MUN.equals(itemId))
				? 0.36f
				: 0.56f;
			float pitchDeg = -86.0f;
			Vector3f sock = computeThirdPersonWristSocketLocal(b.halfSpanY(), b.halfSpanZ(), scale, pitchDeg, sideSign);
			poseStack.translate(sock.x, sock.y, sock.z);
			poseStack.rotateDegrees(Axis.XP, pitchDeg);
			poseStack.scale(scale, scale, scale);
			poseStack.translate(-b.centerX(), -b.centerY(), -b.centerZ());
			submitGeoEquipmentModel(
				poseStack, collector, ord.geo(), ord.textureId(), ord.meta().unitsPerMeter(),
				boneMats, Set.of(), packedLight, 0xFFFFFFFF, null, 0, null, 0, false
			);
		}
		poseStack.popPose();
		return true;
	}

	private static void submitArticulatedSingleHandMedical(
		ArticulatedSkeleton11 skel,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		HumanoidArm arm,
		String itemId,
		ItemStack stack,
		int peerAnimKind,
		boolean isLocal,
		int entityId,
		ClientWorldState worldState,
		long nowMs
	) {
		MedicalModelAssets med = Sector0ClientMod.medicalAssetRegistry().tryGetByItemId(itemId).orElse(null);
		if (med == null) {
			return;
		}
		float animTime = (nowMs & 0xFFFFFL) * 0.001f;
		float traumaP = 0.0f;
		boolean activeTrauma = peerAnimKind == MedicalClientState.ANIM_SELF_BANDAGE
			|| peerAnimKind == MedicalClientState.ANIM_SELF_SURGERY
			|| peerAnimKind == MedicalClientState.ANIM_TREAT_ALLY_KNEEL;
		if (activeTrauma) {
			if (isLocal && Sector0ClientMod.medicalUseAnimController().isActive()) {
				traumaP = Sector0ClientMod.medicalUseAnimController().progress01();
			} else {
				float elapsedS = worldState != null
					? worldState.peerMedicalVisualElapsedSec(entityId, System.nanoTime())
					: ((nowMs % 2800L) * 0.001f);
				traumaP = Math.clamp((elapsedS % 2.8f) / 2.8f, 0.0f, 1.0f);
			}
		}
		String clip = pickMedicalClip(med, itemId, peerAnimKind, traumaP);
		if (activeTrauma) {
			float localU = MedicalPoseAnimator.FirstPersonUseAnimController.resolveTraumaPhaseLocalU(itemId, traumaP);
			float clipLen = med.animations().findClip(clip).map(c -> c.lengthSec() > 1e-4f ? c.lengthSec() : 0.65f).orElse(0.65f);
			animTime = localU * clipLen;
		}
		ResolvedProvisionTiming provTiming = null;
		boolean syringe = MedicalAssetRegistry.isSyringeItem(itemId);
		boolean injectingNow = syringe && peerAnimKind == MedicalClientState.ANIM_SELF_INJECT;
		boolean poppingPillsNow = MedicalAssetRegistry.isBlisterItem(itemId) && peerAnimKind == MedicalClientState.ANIM_SELF_PILLS;
		float injectP = 0.0f;
		float injectDoseFrac = 1.0f;
		float pillsP = 0.0f;
		if (MedicalAssetRegistry.isProvisionItem(itemId)) {
			provTiming = resolveProvisionTimingForEntity(itemId, peerAnimKind, isLocal, entityId, worldState, nowMs);
			if (provTiming.phase() != ProvisionLoopController.Phase.IDLE) {
				clip = ProvisionLoopController.clipNameFor(itemId, provTiming.phase());
				float phaseDur = Math.max(0.05f, ProvisionLoopController.phaseDurationS(itemId, provTiming.phase()));
				float clipLen = med.animations().findClip(clip).map(c -> c.lengthSec() > 1e-4f ? c.lengthSec() : phaseDur).orElse(phaseDur);
				animTime = provTiming.phaseU() * clipLen;
			}
		} else if (injectingNow) {
			if (isLocal && Sector0ClientMod.medicalUseAnimController().isActive()) {
				var useAnim = Sector0ClientMod.medicalUseAnimController();
				injectP = useAnim.progress01();
				injectDoseFrac = useAnim.startDoseFrac01();
			} else {
				float elapsedS = worldState != null
					? worldState.peerMedicalVisualElapsedSec(entityId, System.nanoTime())
					: ((nowMs % 1650L) * 0.001f);
				injectP = Math.clamp(elapsedS / MedicalPoseAnimator.FirstPersonUseAnimController.INJECT_DURATION_S, 0.0f, 1.0f);
			}
		} else if (poppingPillsNow) {
			if (isLocal && Sector0ClientMod.medicalUseAnimController().isActive()) {
				pillsP = Sector0ClientMod.medicalUseAnimController().progress01();
			} else {
				float elapsedS = worldState != null
					? worldState.peerMedicalVisualElapsedSec(entityId, System.nanoTime())
					: ((nowMs % 1450L) * 0.001f);
				pillsP = Math.clamp((elapsedS % 1.45f) / 1.45f, 0.0f, 1.0f);
			}
		}
		Map<String, BoneMotion> motions = new LinkedHashMap<>(med.animations().sampleAll(clip, animTime));
		motions.remove("root");
		if (injectingNow) {
			motions.putAll(MedicalPoseAnimator.computeSyringeInjectBoneMotions(injectP, injectDoseFrac));
		} else if (MedicalAssetRegistry.isBlisterItem(itemId)) {
			int remMask = stack != null && !stack.isEmpty() ? MedicalAssetRegistry.readBlisterMask(stack) : -1;
			if (poppingPillsNow) {
				int poppedMask = (isLocal && Sector0ClientMod.medicalUseAnimController().isActive())
					? Sector0ClientMod.medicalUseAnimController().poppedBlisterMask()
					: 1;
				motions.putAll(MedicalPoseAnimator.computeBlisterPopBoneMotions(itemId, poppedMask, remMask, pillsP));
			} else if (stack != null && !stack.isEmpty()) {
				motions.putAll(MedicalAssetRegistry.buildBlisterStateBoneMotions(itemId, remMask));
			}
		} else if (provTiming != null) {
			applyProvisionStateBoneMotions(
				motions, itemId, stack, provTiming.remainingCharges(),
				provTiming.phase(), provTiming.phaseU(), provTiming.portionsCommitted(),
				arm == HumanoidArm.RIGHT ? 1.0f : -1.0f
			);
		}
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(med.geo(), med.unitsPerMeter(), motions);
		GeoBounds b = computeGeoModelBounds(med.geo(), med.unitsPerMeter(), Map.of());
		float sideSign = arm == HumanoidArm.RIGHT ? 1.0f : -1.0f;
		Matrix4f foreM = arm == HumanoidArm.RIGHT ? skel.rArmLM() : skel.lArmLM();
		boolean drinkProvision = MedicalAssetRegistry.isDrinkProvision(itemId);
		boolean drinkingNow = drinkProvision && peerAnimKind == MedicalClientState.ANIM_SELF_EAT_DRINK
			&& provTiming != null && provTiming.phase() == ProvisionLoopController.Phase.CONSUMING;
		float scale = (MedicalAssetRegistry.ID_ADRENALINE_SYRINGE.equals(itemId) || MedicalAssetRegistry.ID_MORPHINE_SYRINGE.equals(itemId))
			? 0.58f
			: (drinkProvision ? 0.58f : 0.80f);
		boolean rationBar = MedicalAssetRegistry.ID_RATION_BAR.equals(itemId);
		boolean eatingBarNow = rationBar && peerAnimKind == MedicalClientState.ANIM_SELF_EAT_DRINK
			&& provTiming != null && provTiming.phase() == ProvisionLoopController.Phase.CONSUMING;
		boolean flatCard = MedicalAssetRegistry.isBlisterItem(itemId)
			|| MedicalAssetRegistry.ID_FIELD_PLASTER.equals(itemId)
			|| rationBar;
		// Smooth continuous envelopes eliminate 1-frame snaps when entering/exiting drink sips, ration bites, and syringe injections.
		float drinkBlend = drinkingNow
			? smoothstep01(provTiming.phaseU() / 0.22f) * (1.0f - smoothstep01((provTiming.phaseU() - 0.78f) / 0.22f))
			: 0.0f;
		float barEatBlend = eatingBarNow
			? smoothstep01(provTiming.phaseU() / 0.22f) * (1.0f - smoothstep01((provTiming.phaseU() - 0.76f) / 0.24f))
			: 0.0f;
		// Syringe aims directly into the presented opposite forearm across [0.22..0.86] and plunges cleanly across [0.34..0.82]!
		float injectAimBlend = injectingNow
			? smoothstep01((injectP - 0.16f) / 0.14f) * (1.0f - smoothstep01((injectP - 0.82f) / 0.16f))
			: 0.0f;
		float injectPlunge = injectingNow
			? smoothstep01((injectP - 0.30f) / 0.08f) * (1.0f - smoothstep01((injectP - 0.80f) / 0.12f))
			: 0.0f;
		// Drinks sit upright at -96 deg under the lifted 1H carry arm and tilt cleanly ~70 deg back toward mouth (-96 -> -26 deg)!
		// Ration bar tilts smoothly up toward mouth (-54 -> -20 deg) when biting.
		float pitchDeg = syringe
			? -84.0f
			: (rationBar
				? (-54.0f + (-20.0f - -54.0f) * barEatBlend)
				: (flatCard ? -54.0f : (-96.0f + (-26.0f - -96.0f) * drinkBlend)));
		Vector3f sock = computeThirdPersonWristSocketLocal(b.halfSpanY(), b.halfSpanZ(), scale, pitchDeg, sideSign);

		poseStack.pushPose();
		poseStack.mulPose(foreM);
		if (syringe) {
			Quaternionf idleRot = new Quaternionf()
				.rotateX((float) Math.toRadians(pitchDeg))
				.rotateY((float) Math.toRadians(sideSign * 18.0f))
				.rotateZ((float) Math.toRadians(sideSign * -10.0f));
			Vector3f posLocal = new Vector3f(sock);
			if (injectAimBlend > 1e-3f && Math.abs(foreM.determinant()) > 1e-6f) {
				// Aim syringe needle (-Z) cleanly FROM the holding palm DOWN onto the opposite arm's mid-upper forearm
				// (-0.145 m from elbow, well clear of the opposite wrist/palm at -0.33 m).
				Matrix4f otherForeM = arm == HumanoidArm.RIGHT ? skel.lArmLM() : skel.rArmLM();
				Vector3f targetEnt = otherForeM.transformPosition(0.0f, -0.145f, 0.032f, new Vector3f());
				Vector3f targetLocal = new Matrix4f(foreM).invert().transformPosition(targetEnt, new Vector3f());
				Vector3f palmOrigin = new Vector3f(sock).add(-sideSign * 0.015f, -0.012f, -0.018f);
				Vector3f aimDir = targetLocal.sub(palmOrigin, new Vector3f());
				float dist = aimDir.length();
				if (Float.isFinite(dist) && dist > 0.04f) {
					aimDir.div(dist);
					Quaternionf aimRot = new Quaternionf().rotationTo(new Vector3f(0.0f, 0.0f, -1.0f), aimDir);
					if (aimRot.isFinite()) {
						idleRot.slerp(aimRot, injectAimBlend);
						float needleHalfLenM = Math.max(0.055f, b.halfSpanZ() * scale * 0.92f);
						float desiredAdvance = Math.clamp(dist - needleHalfLenM + 0.014f, 0.0f, 0.22f);
						posLocal.lerp(palmOrigin, injectAimBlend);
						posLocal.fma(desiredAdvance * injectPlunge, aimDir);
					}
				}
			}
			poseStack.translate(posLocal.x, posLocal.y, posLocal.z);
			poseStack.rotate(idleRot);
		} else if (flatCard) {
			poseStack.translate(sock.x, sock.y + 0.036f * barEatBlend, sock.z + 0.018f * barEatBlend);
			poseStack.rotateDegrees(Axis.XP, pitchDeg);
			poseStack.rotateDegrees(Axis.YP, sideSign * (-14.0f + 10.0f * barEatBlend));
		} else {
			poseStack.translate(sock.x, sock.y + 0.068f * drinkBlend, sock.z + 0.016f * drinkBlend);
			poseStack.rotateDegrees(Axis.XP, pitchDeg);
			poseStack.rotateDegrees(Axis.YP, sideSign * 12.0f);
		}
		poseStack.scale(scale, scale, scale);
		poseStack.translate(-b.centerX(), -b.centerY(), -b.centerZ());
		submitMedicalGeoModel(poseStack, collector, med, boneMats, packedLight);
		poseStack.popPose();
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
		float pitchDeg = stepGogglesSmoothPitchRender(entityId, gogglesLowered, resolveRenderClockNs());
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

	private static float firstPersonMedicalScale(String itemId) {
		return switch (itemId) {
			case MedicalAssetRegistry.ID_ADRENALINE_SYRINGE, MedicalAssetRegistry.ID_MORPHINE_SYRINGE -> 1.18f;
			case MedicalAssetRegistry.ID_FIELD_PLASTER, MedicalAssetRegistry.ID_ANALGIN_BLISTER,
				MedicalAssetRegistry.ID_CHARCOAL_BLISTER -> 1.15f;
			case MedicalAssetRegistry.ID_ASEPTIC_BANDAGE, MedicalAssetRegistry.ID_TOURNIQUET_CAT -> 1.05f;
			case MedicalAssetRegistry.ID_IFAK_MEDKIT, MedicalAssetRegistry.ID_CMS_KIT -> 0.80f;
			case MedicalAssetRegistry.ID_ALU_SPLINT -> 0.78f;
			case MedicalAssetRegistry.ID_CANTEEN_WATER -> 1.02f;
			case MedicalAssetRegistry.ID_WATER_BOTTLE -> 0.96f;
			case MedicalAssetRegistry.ID_ENERGY_DRINK, MedicalAssetRegistry.ID_TUSHONKA_CAN -> 1.04f;
			case MedicalAssetRegistry.ID_MRE_RATION -> 0.90f;
			case MedicalAssetRegistry.ID_RATION_BAR -> 1.12f;
			default -> 0.92f;
		};
	}

	private static float firstPersonMedicalBasePitchDeg(String itemId) {
		return switch (itemId) {
			case MedicalAssetRegistry.ID_FIELD_PLASTER, MedicalAssetRegistry.ID_ANALGIN_BLISTER,
				MedicalAssetRegistry.ID_CHARCOAL_BLISTER -> -34.0f;
			case MedicalAssetRegistry.ID_RATION_BAR -> -28.0f;
			case MedicalAssetRegistry.ID_ADRENALINE_SYRINGE, MedicalAssetRegistry.ID_MORPHINE_SYRINGE -> -18.0f;
			case MedicalAssetRegistry.ID_TUSHONKA_CAN -> -10.0f;
			case MedicalAssetRegistry.ID_MRE_RATION -> -6.0f;
			default -> -8.0f;
		};
	}

	/**
	 * Resolves centroid-centered 1st-person framing and exterior palm grip anchors for ALL 16 medical
	 * and provision items so every item sits crisply OUTSIDE the 2-segment forearm with zero clipping.
	 */
	public static FirstPersonItemFraming computeFirstPersonMedicalFraming(String itemId, GeoBounds bounds) {
		GeoBounds b = bounds != null ? bounds : GeoBounds.ZERO;
		if (itemId == null) {
			return new FirstPersonItemFraming(
				0.26f, -0.22f, -0.56f, -10.0f, 160.0f, -8.0f, 0.85f, 0.35f, false,
				null, new Vector3f(b.centerX() - b.halfSpanX(), b.centerY(), b.centerZ()), 0.0f, 14.0f, 0.48f
			);
		}
		return switch (itemId) {
			// Two-handed medical kits & MRE ration held cleanly above survival HUD bars with firm exterior side grips
			case MedicalAssetRegistry.ID_IFAK_MEDKIT -> new FirstPersonItemFraming(
				0.02f, -0.155f, -0.58f, -8.0f, 172.0f, 0.0f, 0.64f, 0.40f, true,
				new Vector3f(b.maxX(), b.centerY() - b.halfSpanY() * 0.12f, b.centerZ() + 0.015f),
				new Vector3f(b.minX(), b.centerY() - b.halfSpanY() * 0.12f, b.centerZ() + 0.015f),
				-14.0f, 14.0f, 0.50f
			);
			case MedicalAssetRegistry.ID_CMS_KIT -> new FirstPersonItemFraming(
				0.02f, -0.15f, -0.56f, -22.0f, 174.0f, 0.0f, 0.66f, 0.40f, true,
				new Vector3f(b.maxX(), b.centerY(), b.centerZ() + 0.015f),
				new Vector3f(b.minX(), b.centerY(), b.centerZ() + 0.015f),
				-14.0f, 14.0f, 0.50f
			);
			case MedicalAssetRegistry.ID_ALU_SPLINT -> new FirstPersonItemFraming(
				0.02f, -0.16f, -0.58f, -12.0f, 108.0f, 0.0f, 0.62f, 0.40f, true,
				new Vector3f(b.centerX(), b.centerY(), b.minZ() + b.spanZ() * 0.22f),
				new Vector3f(b.centerX(), b.centerY(), b.maxZ() - b.spanZ() * 0.22f),
				-14.0f, 14.0f, 0.48f
			);
			case MedicalAssetRegistry.ID_MRE_RATION -> new FirstPersonItemFraming(
				0.02f, -0.155f, -0.58f, -8.0f, 172.0f, 0.0f, 0.66f, 0.40f, true,
				new Vector3f(b.maxX(), b.centerY() - b.halfSpanY() * 0.10f, b.centerZ() + 0.012f),
				new Vector3f(b.minX(), b.centerY() - b.halfSpanY() * 0.10f, b.centerZ() + 0.012f),
				-14.0f, 14.0f, 0.50f
			);
			// Compact 1-handed medical items & provisions (exterior lower-right palm anchor firmly hugging rim above HUD!)
			case MedicalAssetRegistry.ID_FIELD_PLASTER -> new FirstPersonItemFraming(
				0.26f, -0.165f, -0.52f, -34.0f, 162.0f, -8.0f, 0.96f, 0.35f, false,
				null, new Vector3f(b.minX(), b.centerY(), b.centerZ() + b.halfSpanZ() * 0.35f), 0.0f, 16.0f, 0.50f
			);
			case MedicalAssetRegistry.ID_ASEPTIC_BANDAGE -> new FirstPersonItemFraming(
				0.26f, -0.17f, -0.54f, -10.0f, 160.0f, -8.0f, 0.86f, 0.35f, false,
				null, new Vector3f(b.minX(), b.centerY() - b.halfSpanY() * 0.20f, b.centerZ() + 0.015f), 0.0f, 16.0f, 0.50f
			);
			case MedicalAssetRegistry.ID_TOURNIQUET_CAT -> new FirstPersonItemFraming(
				0.27f, -0.17f, -0.55f, -18.0f, 154.0f, -8.0f, 0.84f, 0.35f, false,
				null, new Vector3f(b.minX(), b.centerY() - b.halfSpanY() * 0.18f, b.centerZ() + b.halfSpanZ() * 0.30f), 0.0f, 16.0f, 0.50f
			);
			case MedicalAssetRegistry.ID_ANALGIN_BLISTER, MedicalAssetRegistry.ID_CHARCOAL_BLISTER -> new FirstPersonItemFraming(
				0.26f, -0.16f, -0.52f, -38.0f, 162.0f, -8.0f, 0.94f, 0.35f, false,
				null, new Vector3f(b.minX(), b.centerY(), b.centerZ() + b.halfSpanZ() * 0.35f), 0.0f, 16.0f, 0.50f
			);
			case MedicalAssetRegistry.ID_ADRENALINE_SYRINGE, MedicalAssetRegistry.ID_MORPHINE_SYRINGE -> new FirstPersonItemFraming(
				0.27f, -0.165f, -0.54f, -16.0f, 146.0f, -8.0f, 0.86f, 0.35f, false,
				null, new Vector3f(b.minX(), b.centerY(), b.centerZ() + b.halfSpanZ() * 0.40f), 0.0f, 16.0f, 0.50f
			);
			case MedicalAssetRegistry.ID_CANTEEN_WATER -> new FirstPersonItemFraming(
				0.26f, -0.175f, -0.55f, -6.0f, 156.0f, -6.0f, 0.78f, 0.35f, false,
				null, new Vector3f(b.minX(), b.centerY() - b.halfSpanY() * 0.12f, b.centerZ() + 0.015f), 0.0f, 15.0f, 0.50f
			);
			case MedicalAssetRegistry.ID_WATER_BOTTLE -> new FirstPersonItemFraming(
				0.26f, -0.175f, -0.55f, -6.0f, 158.0f, -6.0f, 0.74f, 0.35f, false,
				null, new Vector3f(b.minX(), b.centerY() - b.halfSpanY() * 0.14f, b.centerZ() + 0.015f), 0.0f, 15.0f, 0.50f
			);
			case MedicalAssetRegistry.ID_ENERGY_DRINK -> new FirstPersonItemFraming(
				0.26f, -0.17f, -0.54f, -6.0f, 158.0f, -6.0f, 0.82f, 0.35f, false,
				null, new Vector3f(b.minX(), b.centerY() - b.halfSpanY() * 0.14f, b.centerZ() + 0.015f), 0.0f, 15.0f, 0.50f
			);
			case MedicalAssetRegistry.ID_TUSHONKA_CAN -> new FirstPersonItemFraming(
				0.26f, -0.17f, -0.54f, -12.0f, 160.0f, -6.0f, 0.86f, 0.35f, false,
				null, new Vector3f(b.minX(), b.centerY() - b.halfSpanY() * 0.12f, b.centerZ() + 0.015f), 0.0f, 15.0f, 0.50f
			);
			case MedicalAssetRegistry.ID_RATION_BAR -> new FirstPersonItemFraming(
				0.26f, -0.165f, -0.53f, -28.0f, 162.0f, -8.0f, 0.94f, 0.35f, false,
				null, new Vector3f(b.minX(), b.centerY(), b.centerZ() + b.halfSpanZ() * 0.35f), 0.0f, 16.0f, 0.50f
			);
			default -> new FirstPersonItemFraming(
				0.26f, -0.22f, -0.56f, -10.0f, 160.0f, -8.0f, 0.84f, 0.35f, false,
				null, new Vector3f(b.minX(), b.centerY() - b.halfSpanY() * 0.20f, b.centerZ() + 0.02f), 0.0f, 15.0f, 0.48f
			);
		};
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
		ItemStack stack,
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
		if (activeUse && useAnim.kind() == MedicalPoseAnimator.FirstPersonUseAnimController.Kind.SYRINGE_INJECT) {
			submitFirstPersonSyringeInject(
				poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight, arm, med, useAnim
			);
			return;
		}
		if (activeUse && useAnim.kind() == MedicalPoseAnimator.FirstPersonUseAnimController.Kind.PILL_SWALLOW) {
			submitFirstPersonBlisterPop(
				poseStack, collector, avatarState, skinTex, packedLight, arm, itemId, stack, med, useAnim, nowMs
			);
			return;
		}
		if (activeUse && useAnim.kind() == MedicalPoseAnimator.FirstPersonUseAnimController.Kind.BANDAGE_FINISH) {
			submitFirstPersonTraumaApply(
				poseStack, collector, avatarState, skinTex, packedLight, arm, itemId, med, useAnim
			);
			return;
		}
		ProvisionLoopController prov = Sector0ClientMod.provisionLoopController();
		if (!activeUse && prov.isActive() && itemId.equals(prov.itemId())) {
			submitFirstPersonProvision(
				poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
				arm, itemId, stack, prov, nowMs
			);
			return;
		}

		// Idle hold: real GeoBounds centering + 2-segment bent-elbow arm(s) gripping strictly outside bounds!
		String clipName = med.animations().findClip("idle_hand").isPresent() ? "idle_hand"
			: (med.animations().findClip("inspect_idle").isPresent() ? "inspect_idle" : "idle");
		float animTime = (nowMs & 0xFFFFFL) * 0.001f;
		Map<String, BoneMotion> motions = new LinkedHashMap<>(med.animations().sampleAll(clipName, animTime));
		motions.remove("root");
		if (MedicalAssetRegistry.isBlisterItem(itemId)) {
			int stackMask = -1;
			if (stack != null && !stack.isEmpty()) {
				Minecraft mc = Minecraft.getInstance();
				int slot = (mc != null && mc.player != null) ? mc.player.getInventory().getSelectedSlot() : -1;
				stackMask = slot >= 0
					? Sector0ClientMod.medicalClientState().resolveBlisterMask(slot, stack, nowMs)
					: MedicalAssetRegistry.readBlisterMask(stack);
			}
			if (stackMask >= 0) {
				motions.putAll(MedicalAssetRegistry.buildBlisterStateBoneMotions(itemId, stackMask));
			}
		} else if (MedicalAssetRegistry.isProvisionItem(itemId)) {
			applyProvisionStateBoneMotions(motions, itemId, stack, -1, ProvisionLoopController.Phase.IDLE, 0.0f);
		}
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(med.geo(), med.unitsPerMeter(), motions);
		GeoBounds bounds = computeGeoModelBounds(med.geo(), med.unitsPerMeter(), Map.of());
		FirstPersonItemFraming framing = computeFirstPersonMedicalFraming(itemId, bounds);

		float sideSign = arm == HumanoidArm.RIGHT ? 1.0f : -1.0f;
		float swingSqrt = Mth.sqrt(swingProgress);
		float swingSin = Mth.sin(swingProgress * (float) Math.PI);
		float swingSqrtSin = Mth.sin(swingSqrt * (float) Math.PI);
		double tSec = (nowMs & 0xFFFFFL) * 0.001;
		float breatheY = (float) Math.sin(tSec * 2.0) * 0.005f;
		float breatheRoll = (float) Math.cos(tSec * 1.5) * 0.65f;

		float offsetX = framing.twoHanded() ? 0.0f : (-sideSign * swingSqrtSin * 0.10f);
		float offsetY = -equipProgress * 0.52f + swingSin * 0.07f + breatheY;
		float offsetZ = -swingSqrtSin * 0.12f;
		float extraRollDeg = breatheRoll * framing.breatheRollMul();
		Matrix4f itemMat = buildFirstPersonItemMatrix(
			framing, bounds, sideSign, offsetX, offsetY, offsetZ, 0.0f, 0.0f, extraRollDeg
		);

		if (framing.twoHanded()) {
			Vector3f leftSh = new Vector3f(-0.56f, -0.66f - equipProgress * 0.24f, -0.14f);
			Vector3f rightSh = new Vector3f(0.56f, -0.66f - equipProgress * 0.24f, -0.14f);
			Vector3f leftFist = extendFistTipTowardGrip(
				leftSh, computeFirstPersonArmFistPos(framing, bounds, itemMat, false, 1.0f), 0.048f
			);
			Vector3f rightFist = extendFistTipTowardGrip(
				rightSh, computeFirstPersonArmFistPos(framing, bounds, itemMat, true, 1.0f), 0.048f
			);
			FirstPersonArmRenderer.submitFirstPersonSingleTwoSegmentArm(
				poseStack, collector, avatarState, skinTex, packedLight,
				leftSh, leftFist, framing.leftTwistDeg(), framing.armScale(), false
			);
			FirstPersonArmRenderer.submitFirstPersonSingleTwoSegmentArm(
				poseStack, collector, avatarState, skinTex, packedLight,
				rightSh, rightFist, framing.rightTwistDeg(), framing.armScale(), true
			);
		} else {
			Vector3f shoulder = new Vector3f(sideSign * 0.56f, -0.66f - equipProgress * 0.24f, -0.14f);
			Vector3f fist = extendFistTipTowardGrip(
				shoulder, computeFirstPersonArmFistPos(framing, bounds, itemMat, arm == HumanoidArm.RIGHT, sideSign), 0.044f
			);
			FirstPersonArmRenderer.submitFirstPersonSingleTwoSegmentArm(
				poseStack, collector, avatarState, skinTex, packedLight,
				shoulder, fist, sideSign * framing.rightTwistDeg(), framing.armScale(), arm == HumanoidArm.RIGHT
			);
		}

		poseStack.pushPose();
		applyFirstPersonItemPoseStack(
			poseStack, framing, bounds, sideSign, offsetX, offsetY, offsetZ, 0.0f, 0.0f, extraRollDeg
		);
		submitMedicalGeoModel(poseStack, collector, med, boneMats, packedLight);
		poseStack.popPose();
	}

	/**
	 * Two-handed 2-segment 1st-person blister pop &amp; pill swallow choreography:
	 * off-hand holds the blister angled clearly in lower-left view while main thumb pops exact cell(s),
	 * catches the tablet, and lifts smoothly to mouth with swallow cue.
	 */
	private static void submitFirstPersonBlisterPop(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		HumanoidArm arm,
		String itemId,
		ItemStack stack,
		MedicalModelAssets med,
		MedicalPoseAnimator.FirstPersonUseAnimController useAnim,
		long nowMs
	) {
		float p = useAnim.progress01();
		if (useAnim.consumeMidCueIfReached(0.66f)) {
			MedicalAudioController.playTactileFx(MedicalAudioController.FX_PILL_SWALLOW, 0.78f, 1.0f);
		}
		float sideSign = arm == HumanoidArm.RIGHT ? 1.0f : -1.0f;
		int stackMask = -1;
		if (stack != null && !stack.isEmpty()) {
			Minecraft mc = Minecraft.getInstance();
			int slot = (mc != null && mc.player != null) ? mc.player.getInventory().getSelectedSlot() : -1;
			stackMask = slot >= 0
				? Sector0ClientMod.medicalClientState().resolveBlisterMask(slot, stack, nowMs)
				: MedicalAssetRegistry.readBlisterMask(stack);
		}
		int remMask = useAnim.remainingBlisterMask() >= 0
			? (stackMask >= 0 ? (stackMask & useAnim.remainingBlisterMask()) : useAnim.remainingBlisterMask())
			: (stackMask >= 0 ? stackMask : Byte.toUnsignedInt(MedicalAssetRegistry.defaultBlisterMask(itemId)));
		Map<String, BoneMotion> motions = useAnim.poppedBlisterMask() != 0
			? MedicalPoseAnimator.computeBlisterPopBoneMotions(itemId, useAnim.poppedBlisterMask(), remMask, Math.min(1.0f, p / 0.58f))
			: MedicalAssetRegistry.buildBlisterStateBoneMotions(itemId, remMask);
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(med.geo(), med.unitsPerMeter(), motions);
		GeoBounds bounds = computeGeoModelBounds(med.geo(), med.unitsPerMeter(), Map.of());

		float enter = smoothstep01(p / 0.18f);
		float exit = smoothstep01((p - 0.84f) / 0.16f);
		float env = enter * (1.0f - exit);
		float popPress = (float) Math.sin(Math.clamp((p - 0.18f) / 0.34f, 0.0f, 1.0f) * Math.PI);
		float mouthLift = (float) Math.sin(Math.clamp((p - 0.52f) / 0.38f, 0.0f, 1.0f) * Math.PI);

		float bx = -sideSign * 0.13f * env + sideSign * 0.24f * (1.0f - env);
		float by = -0.20f + 0.02f * env - 0.015f * popPress;
		float bz = -0.50f;
		float bScale = 1.04f;

		// Off-hand holds blister card cleanly from outer edge
		Vector3f offSh = new Vector3f(-sideSign * 0.54f, -0.64f, -0.14f);
		Vector3f offWr = new Vector3f(bx - sideSign * (bounds.halfSpanX() * bScale + 0.045f), by - 0.035f, bz + 0.03f);
		FirstPersonArmRenderer.submitFirstPersonSingleTwoSegmentArm(
			poseStack, collector, avatarState, skinTex, packedLight,
			offSh, offWr, -sideSign * 16.0f, 0.50f, arm != HumanoidArm.RIGHT
		);

		// Main hand presses dome to pop pill, catches underneath, and sweeps smoothly to mouth!
		Vector3f mainSh = new Vector3f(sideSign * 0.54f, -0.64f, -0.14f);
		Vector3f pressPos = new Vector3f(bx + sideSign * 0.05f, by + 0.03f - 0.025f * popPress, bz + 0.03f);
		Vector3f mouthPos = new Vector3f(sideSign * 0.04f, 0.04f, -0.34f);
		Vector3f idlePos = new Vector3f(sideSign * 0.34f, -0.34f, -0.46f);
		Vector3f mainWr;
		if (p < 0.52f) {
			mainWr = lerpVec(idlePos, pressPos, smoothstep01(p / 0.24f));
		} else {
			mainWr = lerpVec(pressPos, mouthPos, mouthLift);
			if (p > 0.84f) {
				mainWr = lerpVec(mainWr, idlePos, exit);
			}
		}
		FirstPersonArmRenderer.submitFirstPersonSingleTwoSegmentArm(
			poseStack, collector, avatarState, skinTex, packedLight,
			mainSh, mainWr, sideSign * (14.0f + 22.0f * mouthLift), 0.50f, arm == HumanoidArm.RIGHT
		);

		poseStack.pushPose();
		poseStack.translate(bx, by, bz);
		poseStack.rotateDegrees(Axis.YP, sideSign * 158.0f);
		poseStack.rotateDegrees(Axis.XP, -42.0f + 8.0f * popPress);
		poseStack.rotateDegrees(Axis.ZP, sideSign * (10.0f * env));
		poseStack.scale(bScale, bScale, bScale);
		poseStack.translate(-bounds.centerX(), -bounds.centerY(), -bounds.centerZ());
		submitMedicalGeoModel(poseStack, collector, med, boneMats, packedLight);
		poseStack.popPose();
	}

	/**
	 * Two-handed 2-segment 1st-person trauma application choreography for ALL 6 trauma items
	 * ({@code field_plaster}, {@code aseptic_bandage}, {@code tourniquet_cat}, {@code alu_splint},
	 * {@code ifak_medkit}, {@code cms_kit}), presenting the opposite 2-segment forearm across lower-center
	 * while the main hand drives each item's real multi-phase {@code .animation.json} clips and tactile SFX.
	 */
	private static void submitFirstPersonTraumaApply(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		HumanoidArm arm,
		String itemId,
		MedicalModelAssets med,
		MedicalPoseAnimator.FirstPersonUseAnimController useAnim
	) {
		float p = useAnim.progress01();
		if (useAnim.consumeMidCueIfReached(0.45f)) {
			var fx = switch (itemId) {
				case MedicalAssetRegistry.ID_FIELD_PLASTER -> MedicalAudioController.FX_PLASTER_STICK;
				case MedicalAssetRegistry.ID_ASEPTIC_BANDAGE -> MedicalAudioController.FX_BANDAGE_WRAP;
				case MedicalAssetRegistry.ID_TOURNIQUET_CAT -> MedicalAudioController.FX_TOURNIQUET_LOCK;
				case MedicalAssetRegistry.ID_ALU_SPLINT -> MedicalAudioController.FX_SPLINT_VELCRO;
				case MedicalAssetRegistry.ID_IFAK_MEDKIT -> MedicalAudioController.FX_IFAK_ZIP;
				case MedicalAssetRegistry.ID_CMS_KIT -> MedicalAudioController.FX_CMS_STAPLE;
				default -> MedicalAudioController.FX_BANDAGE_WRAP;
			};
			MedicalAudioController.playTactileFx(fx, 0.78f, 1.0f);
		}
		float sideSign = arm == HumanoidArm.RIGHT ? 1.0f : -1.0f;
		float enter = smoothstep01(p / 0.18f);
		float exit = smoothstep01((p - 0.84f) / 0.16f);
		float env = enter * (1.0f - exit);

		String phaseClip = MedicalPoseAnimator.FirstPersonUseAnimController.resolveTraumaPhaseClip(itemId, p);
		float localU = MedicalPoseAnimator.FirstPersonUseAnimController.resolveTraumaPhaseLocalU(itemId, p);
		Map<String, BoneMotion> motions = new LinkedHashMap<>();
		var clipOpt = med.animations().findClip(phaseClip);
		if (clipOpt.isPresent()) {
			var clip = clipOpt.get();
			float clipT = clip.lengthSec() > 1e-4f ? (localU * clip.lengthSec()) : 0.0f;
			motions.putAll(clip.sampleAll(clipT));
		}
		motions.remove("root");
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(med.geo(), med.unitsPerMeter(), motions);
		GeoBounds bounds = computeGeoModelBounds(med.geo(), med.unitsPerMeter(), Map.of());

		// Present opposite 2-segment forearm cleanly across lower-center as visible wound/treatment site
		Vector3f oppSh = new Vector3f(-sideSign * 0.58f, -0.52f + 0.14f * env, -0.22f - 0.06f * env);
		Vector3f oppWr = new Vector3f(
			Mth.lerp(env, -sideSign * 0.42f, sideSign * 0.05f),
			Mth.lerp(env, -0.78f, -0.26f),
			Mth.lerp(env, -0.44f, -0.60f)
		);
		Vector3f oppPole = new Vector3f(-sideSign * 0.22f, -0.94f, 0.24f);
		FirstPersonArmRenderer.submitFirstPersonSingleTwoSegmentArm(
			poseStack, collector, avatarState, skinTex, packedLight,
			oppSh, oppWr, oppPole, sideSign * -20.0f, 0.64f, 0.506f, arm != HumanoidArm.RIGHT
		);

		// Compute exact mid-forearm target from 2-bone IK so item motion hugs the real rendered skin!
		float oppDist = oppSh.distance(oppWr);
		float oppSeg = Math.max(6.0f / 16.0f * 0.64f, oppDist * 0.506f);
		var oppIk = FirstPersonArmRenderer.solveTwoBoneArmIk(oppSh, oppWr, oppPole, oppSeg, oppSeg);
		Vector3f site = lerpVec(oppIk.elbow(), oppIk.wrist(), 0.52f);

		float ix = site.x;
		float iy = site.y + 0.075f;
		float iz = site.z + 0.025f;
		float pitch = -18.0f;
		float yaw = sideSign * 158.0f;
		float roll = 0.0f;
		float scale = 0.84f;

		if (MedicalAssetRegistry.ID_ASEPTIC_BANDAGE.equals(itemId)) {
			// Two clean orbital wraps around the presented forearm
			float orbit = Math.clamp((p - 0.24f) / 0.60f, 0.0f, 1.0f) * (float) (Math.PI * 4.0);
			float amp = env * (p >= 0.24f ? 1.0f : 0.35f);
			ix = site.x + sideSign * (float) Math.cos(orbit) * 0.065f * amp;
			iy = site.y + 0.065f + (float) Math.sin(orbit) * 0.052f * amp;
			iz = site.z + 0.035f + (float) Math.sin(orbit) * 0.025f * amp;
			roll = sideSign * (float) Math.cos(orbit) * 28.0f * amp;
			scale = 0.82f;
		} else if (MedicalAssetRegistry.ID_TOURNIQUET_CAT.equals(itemId)) {
			// Cranking windlass rod rhythmically, then snapping lock clip
			float crank = (p >= 0.28f && p <= 0.78f) ? (float) Math.sin(((p - 0.28f) / 0.50f) * Math.PI * 4.0) : 0.0f;
			ix = site.x + sideSign * 0.02f * crank;
			iy = site.y + 0.078f + 0.014f * Math.abs(crank);
			roll = sideSign * 42.0f * crank;
			pitch = -22.0f;
			scale = 0.86f;
		} else if (MedicalAssetRegistry.ID_ALU_SPLINT.equals(itemId)) {
			// Align splint flush along forearm while main hand sweeps straps 1 -> 2 -> 3
			float strapSweep = Math.clamp((p - 0.32f) / 0.52f, 0.0f, 1.0f);
			ix = site.x + sideSign * (-0.04f + 0.08f * strapSweep);
			iy = site.y + 0.068f;
			yaw = sideSign * 106.0f;
			pitch = -10.0f;
			scale = 0.62f;
		} else if (MedicalAssetRegistry.ID_IFAK_MEDKIT.equals(itemId) || MedicalAssetRegistry.ID_CMS_KIT.equals(itemId)) {
			// Firm double compress / surgical staple pulse over wound site
			float pulse = (float) Math.sin(Math.clamp((p - 0.26f) / 0.58f, 0.0f, 1.0f) * Math.PI * 3.0);
			iy = site.y + 0.095f - 0.028f * Math.max(0.0f, pulse) * env;
			pitch = -20.0f - 8.0f * Math.max(0.0f, pulse);
			scale = 0.64f;
		} else {
			// Field plaster peel -> firm press flat onto forearm
			float press = smoothstep01((p - 0.40f) / 0.22f) * (1.0f - exit);
			iy = site.y + 0.095f - 0.036f * press;
			pitch = -34.0f - 10.0f * press;
			scale = 0.96f;
		}

		// Main 2-segment arm gripping exterior right side of trauma item as it works over the forearm
		Vector3f mainSh = new Vector3f(sideSign * 0.56f, -0.62f, -0.14f);
		Vector3f mainWr = new Vector3f(
			ix + sideSign * (bounds.halfSpanX() * scale + 0.050f),
			iy - 0.025f,
			iz + 0.045f
		);
		FirstPersonArmRenderer.submitFirstPersonSingleTwoSegmentArm(
			poseStack, collector, avatarState, skinTex, packedLight,
			mainSh, mainWr, sideSign * (14.0f + roll * 0.45f), 0.52f, arm == HumanoidArm.RIGHT
		);

		poseStack.pushPose();
		poseStack.translate(ix, iy, iz);
		poseStack.rotateDegrees(Axis.YP, yaw);
		poseStack.rotateDegrees(Axis.XP, pitch);
		poseStack.rotateDegrees(Axis.ZP, roll);
		poseStack.scale(scale, scale, scale);
		poseStack.translate(-bounds.centerX(), -bounds.centerY(), -bounds.centerZ());
		submitMedicalGeoModel(poseStack, collector, med, boneMats, packedLight);
		poseStack.popPose();
	}

	/**
	 * Tarkov-style articulated dual-arm 1st-person eating &amp; drinking renderer for all 6 provisions.
	 * Drives child bones directly from each provision's real Bedrock {@code .animation.json} clip
	 * while tracking moving caps, tabs, tear strips, pull rings, wrappers, and spoons via 2-point arm IK.
	 */
	private static void submitFirstPersonProvision(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderer<?> avatarRenderer,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		HumanoidArm arm,
		String itemId,
		ItemStack stack,
		ProvisionLoopController prov,
		long nowMs
	) {
		MedicalModelAssets med = Sector0ClientMod.medicalAssetRegistry().tryGetByItemId(itemId).orElse(null);
		if (med == null) {
			return;
		}
		ProvisionLoopController.Phase phase = prov.phase();
		float animTime = prov.renderPhaseTimeS();
		float phaseDur = Math.max(0.05f, prov.currentPhaseDurationS());
		float u = Math.clamp(animTime / phaseDur, 0.0f, 1.0f);

		String clipName = prov.activeClipName();
		Map<String, BoneMotion> motions = new LinkedHashMap<>();
		var clipOpt = med.animations().findClip(clipName);
		if (clipOpt.isPresent()) {
			var clip = clipOpt.get();
			// Scale clip playback proportionally to phase duration so slowed provisions (e.g. water_bottle) never loop twice per sip.
			float clipTime = clip.lengthSec() > 1e-4f ? (u * clip.lengthSec()) : animTime;
			motions.putAll(clip.sampleAll(clipTime));
		}
		// Drive 1P framing exclusively from computeFirstPersonProvisionOffset so root tracks never double-tilt or clip near-plane.
		motions.remove("root");
		float sideSign = arm == HumanoidArm.RIGHT ? 1.0f : -1.0f;
		applyProvisionStateBoneMotions(
			motions, itemId, stack, prov.localRemainingCharges(), phase, u, prov.portionsCommitted(), sideSign
		);
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(med.geo(), med.unitsPerMeter(), motions);

		FirstPersonHandOffset off = MedicalPoseAnimator.computeFirstPersonProvisionOffset(itemId, phase, animTime);
		float scale = firstPersonMedicalScale(itemId);
		float extraPitchDeg = firstPersonMedicalBasePitchDeg(itemId);
		float idleBreatheY = (float) Math.sin(((nowMs & 0xFFFFFL) * 0.001) * 1.9) * 0.004f;

		float itemX = sideSign * (0.26f + off.dx());
		float itemY = -0.31f + idleBreatheY + off.dy();
		float itemZ = -0.62f + off.dz();
		float itemYawDeg = sideSign * -24.0f + 180.0f + sideSign * off.yawDeg();
		float itemPitchDeg = extraPitchDeg + off.pitchDeg();
		float itemRollDeg = sideSign * -10.0f + sideSign * off.rollDeg();

		Matrix4f itemCamMat = new Matrix4f()
			.translate(itemX, itemY, itemZ)
			.rotateY((float) Math.toRadians(itemYawDeg))
			.rotateX((float) Math.toRadians(itemPitchDeg))
			.rotateZ((float) Math.toRadians(itemRollDeg))
			.scale(scale, scale, scale);

		// Main arm firmly grips the provision body cleanly above the survival HUD bars.
		Vector3f mainShoulder = new Vector3f(sideSign * 0.64f, -0.66f, -0.22f);
		Vector3f mainFallback = new Vector3f(itemX + sideSign * 0.05f, itemY + 0.02f, itemZ + 0.015f);
		Vector3f mainFist = switch (itemId) {
			case MedicalAssetRegistry.ID_CANTEEN_WATER ->
				resolveBonePointInCamSpace(itemCamMat, boneMats, "body_olive", sideSign * 1.25f, 1.45f, 0.25f, mainFallback);
			case MedicalAssetRegistry.ID_WATER_BOTTLE ->
				resolveBonePointInCamSpace(itemCamMat, boneMats, "bottle_glass", sideSign * 0.95f, 1.75f, 0.25f, mainFallback);
			case MedicalAssetRegistry.ID_ENERGY_DRINK ->
				resolveBonePointInCamSpace(itemCamMat, boneMats, "can_body", sideSign * 0.85f, 1.75f, 0.25f, mainFallback);
			case MedicalAssetRegistry.ID_MRE_RATION ->
				resolveBonePointInCamSpace(itemCamMat, boneMats, "pouch_body", sideSign * 1.65f, 1.85f, 0.30f, mainFallback);
			case MedicalAssetRegistry.ID_TUSHONKA_CAN ->
				resolveBonePointInCamSpace(itemCamMat, boneMats, "can_body", sideSign * 1.25f, 1.15f, 0.25f, mainFallback);
			case MedicalAssetRegistry.ID_RATION_BAR ->
				resolveBonePointInCamSpace(itemCamMat, boneMats, "wrapper_base", sideSign * 0.55f, 0.15f, 1.35f, mainFallback);
			default -> mainFallback;
		};
		mainFist.add(sideSign * 0.014f, -0.008f, 0.008f);
		submitFirstPersonArmBetween(
			poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
			mainShoulder, mainFist, sideSign * 14.0f, 0.54f, arm == HumanoidArm.RIGHT
		);

		// Articulated off-arm choreography entering cleanly from lower-left without blocking crosshair.
		Vector3f offShoulder = new Vector3f(-sideSign * 0.76f, -0.80f, -0.38f);
		Vector3f offRest = new Vector3f(-sideSign * 0.62f, -0.96f, -0.46f);
		Vector3f offHoldLow = new Vector3f(-sideSign * 0.34f, -0.58f, -0.60f);
		Vector3f offFist = new Vector3f(offRest);
		float offTwistDeg = -sideSign * 16.0f;

		switch (itemId) {
			case MedicalAssetRegistry.ID_WATER_BOTTLE -> {
				Vector3f capWait = new Vector3f(-sideSign * 0.32f, -0.58f + (float) Math.sin(u * Math.PI * 2.0) * 0.010f, -0.60f);
				if (phase == ProvisionLoopController.Phase.OPENING) {
					Vector3f capPos = resolveBonePointInCamSpace(itemCamMat, boneMats, "cap", 0.0f, 5.88f, 0.0f, offHoldLow);
					capPos.add(-sideSign * 0.028f, -0.024f, 0.018f);
					float enter = smoothstep01(u / 0.22f);
					float stow = smoothstep01((u - 0.80f) / 0.20f);
					offFist = lerpVec(lerpVec(offRest, capPos, enter), capWait, stow);
					offTwistDeg = -sideSign * (14.0f + 26.0f * (float) Math.sin(u * Math.PI * 3.5) * smoothstep01((u - 0.14f) / 0.18f) * (1.0f - stow));
				} else if (phase == ProvisionLoopController.Phase.CONSUMING) {
					offFist = capWait;
				} else if (phase == ProvisionLoopController.Phase.CLOSING) {
					Vector3f capPos = resolveBonePointInCamSpace(itemCamMat, boneMats, "cap", 0.0f, 5.88f, 0.0f, offHoldLow);
					capPos.add(-sideSign * 0.028f, -0.024f, 0.018f);
					float enterC = smoothstep01(u / 0.18f);
					float exitC = smoothstep01((u - 0.68f) / 0.32f);
					offFist = lerpVec(lerpVec(capWait, capPos, enterC), offRest, exitC);
					offTwistDeg = -sideSign * (14.0f - 25.0f * (float) Math.sin(u * Math.PI * 3.5) * (1.0f - exitC));
				}
			}
			case MedicalAssetRegistry.ID_CANTEEN_WATER -> {
				Vector3f cradlePos = resolveBonePointInCamSpace(itemCamMat, boneMats, "body_olive", -sideSign * 1.45f, 0.85f, 0.25f, offHoldLow);
				cradlePos.add(-sideSign * 0.026f, -0.030f, 0.018f);
				if (phase == ProvisionLoopController.Phase.OPENING) {
					Vector3f capPos = resolveBonePointInCamSpace(itemCamMat, boneMats, "cap", 0.0f, 4.92f, 0.0f, offHoldLow);
					capPos.add(-sideSign * 0.026f, -0.022f, 0.018f);
					float enter = smoothstep01(u / 0.20f);
					float release = smoothstep01((u - 0.70f) / 0.30f);
					offFist = lerpVec(lerpVec(offRest, capPos, enter), cradlePos, release);
					offTwistDeg = -sideSign * (16.0f + 26.0f * (float) Math.sin(u * Math.PI * 3.5) * (1.0f - release));
				} else if (phase == ProvisionLoopController.Phase.CONSUMING) {
					offFist = cradlePos;
					offTwistDeg = -sideSign * 18.0f;
				} else if (phase == ProvisionLoopController.Phase.CLOSING) {
					Vector3f capPos = resolveBonePointInCamSpace(itemCamMat, boneMats, "cap", 0.0f, 4.92f, 0.0f, offHoldLow);
					capPos.add(-sideSign * 0.026f, -0.022f, 0.018f);
					float reach = smoothstep01(u / 0.22f);
					float exitC = smoothstep01((u - 0.68f) / 0.32f);
					offFist = lerpVec(lerpVec(cradlePos, capPos, reach), offRest, exitC);
					offTwistDeg = -sideSign * (16.0f - 24.0f * (float) Math.sin(u * Math.PI * 3.5) * (1.0f - exitC));
				}
			}
			case MedicalAssetRegistry.ID_ENERGY_DRINK -> {
				if (phase == ProvisionLoopController.Phase.OPENING) {
					Vector3f tabPos = resolveBonePointInCamSpace(itemCamMat, boneMats, "tab_lever", 0.0f, 4.98f, 0.35f, offHoldLow);
					tabPos.add(-sideSign * 0.024f, -0.022f, 0.018f);
					float enter = smoothstep01(u / 0.22f);
					float exit = smoothstep01((u - 0.64f) / 0.36f);
					offFist = lerpVec(lerpVec(offRest, tabPos, enter), offRest, exit);
					offTwistDeg = -sideSign * (24.0f - 18.0f * smoothstep01((u - 0.24f) / 0.36f));
				}
			}
			case MedicalAssetRegistry.ID_MRE_RATION -> {
				if (phase == ProvisionLoopController.Phase.OPENING) {
					Vector3f stripPos = resolveBonePointInCamSpace(itemCamMat, boneMats, "tear_strip", sideSign * 0.90f, 5.72f, -0.15f, offHoldLow);
					stripPos.add(-sideSign * 0.032f, -0.026f, 0.016f);
					float enter = smoothstep01(u / 0.18f);
					float discard = smoothstep01((u - 0.80f) / 0.20f);
					offFist = lerpVec(lerpVec(offRest, stripPos, enter), offRest, discard);
					offTwistDeg = -sideSign * (12.0f + 22.0f * smoothstep01((u - 0.18f) / 0.62f));
				} else if (phase == ProvisionLoopController.Phase.CONSUMING) {
					if (!isProvisionSpoonVisible(phase, prov.portionsCommitted(), u)) {
						offFist = new Vector3f(offRest);
					} else {
						offFist = resolveProvisionSpoonFistPos(itemCamMat, boneMats, itemId, sideSign, offHoldLow);
						offTwistDeg = -sideSign * (12.0f + 8.0f * (float) Math.sin(u * Math.PI));
					}
				} else if (phase == ProvisionLoopController.Phase.CLOSING) {
					Vector3f foldPos = resolveBonePointInCamSpace(itemCamMat, boneMats, "pouch_body", -sideSign * 0.35f, 4.95f, -0.25f, offHoldLow);
					foldPos.add(-sideSign * 0.028f, -0.026f, 0.016f);
					float enterC = smoothstep01(u / 0.20f);
					float exitC = smoothstep01((u - 0.62f) / 0.38f);
					offFist = lerpVec(lerpVec(offRest, foldPos, enterC), offRest, exitC);
					offTwistDeg = -sideSign * 26.0f;
				}
			}
			case MedicalAssetRegistry.ID_TUSHONKA_CAN -> {
				if (phase == ProvisionLoopController.Phase.OPENING) {
					Vector3f ringPos = resolveBonePointInCamSpace(itemCamMat, boneMats, "pull_ring", 0.0f, 3.12f, 0.10f, offHoldLow);
					ringPos.add(-sideSign * 0.030f, -0.024f, 0.016f);
					float enter = smoothstep01(u / 0.18f);
					float release = smoothstep01((u - 0.80f) / 0.20f);
					offFist = lerpVec(lerpVec(offRest, ringPos, enter), offRest, release);
					offTwistDeg = -sideSign * (10.0f + 24.0f * smoothstep01((u - 0.22f) / 0.58f));
				} else if (phase == ProvisionLoopController.Phase.CONSUMING) {
					if (!isProvisionSpoonVisible(phase, prov.portionsCommitted(), u)) {
						offFist = new Vector3f(offRest);
					} else {
						offFist = resolveProvisionSpoonFistPos(itemCamMat, boneMats, itemId, sideSign, offHoldLow);
						offTwistDeg = -sideSign * (12.0f + 8.0f * (float) Math.sin(u * Math.PI));
					}
				} else if (phase == ProvisionLoopController.Phase.CLOSING) {
					offFist = lerpVec(offHoldLow, offRest, smoothstep01(u / 0.50f));
				}
			}
			case MedicalAssetRegistry.ID_RATION_BAR -> {
				if (phase == ProvisionLoopController.Phase.OPENING) {
					Vector3f wrapPos = resolveBonePointInCamSpace(itemCamMat, boneMats, "wrapper_top", 0.0f, 0.45f, -1.25f, offHoldLow);
					wrapPos.add(-sideSign * 0.026f, -0.024f, 0.016f);
					float enter = smoothstep01(u / 0.22f);
					float exit = smoothstep01((u - 0.78f) / 0.22f);
					offFist = lerpVec(lerpVec(offRest, wrapPos, enter), offRest, exit);
					offTwistDeg = -sideSign * (14.0f + 18.0f * smoothstep01((u - 0.22f) / 0.55f));
				}
			}
			default -> {
			}
		}

		if (offFist.y > -0.92f) {
			float offArmScale = (MedicalAssetRegistry.ID_MRE_RATION.equals(itemId) || MedicalAssetRegistry.ID_TUSHONKA_CAN.equals(itemId))
				&& phase == ProvisionLoopController.Phase.CONSUMING
				? 0.42f
				: 0.45f;
			submitFirstPersonArmBetween(
				poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
				offShoulder, offFist, offTwistDeg, offArmScale, arm.getOpposite() == HumanoidArm.RIGHT
			);
		}

		poseStack.pushPose();
		poseStack.translate(itemX, itemY, itemZ);
		poseStack.rotateDegrees(Axis.YP, itemYawDeg);
		poseStack.rotateDegrees(Axis.XP, itemPitchDeg);
		poseStack.rotateDegrees(Axis.ZP, itemRollDeg);
		poseStack.scale(scale, scale, scale);
		submitMedicalGeoModel(poseStack, collector, med, boneMats, packedLight);
		poseStack.popPose();
	}

	static final float PROVISION_SPOON_FIRST_APPEAR_U = 0.22f;
	static final float PROVISION_SPOON_FIRST_SETTLE_U = 0.42f;

	static boolean isProvisionSpoonVisible(
		ProvisionLoopController.Phase phase,
		int portionsCommitted,
		float phaseProgress01
	) {
		if (phase != ProvisionLoopController.Phase.CONSUMING) {
			return false;
		}
		return portionsCommitted > 0 || phaseProgress01 >= PROVISION_SPOON_FIRST_APPEAR_U;
	}

	static BoneMotion computeProvisionSpoonBoneMotion(
		BoneMotion baseMotion,
		ProvisionLoopController.Phase phase,
		int portionsCommitted,
		float phaseProgress01,
		float sideSign
	) {
		if (!isProvisionSpoonVisible(phase, portionsCommitted, phaseProgress01)) {
			return BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f);
		}
		BoneMotion src = baseMotion != null ? baseMotion : BoneMotion.ZERO;
		float enterT = portionsCommitted > 0
			? 1.0f
			: smoothstep01((phaseProgress01 - PROVISION_SPOON_FIRST_APPEAR_U)
				/ (PROVISION_SPOON_FIRST_SETTLE_U - PROVISION_SPOON_FIRST_APPEAR_U));
		float revealScale = portionsCommitted > 0
			? 1.0f
			: smoothstep01((phaseProgress01 - PROVISION_SPOON_FIRST_APPEAR_U) / 0.06f);
		// Bring spoon in together with the off-hand from lower-left so it never pops into mid-air detached from the hand.
		float entryLag = 1.0f - enterT;
		float dx = src.dx() - sideSign * 4.0f * entryLag;
		float dy = src.dy() - 4.4f * entryLag;
		float dz = src.dz() + 0.6f * entryLag;
		// Tilt upper handle toward off-hand forearm (+Z_rot in model space -> camera -X for right-handed player) instead of away.
		float alignedRotZ = sideSign * (float) Math.toRadians(24.0f);
		return new BoneMotion(
			dx, dy, dz,
			src.rotXRad(), src.rotYRad(), alignedRotZ,
			src.scaleX() * revealScale, src.scaleY() * revealScale, src.scaleZ() * revealScale
		);
	}

	static Vector3f resolveProvisionSpoonFistPos(
		Matrix4f itemCamMat,
		Map<String, Matrix4f> boneMats,
		String itemId,
		float sideSign,
		Vector3f fallbackCamPos
	) {
		Vector3f handlePos = MedicalAssetRegistry.ID_MRE_RATION.equals(itemId)
			? resolveBonePointInCamSpace(itemCamMat, boneMats, "spoon", -0.62f, 4.42f, -0.03f, fallbackCamPos)
			: resolveBonePointInCamSpace(itemCamMat, boneMats, "spoon", 0.0f, 2.82f, 1.80f, fallbackCamPos);
		handlePos.add(-sideSign * 0.012f, -0.008f, 0.008f);
		// Near-plane-only Z safety guard so the off-hand stays rigidly locked to the spoon handle all the way up to mouth height.
		handlePos.z = Math.min(handlePos.z, -0.24f);
		return handlePos;
	}

	private static void applyProvisionStateBoneMotions(
		Map<String, BoneMotion> motions,
		String itemId,
		ItemStack stack,
		int optimisticRemainingCharges,
		ProvisionLoopController.Phase phase,
		float phaseProgress01
	) {
		applyProvisionStateBoneMotions(motions, itemId, stack, optimisticRemainingCharges, phase, phaseProgress01, 0, 1.0f);
	}

	private static void applyProvisionStateBoneMotions(
		Map<String, BoneMotion> motions,
		String itemId,
		ItemStack stack,
		int optimisticRemainingCharges,
		ProvisionLoopController.Phase phase,
		float phaseProgress01,
		int portionsCommitted,
		float sideSign
	) {
		int maxCharges = Math.max(1, stack != null && !stack.isEmpty()
			? MedicalAssetRegistry.readMaxCharges(stack)
			: MedicalAssetRegistry.defaultInitialCharges(itemId));
		int curCharges = optimisticRemainingCharges >= 0
			? optimisticRemainingCharges
			: (stack != null && !stack.isEmpty() ? MedicalAssetRegistry.readCharges(stack) : maxCharges);
		curCharges = Math.clamp(curCharges, 0, maxCharges);

		float baseFill = (float) curCharges / maxCharges;
		float fill01 = baseFill;
		if (phase == ProvisionLoopController.Phase.CONSUMING) {
			float drainU = smoothstep01((phaseProgress01 - 0.25f) / 0.57f);
			fill01 = Mth.lerp(drainU, baseFill, Math.max(0.0f, (curCharges - 1.0f) / maxCharges));
		}

		switch (itemId) {
			case MedicalAssetRegistry.ID_WATER_BOTTLE -> {
				float ly = fill01 <= 0.02f ? 0.0f : Math.max(0.08f, fill01);
				motions.put("liquid_lvl", BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 1.0f, ly, 1.0f));
			}
			case MedicalAssetRegistry.ID_ENERGY_DRINK -> {
				if (phase == ProvisionLoopController.Phase.CLOSING) {
					motions.put("tab_lever", new BoneMotion(0.0f, 0.0f, 0.0f, (float) Math.toRadians(12.0f), 0.0f, 0.0f));
				}
			}
			case MedicalAssetRegistry.ID_MRE_RATION -> {
				motions.put("spoon", computeProvisionSpoonBoneMotion(
					motions.get("spoon"), phase, portionsCommitted, phaseProgress01, sideSign
				));
				if (phase == ProvisionLoopController.Phase.CLOSING && curCharges == 0) {
					motions.put("food_chunk", BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));
				}
			}
			case MedicalAssetRegistry.ID_TUSHONKA_CAN -> {
				float my = fill01 <= 0.02f ? 0.0f : Math.max(0.12f, fill01);
				motions.put("meat_level", BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 1.0f, my, 1.0f));
				motions.put("spoon", computeProvisionSpoonBoneMotion(
					motions.get("spoon"), phase, portionsCommitted, phaseProgress01, sideSign
				));
				if (phase == ProvisionLoopController.Phase.CLOSING) {
					float openRad = (float) Math.toRadians(105.0f);
					motions.put("lid", new BoneMotion(0.0f, 0.0f, 0.0f, openRad, 0.0f, 0.0f));
					motions.put("pull_ring", new BoneMotion(0.0f, 1.85f, 2.35f, openRad, 0.0f, 0.0f));
				}
			}
			case MedicalAssetRegistry.ID_RATION_BAR -> {
				if (phase == ProvisionLoopController.Phase.IDLE && curCharges <= 1) {
					motions.put("bar_piece_1", BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));
				} else if (phase == ProvisionLoopController.Phase.CONSUMING && curCharges <= 1) {
					motions.put("bar_piece_1", BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));
					if (phaseProgress01 >= 0.48f) {
						motions.put("bar_piece_2", BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));
					}
				} else if (phase == ProvisionLoopController.Phase.CLOSING) {
					motions.put("wrapper_top", BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));
					motions.put("bar_piece_1", BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));
					if (curCharges == 0) {
						motions.put("bar_piece_2", BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));
					}
				}
			}
			default -> {
			}
		}
	}

	private static Vector3f resolveBonePointInCamSpace(
		Matrix4f itemCamMat,
		Map<String, Matrix4f> boneMats,
		String boneName,
		float gx,
		float gy,
		float gz,
		Vector3f fallbackCamPos
	) {
		Matrix4f bm = boneMats != null ? boneMats.get(boneName) : null;
		if (bm == null) {
			return new Vector3f(fallbackCamPos);
		}
		Vector3f p = new Vector3f(gx, gy, gz);
		bm.transformPosition(p);
		itemCamMat.transformPosition(p);
		return p.isFinite() ? p : new Vector3f(fallbackCamPos);
	}

	private static Vector3f lerpVec(Vector3f a, Vector3f b, float t) {
		float c = Math.clamp(Float.isFinite(t) ? t : 0.0f, 0.0f, 1.0f);
		return new Vector3f(
			Mth.lerp(c, a.x, b.x),
			Mth.lerp(c, a.y, b.y),
			Mth.lerp(c, a.z, b.z)
		);
	}

	/**
	 * Visceral 4-phase 1st-person syringe injection directly into the opposite forearm:
	 * <ol>
	 *   <li>{@code 0.00..0.22}: sweep opposite forearm horizontally across lower-center-left, position syringe, slide &amp; hide cap.</li>
	 *   <li>{@code 0.22..0.36}: wind-up pullback -> snappy {@code easeInCubic} plunge burying needle into forearm -> contact SFX, forearm flinch &amp; camera trauma.</li>
	 *   <li>{@code 0.36..0.78}: needle locked in skin while plunger depresses &amp; liquid drains through translucent glass barrel with micro-tremor.</li>
	 *   <li>{@code 0.78..1.00}: crisp needle extraction with slight skin-tug kick and smooth return of both arms.</li>
	 * </ol>
	 */
	private static void submitFirstPersonSyringeInject(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderer<?> avatarRenderer,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		HumanoidArm arm,
		MedicalModelAssets med,
		MedicalPoseAnimator.FirstPersonUseAnimController useAnim
	) {
		if (useAnim.consumeJabImpactIfReached()) {
			MedicalAudioController.playTactileFx(MedicalAudioController.FX_SYRINGE_INJECT, 0.85f, 1.0f);
			Sector0ClientMod.cameraShake().addTrauma(0.16f);
		}
		float p = useAnim.progress01();
		float sideSign = arm == HumanoidArm.RIGHT ? 1.0f : -1.0f;

		// Needle axis direction (-Z_geo) under YP = sideSign * 74 deg, XP = -36 deg (no +180 flip!).
		float ndx = -sideSign * 0.778f;
		float ndy = -0.588f;
		float ndz = -0.223f;

		float raiseT;
		if (p < 0.22f) {
			raiseT = smoothstep01(p / 0.22f);
		} else if (p > 0.86f) {
			raiseT = 1.0f - smoothstep01((p - 0.86f) / 0.14f);
		} else {
			raiseT = 1.0f;
		}

		// Sharp forearm flinch right at needle contact (p = 0.34), settling smoothly into steady pressure.
		float flinch = p >= MedicalPoseAnimator.FirstPersonUseAnimController.INJECT_CONTACT_PROGRESS
			? (float) Math.exp(-(p - MedicalPoseAnimator.FirstPersonUseAnimController.INJECT_CONTACT_PROGRESS) * 24.0f)
				* Math.min(1.0f, (p - MedicalPoseAnimator.FirstPersonUseAnimController.INJECT_CONTACT_PROGRESS) / 0.025f)
			: 0.0f;

		float drainU = Math.clamp((p - 0.36f) / 0.42f, 0.0f, 1.0f);
		float drainEase = drainU * drainU * (3.0f - 2.0f * drainU);
		float tremorEnv = (p >= 0.36f && p <= 0.78f) ? (float) Math.sin(drainU * Math.PI) : 0.0f;
		float tremX = (float) Math.sin(p * 115.0f) * 0.0022f * tremorEnv;
		float tremY = (float) Math.cos(p * 143.0f) * 0.0020f * tremorEnv;

		float tug = (p >= 0.78f && p <= 0.86f)
			? (float) Math.sin(((p - 0.78f) / 0.08f) * Math.PI)
			: 0.0f;

		// Opposite forearm swept across lower-center-left presenting mid-forearm at (-sideSign*0.16, -0.27, -0.56).
		Vector3f oppShoulder = new Vector3f(
			-sideSign * 0.62f,
			-0.54f + 0.17f * raiseT,
			-0.26f - 0.06f * raiseT
		);
		Vector3f oppFist = new Vector3f(
			Mth.lerp(raiseT, -sideSign * 0.44f, sideSign * 0.06f)
				- sideSign * 0.018f * flinch + sideSign * 0.008f * tug + tremX * 0.6f,
			Mth.lerp(raiseT, -0.82f, -0.22f)
				- 0.028f * flinch - 0.006f * tremorEnv + 0.014f * tug + tremY * 0.6f,
			Mth.lerp(raiseT, -0.44f, -0.66f)
				- 0.010f * flinch + 0.004f * tug
		);
		Vector3f oppPole = new Vector3f(-sideSign * 0.20f, -0.95f, 0.25f);
		FirstPersonArmRenderer.submitFirstPersonSingleTwoSegmentArm(
			poseStack, collector, avatarState, skinTex, packedLight,
			oppShoulder, oppFist, oppPole, sideSign * -22.0f, 0.70f, 0.506f, arm.getOpposite() == HumanoidArm.RIGHT
		);

		// Solve exact 2-segment forearm injection midpoint so the syringe needle buries cleanly into rendered skin!
		float oppDist = oppShoulder.distance(oppFist);
		float oppSegLen = Math.max(6.0f / 16.0f * 0.70f, oppDist * 0.506f);
		var oppIk = FirstPersonArmRenderer.solveTwoBoneArmIk(oppShoulder, oppFist, oppPole, oppSegLen, oppSegLen);
		Vector3f foreSite = lerpVec(oppIk.elbow(), oppIk.wrist(), 0.52f);
		// Syringe origin offset along -needle axis so needle tip sits cleanly embedded in top forearm surface.
		float lockX = foreSite.x - ndx * 0.15f;
		float lockY = foreSite.y + 0.045f - ndy * 0.15f;
		float lockZ = foreSite.z - ndz * 0.15f;
		float poiseDist = 0.11f;
		float poiseX = lockX - ndx * poiseDist;
		float poiseY = lockY - ndy * poiseDist;
		float poiseZ = lockZ - ndz * poiseDist;
		float idleX = sideSign * 0.30f;
		float idleY = -0.34f;
		float idleZ = -0.52f;

		float sx;
		float sy;
		float sz;
		float yawDeg;
		float pitchDeg;
		float rollDeg;
		if (p < 0.22f) {
			float t = smoothstep01(p / 0.22f);
			sx = Mth.lerp(t, idleX, poiseX);
			sy = Mth.lerp(t, idleY, poiseY);
			sz = Mth.lerp(t, idleZ, poiseZ);
			yawDeg = sideSign * Mth.lerp(t, 28.0f, 74.0f);
			pitchDeg = Mth.lerp(t, -18.0f, -36.0f);
			rollDeg = sideSign * Mth.lerp(t, -8.0f, 8.0f);
		} else if (p < 0.27f) {
			float w = smoothstep01((p - 0.22f) / 0.05f);
			float pull = 0.045f * w;
			sx = poiseX - ndx * pull;
			sy = poiseY - ndy * pull;
			sz = poiseZ - ndz * pull;
			yawDeg = sideSign * 74.0f;
			pitchDeg = -36.0f + 5.0f * w;
			rollDeg = sideSign * 8.0f;
		} else if (p < 0.36f) {
			float u = (p - 0.27f) / 0.09f;
			float plunge = u * u * u; // easeInCubic accelerating into hard stop
			float startX = poiseX - ndx * 0.045f;
			float startY = poiseY - ndy * 0.045f;
			float startZ = poiseZ - ndz * 0.045f;
			sx = Mth.lerp(plunge, startX, lockX);
			sy = Mth.lerp(plunge, startY, lockY);
			sz = Mth.lerp(plunge, startZ, lockZ);
			yawDeg = sideSign * 74.0f;
			pitchDeg = Mth.lerp(plunge, -31.0f, -36.0f);
			rollDeg = sideSign * 8.0f;
		} else if (p < 0.78f) {
			float push = 0.008f * drainEase;
			sx = lockX + ndx * push + tremX;
			sy = lockY + ndy * push - 0.012f * flinch + tremY;
			sz = lockZ + ndz * push;
			yawDeg = sideSign * 74.0f;
			pitchDeg = -36.0f - 2.0f * drainEase;
			rollDeg = sideSign * 8.0f;
		} else if (p < 0.87f) {
			float u = (p - 0.78f) / 0.09f;
			float e = 1.0f - (1.0f - u) * (1.0f - u) * (1.0f - u);
			float pull = 0.13f * e;
			sx = lockX - ndx * pull;
			sy = lockY - ndy * pull;
			sz = lockZ - ndz * pull;
			yawDeg = sideSign * 74.0f;
			pitchDeg = Mth.lerp(e, -38.0f, -34.0f);
			rollDeg = sideSign * 8.0f;
		} else {
			float r = smoothstep01((p - 0.87f) / 0.13f);
			float extX = lockX - ndx * 0.13f;
			float extY = lockY - ndy * 0.13f;
			float extZ = lockZ - ndz * 0.13f;
			sx = Mth.lerp(r, extX, idleX);
			sy = Mth.lerp(r, extY, idleY);
			sz = Mth.lerp(r, extZ, idleZ);
			yawDeg = sideSign * Mth.lerp(r, 74.0f, 28.0f);
			pitchDeg = Mth.lerp(r, -34.0f, -18.0f);
			rollDeg = sideSign * Mth.lerp(r, 8.0f, -8.0f);
		}

		// Main hand gripping the syringe flange & advancing slightly as the thumb depresses the plunger.
		Vector3f mainShoulder = new Vector3f(sideSign * 0.64f, -0.58f, -0.16f);
		float flangeBack = 0.125f - 0.018f * drainEase;
		Vector3f mainFist = new Vector3f(
			sx - ndx * flangeBack,
			sy - ndy * flangeBack - 0.015f,
			sz - ndz * flangeBack
		);
		submitFirstPersonArmBetween(
			poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
			mainShoulder, mainFist, sideSign * 16.0f, 0.72f, arm == HumanoidArm.RIGHT
		);

		Map<String, BoneMotion> motions = MedicalPoseAnimator.computeSyringeInjectBoneMotions(p, useAnim.startDoseFrac01());
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(med.geo(), med.unitsPerMeter(), motions);

		poseStack.pushPose();
		poseStack.translate(sx, sy, sz);
		poseStack.rotateDegrees(Axis.YP, yawDeg);
		poseStack.rotateDegrees(Axis.XP, pitchDeg);
		poseStack.rotateDegrees(Axis.ZP, rollDeg);
		poseStack.scale(1.20f, 1.20f, 1.20f);
		submitMedicalGeoModel(poseStack, collector, med, boneMats, packedLight);
		poseStack.popPose();
	}

	static void submitFirstPersonArmBetween(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderer<?> avatarRenderer,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		Vector3f shoulderM,
		Vector3f fistM,
		float twistDeg,
		float armScale,
		boolean rightArm
	) {
		FirstPersonArmRenderer.submitFirstPersonSingleTwoSegmentArm(
			poseStack, collector, avatarState, skinTex, packedLight,
			shoulderM, fistM, twistDeg, Math.max(0.46f, armScale), rightArm
		);
	}

	private static float smoothstep01(float x) {
		float t = Math.clamp(Float.isFinite(x) ? x : 0.0f, 0.0f, 1.0f);
		return t * t * (3.0f - 2.0f * t);
	}

	private static void submitThirdPersonMedicalItem(
		PlayerModel model,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		AvatarRenderState state,
		HumanoidArm arm,
		String itemId,
		ItemStack stack,
		int peerAnimKind,
		long nowMs
	) {
		MedicalModelAssets med = Sector0ClientMod.medicalAssetRegistry().tryGetByItemId(itemId).orElse(null);
		if (med == null) {
			return;
		}
		float animTime = (nowMs & 0xFFFFFL) * 0.001f;
		String clip = pickMedicalClip(med, itemId, peerAnimKind);
		Map<String, BoneMotion> motions = new LinkedHashMap<>(med.animations().sampleAll(clip, animTime));
		if (MedicalAssetRegistry.isBlisterItem(itemId) && stack != null && !stack.isEmpty()) {
			motions.putAll(MedicalAssetRegistry.buildBlisterStateBoneMotions(
				itemId, MedicalAssetRegistry.readBlisterMask(stack)
			));
		} else if (MedicalAssetRegistry.isProvisionItem(itemId) && stack != null && !stack.isEmpty()) {
			ProvisionLoopController.Phase peerPhase = peerAnimKind == MedicalClientState.ANIM_SELF_EAT_DRINK
				? ProvisionLoopController.Phase.CONSUMING
				: ProvisionLoopController.Phase.IDLE;
			float cycU = ((nowMs % 1500L) / 1500.0f);
			applyProvisionStateBoneMotions(motions, itemId, stack, -1, peerPhase, cycU);
		}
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
		return pickMedicalClip(med, itemId, peerAnimKind, 0.5f);
	}

	public static String pickMedicalClip(MedicalModelAssets med, String itemId, int peerAnimKind, float traumaProgress01) {
		String idleFallback = med.animations().findClip("idle_hand").isPresent()
			? "idle_hand"
			: (med.animations().findClip("inspect_idle").isPresent() ? "inspect_idle" : "idle");
		if (peerAnimKind == MedicalClientState.ANIM_NONE) {
			return idleFallback;
		}
		String preferred = switch (peerAnimKind) {
			case MedicalClientState.ANIM_SELF_INJECT -> "uncap_inject";
			case MedicalClientState.ANIM_SELF_EAT_DRINK ->
				ProvisionLoopController.clipNameFor(itemId, ProvisionLoopController.Phase.CONSUMING);
			case MedicalClientState.ANIM_SELF_PILLS -> "pop_cells";
			case MedicalClientState.ANIM_SELF_BANDAGE,
				MedicalClientState.ANIM_SELF_SURGERY,
				MedicalClientState.ANIM_TREAT_ALLY_KNEEL ->
				MedicalPoseAnimator.FirstPersonUseAnimController.resolveTraumaPhaseClip(itemId, traumaProgress01);
			default -> idleFallback;
		};
		return med.animations().findClip(preferred).isPresent() ? preferred : idleFallback;
	}

	public static List<PlayerBodyBloodStain> playerBloodStains(int entityId) {
		List<PlayerBodyBloodStain> list = PLAYER_BLOOD_STAINS.get(entityId);
		return list != null ? List.copyOf(list) : List.of();
	}

	/**
	 * Maps an incoming world-space flesh bullet impact ({@code materialClass == 8}) onto the nearest
	 * live player's unarmored body zone so persistent 3rd-person blood traces appear on the hit part.
	 */
	public static boolean recordPlayerFleshImpact(
		Minecraft client,
		double hitX,
		double hitY,
		double hitZ,
		float nx,
		float ny,
		float nz,
		double[] exitPos
	) {
		if (client == null || client.level == null
			|| !Double.isFinite(hitX) || !Double.isFinite(hitY) || !Double.isFinite(hitZ)) {
			return false;
		}
		Player best = null;
		double bestDistSq = 0.78 * 0.78;
		for (Player player : client.level.players()) {
			if (player == null || player.isSpectator() || player.isInvisible()) {
				continue;
			}
			double dy = hitY - player.getY();
			if (dy < -0.25 || dy > 2.10) {
				continue;
			}
			double dx = hitX - player.getX();
			double dz = hitZ - player.getZ();
			double dSq = dx * dx + dz * dz;
			if (dSq < bestDistSq) {
				bestDistSq = dSq;
				best = player;
			}
		}
		if (best == null) {
			return false;
		}
		return recordPlayerFleshImpactForPose(
			best.getId(),
			best.getX(), best.getY(), best.getZ(),
			best.getYRot(),
			hitX, hitY, hitZ,
			nx, ny, nz,
			exitPos,
			EquipmentWorldRenderer::isPlayerZoneArmored
		);
	}

	/**
	 * Pure pose-space flesh bullet blood stamper (also used by unit tests).
	 */
	public static boolean recordPlayerFleshImpactForPose(
		int entityId,
		double footX,
		double footY,
		double footZ,
		float mcYawDeg,
		double hitX,
		double hitY,
		double hitZ,
		float nx,
		float ny,
		float nz,
		double[] exitPos,
		PlayerArmorPredicate armorCheck
	) {
		if (!Double.isFinite(footX) || !Double.isFinite(footY) || !Double.isFinite(footZ)
			|| !Double.isFinite(hitX) || !Double.isFinite(hitY) || !Double.isFinite(hitZ)
			|| !Float.isFinite(mcYawDeg)) {
			return false;
		}
		PlayerArmorPredicate predicate = armorCheck != null ? armorCheck : EquipmentWorldRenderer::isPlayerZoneArmored;
		float dx = (float) (hitX - footX);
		float localY = (float) (hitY - footY);
		float dz = (float) (hitZ - footZ);
		// Server convention: s0_yaw = PI - toRadians(mc_yaw), facing -Z at yaw=0.
		double s0Yaw = Math.PI - Math.toRadians(mcYawDeg);
		float sinY = (float) Math.sin(s0Yaw);
		float cosY = (float) Math.cos(s0Yaw);
		float localX = dx * cosY - dz * sinY;
		float localFwd = -dx * sinY - dz * cosY;

		BodyZone zone;
		float segMinY;
		float segMaxY;
		float segCenterX;
		float segHalfW;
		if (localY >= 1.42f) {
			zone = BodyZone.HEAD;
			segMinY = 1.42f;
			segMaxY = 1.88f;
			segCenterX = 0.0f;
			segHalfW = 0.24f;
		} else if (localY >= 1.00f) {
			if (localX <= -0.21f) {
				zone = BodyZone.LEFT_ARM;
				segMinY = 0.72f;
				segMaxY = 1.42f;
				segCenterX = -0.34f;
				segHalfW = 0.14f;
			} else if (localX >= 0.21f) {
				zone = BodyZone.RIGHT_ARM;
				segMinY = 0.72f;
				segMaxY = 1.42f;
				segCenterX = 0.34f;
				segHalfW = 0.14f;
			} else {
				zone = BodyZone.THORAX;
				segMinY = 1.00f;
				segMaxY = 1.42f;
				segCenterX = 0.0f;
				segHalfW = 0.22f;
			}
		} else if (localY >= 0.72f) {
			if (localX <= -0.22f) {
				zone = BodyZone.LEFT_ARM;
				segMinY = 0.72f;
				segMaxY = 1.42f;
				segCenterX = -0.34f;
				segHalfW = 0.14f;
			} else if (localX >= 0.22f) {
				zone = BodyZone.RIGHT_ARM;
				segMinY = 0.72f;
				segMaxY = 1.42f;
				segCenterX = 0.34f;
				segHalfW = 0.14f;
			} else {
				zone = BodyZone.STOMACH;
				segMinY = 0.72f;
				segMaxY = 1.00f;
				segCenterX = 0.0f;
				segHalfW = 0.22f;
			}
		} else if (localX < 0.0f) {
			zone = BodyZone.LEFT_LEG;
			segMinY = 0.0f;
			segMaxY = 0.72f;
			segCenterX = -0.13f;
			segHalfW = 0.14f;
		} else {
			zone = BodyZone.RIGHT_LEG;
			segMinY = 0.0f;
			segMaxY = 0.72f;
			segCenterX = 0.13f;
			segHalfW = 0.14f;
		}

		// Incoming bullet direction is opposite of entry surface normal (-n).
		float inX = Float.isFinite(nx) ? -nx : 0.0f;
		float inZ = Float.isFinite(nz) ? -nz : -1.0f;
		float dirX = inX * cosY - inZ * sinY;
		float dirFwd = -inX * sinY - inZ * cosY;
		int surfaceSide;
		if (Math.abs(dirFwd) >= Math.abs(dirX)) {
			surfaceSide = dirFwd <= 0.0f ? 0 : 1;
		} else {
			boolean isLeft = zone == BodyZone.LEFT_ARM || zone == BodyZone.LEFT_LEG;
			boolean hitFromRight = dirX < 0.0f;
			surfaceSide = ((isLeft && !hitFromRight) || (!isLeft && hitFromRight)) ? 2 : 3;
		}

		float surfaceV = Math.clamp((localY - segMinY) / Math.max(0.1f, segMaxY - segMinY), 0.15f, 0.85f);
		float uRaw = surfaceSide <= 1
			? (0.5f + ((localX - segCenterX) / (segHalfW * 2.0f)))
			: (0.5f + (localFwd / 0.30f));
		float surfaceU = Math.clamp(uRaw, 0.15f, 0.85f);

		boolean stampedAny = false;
		if (!predicate.isArmored(entityId, zone, surfaceSide)) {
			addPlayerBloodStain(entityId, new PlayerBodyBloodStain(zone, surfaceSide, surfaceU, surfaceV, false, false));
			com.sector0.client.render.ArticulatedPlayerRenderer.recordPlayerUnarmoredFleshHit(
				entityId, zone, dirX, dirFwd, System.currentTimeMillis()
			);
			stampedAny = true;
		}
		if (exitPos != null && exitPos.length >= 3
			&& Double.isFinite(exitPos[0]) && Double.isFinite(exitPos[1]) && Double.isFinite(exitPos[2])) {
			int exitSide = oppositeSurfaceSide(surfaceSide);
			if (!predicate.isArmored(entityId, zone, exitSide)) {
				addPlayerBloodStain(entityId, new PlayerBodyBloodStain(zone, exitSide, 1.0f - surfaceU, surfaceV, true, true));
				stampedAny = true;
			}
		}
		return stampedAny;
	}

	private static int oppositeSurfaceSide(int side) {
		return switch (side & 3) {
			case 0 -> 1;
			case 1 -> 0;
			case 2 -> 3;
			default -> 2;
		};
	}

	private static void addPlayerBloodStain(int entityId, PlayerBodyBloodStain stain) {
		List<PlayerBodyBloodStain> list = PLAYER_BLOOD_STAINS.computeIfAbsent(entityId, k -> new ArrayList<>());
		if (list.size() >= MAX_PLAYER_BLOOD_STAINS) {
			list.remove(0);
		}
		list.add(stain);
	}

	private static void submitThirdPersonBodyBloodStains(
		PlayerModel model,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		AvatarRenderState state,
		ClientWorldState worldState
	) {
		submitBodyBloodStainsFiltered(model, poseStack, collector, packedLight, state.id, worldState, false, false, false);
	}

	private static void submitBodyBloodStainsFiltered(
		PlayerModel model,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		int entityId,
		ClientWorldState worldState,
		boolean skipHead,
		boolean skipArms,
		boolean firstPerson
	) {
		List<PlayerBodyBloodStain> stains = new ArrayList<>();
		int localId = worldState != null ? worldState.localPlayerEntityId() : resolveLocalPlayerId();
		if (entityId == localId && worldState != null) {
			MedicalDetailedState det = worldState.localDetailedMedical().orElse(null);
			if (det != null) {
				boolean hasAnyWound = false;
				boolean allFullHp = true;
				for (DetailedZoneEntry z : det.zones()) {
					if (z.hp() < z.baseMaxHp() - 0.5f) {
						allFullHp = false;
					}
					for (WoundWireEntry w : z.wounds()) {
						hasAnyWound = true;
						int kind = w.kind();
						if (kind == MedicalClientState.WOUND_LIGHT_BLEED
							|| kind == MedicalClientState.WOUND_HEAVY_BLEED
							|| kind == MedicalClientState.WOUND_LODGED_SHRAPNEL
							|| kind == MedicalClientState.WOUND_BURN) {
							int side = w.surfaceSide() & 3;
							if (!isPlayerZoneArmored(entityId, z.zone(), side)) {
								stains.add(new PlayerBodyBloodStain(
									z.zone(),
									side,
									Float.isFinite(w.surfaceU()) ? Math.clamp(w.surfaceU(), 0.15f, 0.85f) : 0.5f,
									Float.isFinite(w.surfaceV()) ? Math.clamp(w.surfaceV(), 0.15f, 0.85f) : 0.5f,
									false,
									kind == MedicalClientState.WOUND_HEAVY_BLEED
								));
							}
						}
					}
				}
				if (det.lifeState() == LifeStateKind.ALIVE && !hasAnyWound && allFullHp) {
					PLAYER_BLOOD_STAINS.remove(entityId);
				}
			}
		}

		List<PlayerBodyBloodStain> recorded = PLAYER_BLOOD_STAINS.get(entityId);
		if (recorded != null) {
			for (PlayerBodyBloodStain s : recorded) {
				if (!isPlayerZoneArmored(entityId, s.zone(), s.surfaceSide())) {
					stains.add(s);
				}
			}
		}
		if (stains.isEmpty()) {
			return;
		}

		Identifier whiteTex = resolveSolidWhiteTexture();
		for (PlayerBodyBloodStain stain : stains) {
			BodyZone z = stain.zone();
			if (skipHead && z == BodyZone.HEAD) {
				continue;
			}
			if (skipArms && (z == BodyZone.LEFT_ARM || z == BodyZone.RIGHT_ARM)) {
				continue;
			}
			submitSingleThirdPersonBloodStain(model, poseStack, collector, whiteTex, packedLight, stain, firstPerson);
		}
	}

	private static void submitSingleThirdPersonBloodStain(
		PlayerModel model,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Identifier whiteTex,
		int packedLight,
		PlayerBodyBloodStain stain,
		boolean firstPerson
	) {
		BodyZone zone = stain.zone();
		float cx;
		float cy;
		float hx;
		float hy;
		float hz;
		float eps;
		float torsoHz = firstPerson
			? com.sector0.client.render.ArticulatedPlayerPose.FP_TORSO_HALF_DEPTH_M
			: 0.125f;
		switch (zone) {
			case HEAD -> {
				cx = 0.0f; cy = -0.25f; hx = 0.25f; hy = 0.25f; hz = 0.25f; eps = 0.014f;
			}
			case THORAX -> {
				cx = 0.0f; cy = 0.20f; hx = 0.25f; hy = 0.20f; hz = torsoHz; eps = 0.005f;
			}
			case STOMACH -> {
				cx = 0.0f; cy = 0.56f; hx = 0.25f; hy = 0.16f; hz = torsoHz; eps = 0.005f;
			}
			case LEFT_ARM -> {
				cx = 0.0625f; cy = 0.25f; hx = 0.125f; hy = 0.375f; hz = 0.125f; eps = 0.005f;
			}
			case RIGHT_ARM -> {
				cx = -0.0625f; cy = 0.25f; hx = 0.125f; hy = 0.375f; hz = 0.125f; eps = 0.005f;
			}
			case LEFT_LEG, RIGHT_LEG -> {
				cx = 0.0f; cy = 0.375f; hx = 0.125f; hy = 0.375f; hz = 0.125f; eps = 0.005f;
			}
			default -> {
				return;
			}
		}

		float u = Math.clamp(stain.surfaceU(), 0.15f, 0.85f) - 0.5f;
		float v = Math.clamp(stain.surfaceV(), 0.15f, 0.85f);
		// In PlayerModel space, +Y points downward (v=0 bottom -> larger +Y, v=1 top -> smaller +Y).
		float localY = cy + (0.5f - v) * (hy * 1.45f);
		float soakW = Math.min((stain.heavy() || stain.isExit()) ? 0.16f : 0.125f, hx * 1.60f);
		float soakH = Math.min((stain.heavy() || stain.isExit()) ? 0.17f : 0.135f, hy * 1.50f);
		if (firstPerson && zone == BodyZone.THORAX) {
			// Keep chest wounds below the sliced top rim of the 1P torso so stains never float in air above the cut.
			float fpCutTopY = (0.75f - com.sector0.client.render.ArticulatedPlayerPose.FP_TORSO_HEIGHT_M) + soakH * 0.48f + 0.01f;
			localY = Math.max(localY, fpCutTopY);
		}
		int side = stain.surfaceSide() & 3;
		boolean isLeftLimb = zone == BodyZone.LEFT_ARM || zone == BodyZone.LEFT_LEG;

		poseStack.pushPose();
		model.root().translateAndRotate(poseStack);
		switch (zone) {
			case HEAD -> model.head.translateAndRotate(poseStack);
			case THORAX, STOMACH -> model.body.translateAndRotate(poseStack);
			case LEFT_ARM -> model.leftArm.translateAndRotate(poseStack);
			case RIGHT_ARM -> model.rightArm.translateAndRotate(poseStack);
			case LEFT_LEG -> model.leftLeg.translateAndRotate(poseStack);
			case RIGHT_LEG -> model.rightLeg.translateAndRotate(poseStack);
		}

		final float fCx = cx;
		final float fHx = hx;
		final float fHz = hz;
		final float fEps = eps;
		final float fLocalY = localY;
		final float fSoakW = soakW;
		final float fSoakH = soakH;
		final float fU = u;
		final float fMaxY = cy + hy - 0.03f;
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(whiteTex),
			(pose, vc) -> {
				Matrix4f mat = pose.pose();
				Matrix3f normMat = pose.normal();
				Vector3f p = new Vector3f();
				Vector3f n = new Vector3f();
				int seed = Float.floatToIntBits(fU * 47.0f + fLocalY * 83.0f) ^ (stain.isExit() ? 0x5A3C : 0x1F2E);
				float jx = (((seed & 0xFF) / 255.0f) - 0.5f) * 0.028f;
				float jy = ((((seed >>> 8) & 0xFF) / 255.0f) - 0.5f) * 0.024f;
				if (side == 0 || side == 1) {
					float zSign = side == 0 ? -1.0f : 1.0f;
					// PlayerModel -X is player's right whereas damage.rs/surfaceU uses +X = right.
					float sx = fCx + (side == 0 ? -fU : fU) * (fHx * 1.35f);
					float zBase = zSign * (fHz + fEps);
					emitFlatStainZ(vc, mat, normMat, sx + jx * 0.4f, fLocalY + jy * 0.3f, zBase, zSign, fSoakW * 0.46f, fSoakH * 0.40f, 0.0022f, 0xFF5A090D, packedLight, p, n);
					emitFlatStainZ(vc, mat, normMat, sx - jx * 1.1f, Math.min(fMaxY, fLocalY + fSoakH * 0.16f + jy), zBase + zSign * 0.0005f, zSign, fSoakW * 0.32f, fSoakH * 0.30f, 0.0022f, 0xFF6B0A0F, packedLight, p, n);
					emitFlatStainZ(vc, mat, normMat, sx + jx * 0.2f, fLocalY, zBase + zSign * 0.0012f, zSign, fSoakW * 0.26f, fSoakH * 0.24f, 0.0022f, 0xFF8E0F15, packedLight, p, n);
					emitFlatStainZ(vc, mat, normMat, sx, fLocalY, zBase + zSign * 0.0018f, zSign, Math.min(0.015f, fSoakW * 0.12f), Math.min(0.015f, fSoakH * 0.12f), 0.0022f, 0xFF280305, packedLight, p, n);
					float drip1Y = Math.min(fMaxY, fLocalY + fSoakH * 0.52f);
					float drip2Y = Math.min(fMaxY, fLocalY + fSoakH * 0.84f);
					emitFlatStainZ(vc, mat, normMat, sx + jx * 0.6f, drip1Y, zBase - zSign * 0.0005f, zSign, Math.min(0.014f, fSoakW * 0.13f), Math.min(0.042f, fSoakH * 0.30f), 0.0018f, 0xFF6B0A0F, packedLight, p, n);
					emitFlatStainZ(vc, mat, normMat, sx + jx * 0.8f, drip2Y, zBase - zSign * 0.0008f, zSign, Math.min(0.008f, fSoakW * 0.08f), Math.min(0.028f, fSoakH * 0.20f), 0.0018f, 0xFF52080B, packedLight, p, n);
				} else {
					boolean plusX = (side == 2) == isLeftLimb;
					float xSign = plusX ? 1.0f : -1.0f;
					float sz = fU * (fHz * 1.35f);
					float xBase = fCx + xSign * (fHx + fEps);
					float wZ = Math.min(fSoakW, fHz * 1.55f);
					emitFlatStainX(vc, mat, normMat, xBase, fLocalY + jy * 0.3f, sz + jx * 0.4f, xSign, wZ * 0.46f, fSoakH * 0.40f, 0.0022f, 0xFF5A090D, packedLight, p, n);
					emitFlatStainX(vc, mat, normMat, xBase + xSign * 0.0005f, Math.min(fMaxY, fLocalY + fSoakH * 0.16f + jy), sz - jx * 1.1f, xSign, wZ * 0.32f, fSoakH * 0.30f, 0.0022f, 0xFF6B0A0F, packedLight, p, n);
					emitFlatStainX(vc, mat, normMat, xBase + xSign * 0.0012f, fLocalY, sz + jx * 0.2f, xSign, wZ * 0.26f, fSoakH * 0.24f, 0.0022f, 0xFF8E0F15, packedLight, p, n);
					emitFlatStainX(vc, mat, normMat, xBase + xSign * 0.0018f, fLocalY, sz, xSign, Math.min(0.015f, wZ * 0.12f), Math.min(0.015f, fSoakH * 0.12f), 0.0022f, 0xFF280305, packedLight, p, n);
					float drip1Y = Math.min(fMaxY, fLocalY + fSoakH * 0.52f);
					emitFlatStainX(vc, mat, normMat, xBase - xSign * 0.0005f, drip1Y, sz + jx * 0.6f, xSign, Math.min(0.014f, wZ * 0.13f), Math.min(0.042f, fSoakH * 0.30f), 0.0018f, 0xFF6B0A0F, packedLight, p, n);
				}
			}
		);
		poseStack.popPose();
	}

	private static void emitFlatStainZ(
		VertexConsumer vc, Matrix4f mat, Matrix3f normMat,
		float x, float y, float z, float zSign,
		float halfW, float halfH, float thick,
		int argb, int light, Vector3f p, Vector3f n
	) {
		float z0 = zSign > 0.0f ? z - thick * 0.5f : z - thick;
		float z1 = zSign > 0.0f ? z + thick : z + thick * 0.5f;
		emitAxisBox(vc, mat, normMat, x - halfW, y - halfH, z0, x + halfW, y + halfH, z1, argb, light, p, n);
	}

	private static void emitFlatStainX(
		VertexConsumer vc, Matrix4f mat, Matrix3f normMat,
		float x, float y, float z, float xSign,
		float halfZ, float halfH, float thick,
		int argb, int light, Vector3f p, Vector3f n
	) {
		float x0 = xSign > 0.0f ? x - thick * 0.5f : x - thick;
		float x1 = xSign > 0.0f ? x + thick : x + thick * 0.5f;
		emitAxisBox(vc, mat, normMat, x0, y - halfH, z - halfZ, x1, y + halfH, z + halfZ, argb, light, p, n);
	}

	/**
	 * Renders local 1P body blood stains and 3D medical dressings (bandages/tourniquets/splints/plasters)
	 * onto the visible 1P torso and legs, skipping head always and arms when holding a 1P item.
	 */
	public static void submitFirstPersonBodyMedicalLayers(
		PlayerModel model,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		int entityId,
		ClientWorldState worldState,
		boolean renderArms
	) {
		if (model == null) {
			return;
		}
		submitBodyBloodStainsFiltered(model, poseStack, collector, packedLight, entityId, worldState, true, !renderArms, true);
		int[] masks = resolveZoneDressingMasks(entityId);
		if (masks != null) {
			MedicalAssetRegistry reg = Sector0ClientMod.medicalAssetRegistry();
			for (BodyZone zone : BodyZone.values()) {
				if (zone == BodyZone.HEAD || (!renderArms && (zone == BodyZone.LEFT_ARM || zone == BodyZone.RIGHT_ARM))) {
					continue;
				}
				int mask = masks[zone.wireTag()];
				if (mask == 0) {
					continue;
				}
				submitLimbDressingBit(model, poseStack, collector, packedLight, reg, zone, mask, MedicalClientState.DRESS_PLASTER, MedicalAssetRegistry.OVERLAY_PLASTER, true);
				submitLimbDressingBit(model, poseStack, collector, packedLight, reg, zone, mask, MedicalClientState.DRESS_BANDAGE, MedicalAssetRegistry.OVERLAY_BANDAGE, true);
				submitLimbDressingBit(model, poseStack, collector, packedLight, reg, zone, mask, MedicalClientState.DRESS_TOURNIQUET, MedicalAssetRegistry.OVERLAY_TOURNIQUET, true);
				submitLimbDressingBit(model, poseStack, collector, packedLight, reg, zone, mask, MedicalClientState.DRESS_SPLINT, MedicalAssetRegistry.OVERLAY_SPLINT, true);
				submitLimbDressingBit(model, poseStack, collector, packedLight, reg, zone, mask, MedicalClientState.DRESS_TAMPONADE, MedicalAssetRegistry.OVERLAY_TAMPONADE, true);
			}
		}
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
			submitLimbDressingBit(model, poseStack, collector, packedLight, reg, zone, mask, MedicalClientState.DRESS_PLASTER, MedicalAssetRegistry.OVERLAY_PLASTER, false);
			submitLimbDressingBit(model, poseStack, collector, packedLight, reg, zone, mask, MedicalClientState.DRESS_BANDAGE, MedicalAssetRegistry.OVERLAY_BANDAGE, false);
			submitLimbDressingBit(model, poseStack, collector, packedLight, reg, zone, mask, MedicalClientState.DRESS_TOURNIQUET, MedicalAssetRegistry.OVERLAY_TOURNIQUET, false);
			submitLimbDressingBit(model, poseStack, collector, packedLight, reg, zone, mask, MedicalClientState.DRESS_SPLINT, MedicalAssetRegistry.OVERLAY_SPLINT, false);
			submitLimbDressingBit(model, poseStack, collector, packedLight, reg, zone, mask, MedicalClientState.DRESS_TAMPONADE, MedicalAssetRegistry.OVERLAY_TAMPONADE, false);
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
		String overlayId,
		boolean firstPerson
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
				poseStack.translate(0.0f, firstPerson ? 0.34f : 0.22f, 0.0f);
				if (firstPerson) {
					poseStack.scale(1.0f, 1.0f, com.sector0.client.render.ArticulatedPlayerPose.FP_TORSO_HALF_DEPTH_M / 0.125f);
				}
			}
			case STOMACH -> {
				model.body.translateAndRotate(poseStack);
				poseStack.translate(0.0f, 0.54f, 0.0f);
				if (firstPerson) {
					poseStack.scale(1.0f, 1.0f, com.sector0.client.render.ArticulatedPlayerPose.FP_TORSO_HALF_DEPTH_M / 0.125f);
				}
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
		boolean hasTranslucent = false;
		for (GeoBone bone : assets.geo().bones()) {
			if (MedicalAssetRegistry.isTranslucentMedicalBone(bone.name())
				&& boneMats.containsKey(bone.name())
				&& !bone.quads().isEmpty()) {
				hasTranslucent = true;
				break;
			}
		}
		collector.order(0).submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(assets.textureId()),
			(pose, vc) -> emitMedicalGeoPass(pose, vc, assets.geo(), boneMats, packedLight, false)
		);
		if (hasTranslucent) {
			collector.order(1).submitCustomGeometry(
				poseStack,
				RenderTypes.entityTranslucent(assets.textureId()),
				(pose, vc) -> emitMedicalGeoPass(pose, vc, assets.geo(), boneMats, packedLight, true)
			);
		}
	}

	private static void emitMedicalGeoPass(
		PoseStack.Pose pose,
		VertexConsumer vc,
		GeoModel geo,
		Map<String, Matrix4f> boneMats,
		int packedLight,
		boolean translucentOnly
	) {
		Matrix4f worldMat = new Matrix4f();
		Matrix3f normMat = new Matrix3f();
		Vector3f pos = new Vector3f();
		Vector3f norm = new Vector3f();
		for (GeoBone bone : geo.bones()) {
			if (MedicalAssetRegistry.isTranslucentMedicalBone(bone.name()) != translucentOnly) {
				continue;
			}
			Matrix4f bm = boneMats.get(bone.name());
			if (bm == null || bone.quads().isEmpty()) {
				continue;
			}
			worldMat.set(pose.pose()).mul(bm);
			normMat.set(pose.normal()).mul(new Matrix3f(bm));
			Sector0WorldRenderer.emitQuads(vc, bone.quads(), worldMat, normMat, packedLight, 0xFFFFFFFF, pos, norm);
		}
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

	private static boolean isGogglesRenderDriven(int entityId, long nowNs) {
		Long prev = GOGGLES_LAST_RENDER_NS.get(entityId);
		return prev != null && prev != 0L && (nowNs - prev) < 150_000_000L;
	}

	private static long resolveRenderClockNs() {
		long frameNs = Sector0WorldRenderer.frameTimeNs();
		return frameNs != 0L ? frameNs : System.nanoTime();
	}

	/**
	 * Advances FPV/NVG goggles visor flip at full monitor refresh rate (60-144+ Hz) using monotonic frame dt.
	 * On first frame or after a >150 ms render gap (e.g. culled peer or finished toggle), latches the clock
	 * with dt=0 so resuming never jumps 55-80% in a single frame.
	 */
	public static float stepGogglesSmoothPitchRender(int entityId, boolean lowered, long nowNs) {
		GOGGLES_SMOOTH_PITCH_DEG.putIfAbsent(entityId, computeFpvGogglesVisorPitchDeg(lowered));
		Long prevNs = GOGGLES_LAST_RENDER_NS.get(entityId);
		long elapsedNs = (prevNs == null || prevNs == 0L) ? -1L : (nowNs - prevNs);
		GOGGLES_LAST_RENDER_NS.put(entityId, nowNs);
		if (elapsedNs > 0L && elapsedNs <= 150_000_000L) {
			float dtS = Math.clamp(elapsedNs * 1e-9f, 0.0f, 0.05f);
			if (dtS > 1e-5f) {
				stepGogglesSmoothPitch(entityId, lowered, dtS);
			}
		}
		return GOGGLES_SMOOTH_PITCH_DEG.getOrDefault(entityId, computeFpvGogglesVisorPitchDeg(lowered));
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
