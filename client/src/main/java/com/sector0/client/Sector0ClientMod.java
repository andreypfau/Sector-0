package com.sector0.client;

import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.gear.BackpackScreen;
import com.sector0.client.gear.GearAssetRegistry;
import com.sector0.client.gear.GearClientState;
import com.sector0.client.hud.Sector0HudRenderer;
import com.sector0.client.hud.VehicleXRayPipRenderer;
import com.sector0.client.input.CameraShakeController;
import com.sector0.client.input.OpticsState;
import com.sector0.client.input.Sector0Keybinds;
import com.sector0.client.input.VehicleInputController;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.map.SatelliteTileCache;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.MedicalHintProfile;
import com.sector0.client.medical.MedicalPoseAnimator;
import com.sector0.client.medical.MedicalPoseAnimator.ProvisionLoopController;
import com.sector0.client.medical.ui.MedicalDeathOverlay;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec.CabRadioStyle;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.ArmorImpactEvent;
import com.sector0.client.protocol.Sector0Messages.BlastWaveEvent;
import com.sector0.client.protocol.Sector0Messages.WeaponObstructionSync;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.PeerMedicalVisualSync;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.protocol.Sector0Messages.RadioUdpSession;
import com.sector0.client.protocol.Sector0Messages.ServerMessage;
import com.sector0.client.protocol.Sector0Messages.TurretDetach;
import com.sector0.client.protocol.Sector0Messages.UavSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleCue;
import com.sector0.client.protocol.Sector0Messages.VehicleRadioVisual;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.protocol.Sector0Messages.WeaponBulletBounce;
import com.sector0.client.protocol.Sector0Messages.WeaponBulletImpact;
import com.sector0.client.protocol.Sector0Messages.WeaponShotBroadcast;
import com.sector0.client.qa.QaBridgeServer;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.MicrophoneCapture;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.radio.RadioInteractionResolver.ScreenAnchor;
import com.sector0.client.radio.RadioOpenAlMixer;
import com.sector0.client.radio.RadioUdpClient;
import com.sector0.client.radio.ui.EwJammerConfigScreen;
import com.sector0.client.radio.ui.TacticalRadioPipRenderer;
import com.sector0.client.radio.ui.TacticalRadioScreen;
import com.sector0.client.radio.ui.VehicleRadioScreen;
import com.sector0.client.render.MedicalShaderBridge;
import com.sector0.client.render.Sector0AtmosphereBridge;
import com.sector0.client.render.Sector0AtmosphereState;
import com.sector0.client.render.Sector0ShaderBridge;
import com.sector0.client.render.Sector0ShadowRenderer;
import com.sector0.client.render.Sector0WaterRenderer;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.LevelSolidBlockQuery;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.ActiveWeaponBullet;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import com.sector0.client.uav.FiberFilamentRenderer;
import com.sector0.client.uav.UavAssetRegistry;
import com.sector0.client.uav.UavCameraState;
import com.sector0.client.uav.UavHudOverlay;
import com.sector0.client.uav.UavLauncherControlScreen;
import com.sector0.client.uav.UavMissionScreen;
import com.sector0.client.uav.UavSignalShaderBridge;
import com.sector0.client.uav.UavWorkbenchPipRenderer;
import com.sector0.client.uav.UavWorkbenchScreen;
import com.sector0.client.vfx.BlastWaveScheduler;
import com.sector0.client.vfx.ColdBreathController;
import com.sector0.client.vfx.ConcussionController;
import com.sector0.client.vfx.DecalTextureAtlas;
import com.sector0.client.vfx.HumanoidRagdollSolver;
import com.sector0.client.vfx.MuzzleBlastPool;
import com.sector0.client.vfx.RagdollNpcManager;
import com.sector0.client.vfx.Sector0AmbientVfxController;
import com.sector0.client.vfx.Sector0ParticleEmitter;
import com.sector0.client.vfx.Sector0VfxRenderer;
import com.sector0.client.vfx.ShellCasingPool;
import com.sector0.client.vfx.SupersonicCrackSolver;
import com.sector0.client.weapon.WeaponAssetRegistry;
import com.sector0.client.weapon.WeaponCalloutRenderer;
import com.sector0.client.weapon.WeaponClientState;
import com.sector0.client.weapon.WeaponClientState.WeaponFoleyCue;
import com.sector0.client.weapon.WeaponShaderBridge;
import com.sector0.client.weapon.WeaponSpecLoader.AttachSlotKind;
import com.sector0.client.weapon.WeaponSpecLoader.EffectiveWeaponStats;
import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import com.sector0.client.weapon.ui.MagPackingPipRenderer;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.SocketAddress;
import java.util.HashSet;
import java.util.Objects;
import java.util.Optional;
import java.util.Set;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;
import java.util.function.IntConsumer;
import net.fabricmc.api.ClientModInitializer;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientLifecycleEvents;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.item.v1.ItemTooltipCallback;
import net.fabricmc.fabric.api.client.rendering.v1.PictureInPictureRendererRegistry;
import net.fabricmc.fabric.api.client.rendering.v1.level.LevelRenderEvents;
import net.fabricmc.fabric.api.creativetab.v1.FabricCreativeModeTab;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.fabricmc.fabric.api.resource.v1.pack.PackActivationType;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.ChatFormatting;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.resolver.ServerAddress;
import net.minecraft.client.player.AbstractClientPlayer;
import net.minecraft.client.resources.DefaultPlayerSkin;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.player.PlayerModelType;
import net.minecraft.world.entity.player.PlayerSkin;
import net.minecraft.world.item.CreativeModeTab;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.phys.Vec3;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

public final class Sector0ClientMod implements ClientModInitializer {
	public static final String MOD_ID = "sector0";
	private static final Logger LOGGER = LoggerFactory.getLogger(MOD_ID);
	private static final ClientWorldState WORLD_STATE = new ClientWorldState();
	private static final VehicleAssetRegistry ASSET_REGISTRY = new VehicleAssetRegistry();
	private static final OpticsState OPTICS_STATE = new OpticsState();
	private static final CameraShakeController CAMERA_SHAKE = new CameraShakeController();
	private static final VehicleInputController INPUT_CONTROLLER = new VehicleInputController(
		WORLD_STATE, ASSET_REGISTRY, OPTICS_STATE, Sector0Network::send
	);
	private static final ShellCasingPool SHELL_CASING_POOL = new ShellCasingPool();
	private static final HumanoidRagdollSolver HUMANOID_RAGDOLL_SOLVER = new HumanoidRagdollSolver();
	private static final MuzzleBlastPool MUZZLE_BLAST_POOL = new MuzzleBlastPool();
	private static final RagdollNpcManager RAGDOLL_NPC_MANAGER = new RagdollNpcManager();
	private static final RadioClientState RADIO_CLIENT_STATE = new RadioClientState();
	private static final DecalTextureAtlas DECAL_ATLAS = new DecalTextureAtlas();
	private static final Sector0VfxRenderer VFX_RENDERER = new Sector0VfxRenderer(
		DECAL_ATLAS, SHELL_CASING_POOL, HUMANOID_RAGDOLL_SOLVER, MUZZLE_BLAST_POOL, RAGDOLL_NPC_MANAGER
	);
	private static final Sector0ParticleEmitter PARTICLE_EMITTER = new Sector0ParticleEmitter(
		WORLD_STATE, ASSET_REGISTRY, SHELL_CASING_POOL, HUMANOID_RAGDOLL_SOLVER,
		MUZZLE_BLAST_POOL, RAGDOLL_NPC_MANAGER, RADIO_CLIENT_STATE
	);
	private static final Sector0AudioEngine AUDIO_ENGINE = new Sector0AudioEngine(WORLD_STATE, ASSET_REGISTRY);
	private static final SatelliteTileCache SATELLITE_TILE_CACHE = new SatelliteTileCache();
	private static final RadioUdpClient RADIO_UDP_CLIENT = new RadioUdpClient();
	private static final RadioOpenAlMixer RADIO_AUDIO_MIXER = new RadioOpenAlMixer();
	private static final MicrophoneCapture MICROPHONE_CAPTURE = new MicrophoneCapture();
	private static final EquipmentAssetRegistry EQUIPMENT_ASSET_REGISTRY = new EquipmentAssetRegistry();
	private static final UavAssetRegistry UAV_ASSET_REGISTRY = UavAssetRegistry.shared();
	private static final MedicalAssetRegistry MEDICAL_ASSET_REGISTRY = new MedicalAssetRegistry();
	private static final MedicalClientState MEDICAL_CLIENT_STATE = new MedicalClientState();
	private static final MedicalHintProfile MEDICAL_HINT_PROFILE = MedicalHintProfile.loadDefault();
	private static final ProvisionLoopController PROVISION_LOOP_CONTROLLER =
		new ProvisionLoopController(Sector0Network::send);
	private static final MedicalPoseAnimator.FirstPersonUseAnimController MEDICAL_USE_ANIM_CONTROLLER =
		new MedicalPoseAnimator.FirstPersonUseAnimController();
	private static final WeaponAssetRegistry WEAPON_ASSET_REGISTRY = new WeaponAssetRegistry();
	private static final GearAssetRegistry GEAR_ASSET_REGISTRY = new GearAssetRegistry();
	private static final GearClientState GEAR_CLIENT_STATE = new GearClientState();
	private static final com.sector0.client.input.ParkourController PARKOUR_CONTROLLER =
		new com.sector0.client.input.ParkourController();
	private static boolean lastSyncedLocalNvgActive;
	private static boolean lastSyncedBackpackOpen;

	@FunctionalInterface
	public interface VehicleRadioScreenOpener {
		void open(int vehicleId, CabRadioStyle style, ScreenAnchor anchor);
	}

	@FunctionalInterface
	public interface EwJammerScreenOpener {
		void open(int jammerId);
	}

	@FunctionalInterface
	public interface UavMissionScreenOpener {
		void open(int launcherId, String mode);
	}

	private static VehicleRadioScreenOpener vehicleRadioScreenOpener;
	private static Runnable tacticalRadioScreenOpener;
	private static EwJammerScreenOpener ewJammerScreenOpener;
	private static UavMissionScreenOpener uavMissionScreenOpener;
	private static Consumer<String> uavWorkbenchScreenOpener;
	private static IntConsumer uavLauncherControlScreenOpener;
	private static BooleanSupplier tacticalRadioScreenOpenSupplier = () -> false;
	private static BooleanSupplier uavCameraOrMissionActiveSupplier = () -> false;
	private static BooleanSupplier uavMissionScreenOpenSupplier = () -> false;
	private static BooleanSupplier uavWorkbenchScreenOpenSupplier = () -> false;
	private static BooleanSupplier uavLauncherControlScreenOpenSupplier = () -> false;
	private static String localPreppedDroneId;
	private static boolean localPreppedBatteryInstalled;
	private static String localPreppedPayloadId = "";
	private static int localPreppedPayloadCount;
	private static boolean localPreppedFiberSpool;

	private static int lastTrackedBumpVehicleId = Integer.MIN_VALUE;
	private static float lastTrackedVelX;
	private static float lastTrackedVelY;
	private static float lastTrackedVelZ;
	private static final Set<Integer> DETACHED_TURRET_SHAKE_SEEN = new HashSet<>();
	private static float barrelWispAccumS;
	private static float crawlFoleyAccumS;
	private static int crawlStrokeParity;
	private static float lastTrackedLocalHp = -1.0f;
	private static int lastTrackedLocalWoundCount = 0;
	private static long lastLocalArmorStopMs = 0L;
	private static int hitFlinchParity = 1;

	public static ClientWorldState worldState() {
		return WORLD_STATE;
	}

	public static GearAssetRegistry gearAssetRegistry() {
		return GEAR_ASSET_REGISTRY;
	}

	public static GearClientState gearClientState() {
		return GEAR_CLIENT_STATE;
	}

	public static com.sector0.client.input.ParkourController parkourController() {
		return PARKOUR_CONTROLLER;
	}

	public static VehicleAssetRegistry assetRegistry() {
		return ASSET_REGISTRY;
	}

	public static OpticsState opticsState() {
		return OPTICS_STATE;
	}

	public static CameraShakeController cameraShake() {
		return CAMERA_SHAKE;
	}

	public static VehicleInputController inputController() {
		return INPUT_CONTROLLER;
	}

	public static Sector0ParticleEmitter particleEmitter() {
		return PARTICLE_EMITTER;
	}

	public static ShellCasingPool shellCasingPool() {
		return SHELL_CASING_POOL;
	}

	public static HumanoidRagdollSolver humanoidRagdollSolver() {
		return HUMANOID_RAGDOLL_SOLVER;
	}

	public static MedicalAssetRegistry medicalAssetRegistry() {
		return MEDICAL_ASSET_REGISTRY;
	}

	public static MedicalClientState medicalClientState() {
		return MEDICAL_CLIENT_STATE;
	}

	public static MedicalHintProfile medicalHintProfile() {
		return MEDICAL_HINT_PROFILE;
	}

	public static ProvisionLoopController provisionLoopController() {
		return PROVISION_LOOP_CONTROLLER;
	}

	public static MedicalPoseAnimator.FirstPersonUseAnimController medicalUseAnimController() {
		return MEDICAL_USE_ANIM_CONTROLLER;
	}

	public static MuzzleBlastPool muzzleBlastPool() {
		return MUZZLE_BLAST_POOL;
	}

	public static RagdollNpcManager ragdollNpcManager() {
		return RAGDOLL_NPC_MANAGER;
	}

	public static Sector0AudioEngine audioEngine() {
		return AUDIO_ENGINE;
	}

	public static DecalTextureAtlas decalAtlas() {
		return DECAL_ATLAS;
	}

	public static SatelliteTileCache satelliteTileCache() {
		return SATELLITE_TILE_CACHE;
	}

	public static RadioClientState radioClientState() {
		return RADIO_CLIENT_STATE;
	}

	public static RadioOpenAlMixer radioAudioMixer() {
		return RADIO_AUDIO_MIXER;
	}

	public static RadioUdpClient radioUdpClient() {
		return RADIO_UDP_CLIENT;
	}

	public static MicrophoneCapture microphoneCapture() {
		return MICROPHONE_CAPTURE;
	}

	public static EquipmentAssetRegistry equipmentAssetRegistry() {
		return EQUIPMENT_ASSET_REGISTRY;
	}

	public static WeaponAssetRegistry weaponAssetRegistry() {
		return WEAPON_ASSET_REGISTRY;
	}

	public static WeaponClientState weaponClientState() {
		return WORLD_STATE.weaponState();
	}

	public static UavAssetRegistry uavAssetRegistry() {
		return UAV_ASSET_REGISTRY;
	}

	public static void setVehicleRadioScreenOpener(VehicleRadioScreenOpener opener) {
		vehicleRadioScreenOpener = opener;
	}

	public static void setTacticalRadioScreenOpener(Runnable opener) {
		tacticalRadioScreenOpener = opener;
	}

	public static void setEwJammerScreenOpener(EwJammerScreenOpener opener) {
		ewJammerScreenOpener = opener;
	}

	public static void setTacticalRadioScreenOpenSupplier(BooleanSupplier supplier) {
		tacticalRadioScreenOpenSupplier = Objects.requireNonNull(supplier, "supplier");
	}

	public static boolean isTacticalRadioScreenOpen() {
		return tacticalRadioScreenOpenSupplier.getAsBoolean();
	}

	public static void setUavCameraOrMissionActiveSupplier(BooleanSupplier supplier) {
		uavCameraOrMissionActiveSupplier = Objects.requireNonNull(supplier, "supplier");
	}

	public static boolean isUavCameraOrMissionActive() {
		return uavCameraOrMissionActiveSupplier.getAsBoolean();
	}

	public static void setUavMissionScreenOpener(UavMissionScreenOpener opener) {
		uavMissionScreenOpener = opener;
	}

	public static void setUavMissionScreenOpenSupplier(BooleanSupplier supplier) {
		uavMissionScreenOpenSupplier = Objects.requireNonNull(supplier, "supplier");
	}

	public static boolean isUavMissionScreenOpen() {
		return uavMissionScreenOpenSupplier.getAsBoolean();
	}

	public static void openUavMissionScreen(int launcherId, String mode) {
		if (uavMissionScreenOpener != null) {
			uavMissionScreenOpener.open(launcherId, mode);
		}
	}

	public static void setUavWorkbenchScreenOpener(Consumer<String> opener) {
		uavWorkbenchScreenOpener = opener;
	}

	public static void setUavWorkbenchScreenOpenSupplier(BooleanSupplier supplier) {
		uavWorkbenchScreenOpenSupplier = Objects.requireNonNull(supplier, "supplier");
	}

	public static boolean isUavWorkbenchScreenOpen() {
		return uavWorkbenchScreenOpenSupplier.getAsBoolean();
	}

	public static void openUavWorkbenchScreen(String droneItemId) {
		if (uavWorkbenchScreenOpener != null && droneItemId != null) {
			uavWorkbenchScreenOpener.accept(droneItemId);
		}
	}

	public static void setUavLauncherControlScreenOpener(IntConsumer opener) {
		uavLauncherControlScreenOpener = opener;
	}

	public static void setUavLauncherControlScreenOpenSupplier(BooleanSupplier supplier) {
		uavLauncherControlScreenOpenSupplier = Objects.requireNonNull(supplier, "supplier");
	}

	public static boolean isUavLauncherControlScreenOpen() {
		return uavLauncherControlScreenOpenSupplier.getAsBoolean();
	}

	public static void openUavLauncherControlScreen(int launcherId) {
		if (uavLauncherControlScreenOpener != null) {
			uavLauncherControlScreenOpener.accept(launcherId);
		}
	}

	public static void setLocalPreppedDroneConfig(String droneId, boolean batteryInstalled) {
		setLocalPreppedDroneConfig(droneId, batteryInstalled, "", 0, false);
	}

	public static void setLocalPreppedDroneConfig(
		String droneId,
		boolean batteryInstalled,
		String payloadId,
		boolean fiberSpool
	) {
		int count = (payloadId != null && !payloadId.isEmpty()) ? 1 : 0;
		setLocalPreppedDroneConfig(droneId, batteryInstalled, payloadId, count, fiberSpool);
	}

	public static void setLocalPreppedDroneConfig(
		String droneId,
		boolean batteryInstalled,
		String payloadId,
		int payloadCount,
		boolean fiberSpool
	) {
		localPreppedDroneId = droneId;
		localPreppedBatteryInstalled = batteryInstalled;
		localPreppedPayloadId = payloadId != null ? payloadId : "";
		localPreppedPayloadCount = localPreppedPayloadId.isEmpty() ? 0 : Math.clamp(payloadCount, 1, 2);
		localPreppedFiberSpool = fiberSpool;
	}

	public static void clearLocalPreppedDroneConfig() {
		localPreppedDroneId = null;
		localPreppedBatteryInstalled = false;
		localPreppedPayloadId = "";
		localPreppedPayloadCount = 0;
		localPreppedFiberSpool = false;
	}

	public static String localPreppedDroneId() {
		return localPreppedDroneId;
	}

	public static boolean localPreppedBatteryInstalled() {
		return localPreppedBatteryInstalled;
	}

	public static String localPreppedPayloadId() {
		return localPreppedPayloadId;
	}

	public static int localPreppedPayloadCount() {
		return localPreppedPayloadCount;
	}

	public static boolean localPreppedFiberSpool() {
		return localPreppedFiberSpool;
	}

	public static boolean isLocalDronePrepped(String droneId) {
		return droneId != null && droneId.equals(localPreppedDroneId) && localPreppedBatteryInstalled;
	}

	public static boolean isLocalPumaDepletedOfBattery() {
		return EquipmentAssetRegistry.ID_RQ20_PUMA.equals(localPreppedDroneId) && !localPreppedBatteryInstalled;
	}

	public static void openVehicleRadioScreen(int vehicleId, CabRadioStyle style, ScreenAnchor anchor) {
		if (vehicleRadioScreenOpener != null) {
			vehicleRadioScreenOpener.open(vehicleId, style, anchor);
		}
	}

	public static void openTacticalRadioScreen() {
		if (tacticalRadioScreenOpener != null) {
			tacticalRadioScreenOpener.run();
		}
	}

	public static void openEwJammerScreen(int jammerId) {
		if (ewJammerScreenOpener != null) {
			ewJammerScreenOpener.open(jammerId);
		}
	}

	@Override
	public void onInitializeClient() {
		FabricLoader.getInstance().getModContainer(MOD_ID).ifPresent(container ->
			ResourceLoader.registerBuiltinPack(
				Identifier.fromNamespaceAndPath(MOD_ID, "vanilla_plus_atmosphere"),
				container,
				Component.literal("Sector-0 Vanilla+ Atmosphere"),
				PackActivationType.DEFAULT_ENABLED
			)
		);
		registerCreativeTabs();
		Sector0Network.register(WORLD_STATE);
		Sector0WorldRenderer.setFlirActiveSupplier(
			() -> OPTICS_STATE.isFlirActive() || UavCameraState.shared().isFlirActive()
		);
		Sector0WorldRenderer.setNvgActiveSupplier(() ->
			OPTICS_STATE.isNvgActive()
				|| (WORLD_STATE.localSeat().isEmpty()
					&& !UavCameraState.shared().isActive()
					&& WORLD_STATE.weaponState().isInfantryNvgActive())
		);
		setUavCameraOrMissionActiveSupplier(
			() -> UavCameraState.shared().isActive() || isUavMissionScreenOpen() || isUavWorkbenchScreenOpen()
		);
		EquipmentWorldRenderer.setLocalFpvGogglesLoweredSupplier(
			() -> UavCameraState.shared().isActive()
				&& UavCameraState.shared().feedMode() == UavCameraState.CameraFeedMode.FPV_CAM
		);
		Sector0WorldRenderer.setFirstPersonOpticRoleResolver(OPTICS_STATE::activeFirstPersonOpticRole);
		Sector0WorldRenderer.setVfxRenderer(VFX_RENDERER);
		Sector0WorldRenderer.register(WORLD_STATE, ASSET_REGISTRY);
		Sector0Keybinds.register(WORLD_STATE, ASSET_REGISTRY, INPUT_CONTROLLER);
		setVehicleRadioScreenOpener((vehicleId, style, anchor) -> {
			Minecraft mc = Minecraft.getInstance();
			if (mc != null) {
				mc.gui.setScreen(new VehicleRadioScreen(vehicleId, style, anchor));
			}
		});
		setEwJammerScreenOpener(jammerId -> {
			Minecraft mc = Minecraft.getInstance();
			if (mc != null) {
				mc.gui.setScreen(new EwJammerConfigScreen(jammerId));
			}
		});
		setTacticalRadioScreenOpener(() -> {
			Minecraft mc = Minecraft.getInstance();
			if (mc != null) {
				mc.gui.setScreen(new TacticalRadioScreen());
			}
		});
		setTacticalRadioScreenOpenSupplier(() -> {
			Minecraft mc = Minecraft.getInstance();
			return mc != null && mc.gui.screen() instanceof TacticalRadioScreen;
		});
		setUavMissionScreenOpener((launcherId, mode) -> {
			Minecraft mc = Minecraft.getInstance();
			if (mc != null) {
				mc.gui.setScreen(new UavMissionScreen(launcherId, mode));
			}
		});
		setUavMissionScreenOpenSupplier(() -> {
			Minecraft mc = Minecraft.getInstance();
			return mc != null && mc.gui.screen() instanceof UavMissionScreen;
		});
		setUavWorkbenchScreenOpener(droneId -> {
			Minecraft mc = Minecraft.getInstance();
			if (mc != null && droneId != null) {
				mc.gui.setScreen(new UavWorkbenchScreen(droneId));
			}
		});
		setUavWorkbenchScreenOpenSupplier(() -> {
			Minecraft mc = Minecraft.getInstance();
			return mc != null && mc.gui.screen() instanceof UavWorkbenchScreen;
		});
		setUavLauncherControlScreenOpener(launcherId -> {
			Minecraft mc = Minecraft.getInstance();
			if (mc != null) {
				mc.gui.setScreen(new UavLauncherControlScreen(launcherId));
			}
		});
		setUavLauncherControlScreenOpenSupplier(() -> {
			Minecraft mc = Minecraft.getInstance();
			return mc != null && mc.gui.screen() instanceof UavLauncherControlScreen;
		});
		PictureInPictureRendererRegistry.register(ctx -> new VehicleXRayPipRenderer.OwnTankHologramRenderer());
		PictureInPictureRendererRegistry.register(ctx -> new VehicleXRayPipRenderer.XRayHitcamRenderer());
		PictureInPictureRendererRegistry.register(ctx -> new TacticalRadioPipRenderer());
		PictureInPictureRendererRegistry.register(ctx -> new UavWorkbenchPipRenderer());
		PictureInPictureRendererRegistry.register(ctx -> new MedicalInspectionPipRenderer());
		PictureInPictureRendererRegistry.register(ctx -> new MagPackingPipRenderer());
		Sector0HudRenderer.register(WORLD_STATE, ASSET_REGISTRY, OPTICS_STATE, INPUT_CONTROLLER);
		WeaponCalloutRenderer.register();
		registerWeaponAmmoTooltips();
		WORLD_STATE.addClearListener(OPTICS_STATE::resetAll);
		WORLD_STATE.addClearListener(CAMERA_SHAKE::reset);
		WORLD_STATE.addClearListener(() -> {
			lastTrackedBumpVehicleId = Integer.MIN_VALUE;
			lastTrackedVelX = 0.0f;
			lastTrackedVelY = 0.0f;
			lastTrackedVelZ = 0.0f;
			DETACHED_TURRET_SHAKE_SEEN.clear();
		});
		WORLD_STATE.addClearListener(SHELL_CASING_POOL::clear);
		WORLD_STATE.addClearListener(HUMANOID_RAGDOLL_SOLVER::clear);
		WORLD_STATE.addClearListener(MEDICAL_CLIENT_STATE::clear);
		WORLD_STATE.addClearListener(PROVISION_LOOP_CONTROLLER::resetSilent);
		WORLD_STATE.addClearListener(MUZZLE_BLAST_POOL::clear);
		WORLD_STATE.addClearListener(RAGDOLL_NPC_MANAGER::clear);
		WORLD_STATE.addClearListener(AUDIO_ENGINE::clear);
		WORLD_STATE.addClearListener(SATELLITE_TILE_CACHE::clear);
		WORLD_STATE.addClearListener(() -> {
			MICROPHONE_CAPTURE.setTransmitting(false);
			RADIO_UDP_CLIENT.disconnect();
			RADIO_AUDIO_MIXER.clear();
			RADIO_CLIENT_STATE.clear();
			EquipmentWorldRenderer.clearEphemeralState();
		});
		WORLD_STATE.addClearListener(() -> {
			ArtilleryStrategicCamera stratCam = ArtilleryStrategicCamera.shared();
			stratCam.deactivate();
			stratCam.clearSavedPlan();
			UavMissionScreen.clearAllSavedPlans();
			UavCameraState.shared().reset();
			UavHudOverlay.clearMatrices();
			FiberFilamentRenderer.clearCache();
			clearLocalPreppedDroneConfig();
		});
		WORLD_STATE.addClearListener(BlastWaveScheduler.shared()::clear);
		WORLD_STATE.addClearListener(ConcussionController.shared()::reset);
		WORLD_STATE.addClearListener(Sector0AtmosphereState.shared()::reset);
		WORLD_STATE.addClearListener(Sector0WaterRenderer::clearCache);
		WORLD_STATE.addClearListener(ColdBreathController.shared()::clear);
		WORLD_STATE.addClearListener(SupersonicCrackSolver.shared()::clear);
		WORLD_STATE.addClearListener(WeaponShaderBridge::reset);
		WORLD_STATE.addClearListener(com.sector0.client.weapon.WeaponWorldRenderer::clearAllThirdPersonMuzzles);
		WORLD_STATE.addClearListener(GEAR_CLIENT_STATE::clear);
		WORLD_STATE.addClearListener(com.sector0.client.render.ArticulatedPlayerRenderer::clearClientState);
		WORLD_STATE.addClearListener(() -> {
			MedicalShaderBridge.resetHitFlash();
			barrelWispAccumS = 0.0f;
			lastTrackedLocalHp = -1.0f;
		});
		WORLD_STATE.addApplyListener(Sector0ClientMod::onServerMessageCameraShake);
		WORLD_STATE.addApplyListener(AUDIO_ENGINE::onServerMessage);
		WORLD_STATE.addApplyListener(Sector0ClientMod::onServerMessageRadio);
		WORLD_STATE.addApplyListener(Sector0ClientMod::onServerMessageUav);
		WORLD_STATE.addApplyListener(EquipmentWorldRenderer::onServerMessage);
		WORLD_STATE.addApplyListener(msg -> UavCameraState.shared().onServerMessage(msg, WORLD_STATE));
		ClientTickEvents.END_CLIENT_TICK.register(client -> {
			if (client.player != null) {
				int entityId = client.player.getId();
				WORLD_STATE.setLocalPlayerEntityId(entityId);
				INPUT_CONTROLLER.setLocalPlayerEntityId(entityId);
			}
			if (client.level != null && !client.isPaused()) {
				pollRecordingHudToggleKey(client);
				LevelSolidBlockQuery solidQuery = new LevelSolidBlockQuery(client.level);
				WORLD_STATE.tick(0.05f, solidQuery, ASSET_REGISTRY);
				Sector0Keybinds.stepParkourEndTick(client, solidQuery);
				EquipmentWorldRenderer.tickEffects(0.05f, solidQuery);
				MEDICAL_CLIENT_STATE.syncFromWorld(WORLD_STATE, System.currentTimeMillis());
				tickLocalWeaponTimers(client);
				tickBlock5GearRuntime(client);
				java.util.List<ActiveWeaponBullet> terminalBullets = WORLD_STATE.drainPendingTerminalWeaponBullets();
				processWeaponVfxEvents(client, solidQuery, terminalBullets);
				WeaponShaderBridge.tick(0.05f);
				MedicalShaderBridge.tickHitFlash(0.05f);
				syncLivePlayerRagdollsAndDeathScreen(client);
				RAGDOLL_NPC_MANAGER.tick(0.05f, WORLD_STATE, solidQuery, MUZZLE_BLAST_POOL);
				PARTICLE_EMITTER.tick(client.level);

				boolean seatEnclosed = ConcussionController.isLocalPlayerEnclosed(WORLD_STATE, ASSET_REGISTRY);
				double[] listenerPos = resolveListenerPos(client);
				if (listenerPos != null) {
					int localVehicleId = WORLD_STATE.localSeat().map(SeatBinding::vehicleId).orElse(Integer.MIN_VALUE);
					int localPlayerId = WORLD_STATE.localPlayerEntityId();
					boolean localProne = WORLD_STATE.weaponState().getLocalStance() == PlayerStance.PRONE;
					float listenerYawDeg = resolveListenerYawDeg(client);
					BlastWaveScheduler.shared().tick(
						0.05f,
						listenerPos[0], listenerPos[1], listenerPos[2],
						listenerYawDeg,
						seatEnclosed,
						CAMERA_SHAKE,
						ConcussionController.shared()
					);
					SupersonicCrackSolver.shared().processProjectiles(
						WORLD_STATE.projectiles(),
						localVehicleId,
						listenerPos[0], listenerPos[1], listenerPos[2],
						seatEnclosed,
						CAMERA_SHAKE,
						AUDIO_ENGINE,
						client
					);
					SupersonicCrackSolver.shared().processSmallArmsBullets(
						WORLD_STATE.activeWeaponBullets(),
						terminalBullets,
						localPlayerId,
						listenerPos[0], listenerPos[1], listenerPos[2],
						localProne,
						seatEnclosed,
						CAMERA_SHAKE,
						AUDIO_ENGINE,
						client
					);
				}
				ConcussionController.shared().tick(0.05f, seatEnclosed);
				// Tick audio after blast-wave & concussion updates so tinnitus/ducking has 0-tick lag.
				AUDIO_ENGINE.tick(client);
				AUDIO_ENGINE.tickEwJammers(client, RADIO_CLIENT_STATE);
				tickRadioAudioPipeline(client);
			} else if (client.level == null) {
				GEAR_CLIENT_STATE.clear();
				com.sector0.client.render.ArticulatedPlayerRenderer.clearClientState();
				PARKOUR_CONTROLLER.reset();
				Sector0AudioEngine.setGearLowPassGainHf(1.0f);
				AUDIO_ENGINE.tickNvgHumLoop(client, false);
				lastSyncedLocalNvgActive = false;
				lastSyncedBackpackOpen = false;
			}
		});
		// Pump OpenAL radio buffers & seated 3D spatial panning at render-frame rate on the render thread
		// so 50 ms tick jitter during driving never starves the 40 ms audio stream or lags head turns.
		LevelRenderEvents.COLLECT_SUBMITS.register(ctx -> {
			Minecraft client = Minecraft.getInstance();
			if (client != null && client.level != null && !client.isPaused()) {
				tickRadioAudioPipeline(client);
			}
		});
		ClientLifecycleEvents.CLIENT_STOPPING.register(client -> {
			MICROPHONE_CAPTURE.close();
			RADIO_UDP_CLIENT.close();
			RADIO_AUDIO_MIXER.clear();
			Sector0ShaderBridge.close();
			Sector0AtmosphereBridge.close();
			Sector0ShadowRenderer.close();
			Sector0WaterRenderer.close();
			UavSignalShaderBridge.close();
			MedicalShaderBridge.close();
			WeaponShaderBridge.close();
			SATELLITE_TILE_CACHE.close();
		});
		QaBridgeServer.startIfEnabled();
		LOGGER.info("Sector-0 Fabric client initialized");
	}

	private static boolean prevBackslashHudKeyDown;

	private static void pollRecordingHudToggleKey(Minecraft client) {
		if (client == null || client.getWindow() == null || client.player == null) {
			prevBackslashHudKeyDown = false;
			return;
		}
		if (client.gui != null && client.gui.screen() != null) {
			prevBackslashHudKeyDown = false;
			return;
		}
		boolean down = com.mojang.blaze3d.platform.InputConstants.isKeyDown(
			com.mojang.blaze3d.platform.InputConstants.KEY_BACKSLASH
		);
		if (down && !prevBackslashHudKeyDown) {
			Sector0HudRenderer.toggleRecordingHudHidden();
		}
		prevBackslashHudKeyDown = down;
	}

	private static void tickLocalWeaponTimers(Minecraft client) {
		if (client == null || client.player == null) {
			return;
		}
		WeaponClientState ws = WORLD_STATE.weaponState();
		float adsTimeMult = 1.0f;
		float weaponErgo = 60.0f;
		if (ws.isHoldingFirearm()) {
			EffectiveWeaponStats stats = WEAPON_ASSET_REGISTRY.catalog().effectiveStats(
				ws.heldWeaponId(), ws.equippedAttachments(), ws.tacticalMode()
			);
			adsTimeMult = stats.adsTimeMult();
			weaponErgo = stats.ergo();
		}
		var detMedOpt = WORLD_STATE.localDetailedMedical();
		float medAdsMult = detMedOpt.map(d -> d.weaponMods().adsSpeedMult()).orElse(1.0f);
		float effectivePain01 = detMedOpt.map(d -> d.effectivePain01()).orElse(0.0f);
		float hydration01 = detMedOpt.map(d -> Math.clamp(d.hydration() / 100.0f, 0.0f, 1.0f)).orElse(1.0f);
		float energy01 = detMedOpt.map(d -> Math.clamp(d.energy() / 100.0f, 0.0f, 1.0f)).orElse(1.0f);
		float leftArmHp = 1.0f;
		float rightArmHp = 1.0f;
		boolean leftArmFrac = false;
		boolean rightArmFrac = false;
		boolean anyBleeding = false;
		if (detMedOpt.isPresent()) {
			var zones = detMedOpt.get().zones();
			anyBleeding = MedicalClientState.anyBleeding(zones);
			for (var z : zones) {
				if (z.zone() == com.sector0.client.protocol.Sector0Messages.BodyZone.LEFT_ARM) {
					leftArmHp = z.baseMaxHp() > 0.0f ? Math.clamp(z.hp() / z.baseMaxHp(), 0.0f, 1.0f) : 0.0f;
					for (var w : z.wounds()) {
						if (w.kind() == MedicalClientState.WOUND_FRACTURE) {
							leftArmFrac = true;
							break;
						}
					}
				} else if (z.zone() == com.sector0.client.protocol.Sector0Messages.BodyZone.RIGHT_ARM) {
					rightArmHp = z.baseMaxHp() > 0.0f ? Math.clamp(z.hp() / z.baseMaxHp(), 0.0f, 1.0f) : 0.0f;
					for (var w : z.wounds()) {
						if (w.kind() == MedicalClientState.WOUND_FRACTURE) {
							rightArmFrac = true;
							break;
						}
					}
				}
			}
		}
		boolean creativeOrSpec = client.player.isCreative() || client.player.isSpectator();
		ws.updatePhysioAndStaminaContext(
			creativeOrSpec,
			weaponErgo,
			effectivePain01,
			leftArmHp,
			rightArmHp,
			leftArmFrac,
			rightArmFrac,
			hydration01,
			energy01,
			anyBleeding,
			ConcussionController.shared().intensity(),
			com.sector0.client.render.MedicalShaderBridge.adrenalineIntensity01(),
			com.sector0.client.render.MedicalShaderBridge.morphineIntensity01(),
			client.player.onGround()
		);
		Vec3 dm = client.player.getDeltaMovement();
		float horizSpeedMps = (float) Math.hypot(dm.x, dm.z) * 20.0f;
		boolean inRain = client.level != null && client.level.isRainingAt(client.player.blockPosition());
		boolean inWater = client.player.isInWater();
		if (!ws.isRenderFrameDriven(System.nanoTime())) {
			float vx = (float) dm.x * 20.0f;
			float vy = (float) dm.y * 20.0f;
			float vz = (float) dm.z * 20.0f;
			float yawRad = (float) Math.toRadians(client.player.getYRot());
			float fwdX = -(float) Math.sin(yawRad);
			float fwdZ = (float) Math.cos(yawRad);
			float rightX = -(float) Math.cos(yawRad);
			float rightZ = -(float) Math.sin(yawRad);
			boolean sprintPose = ws.isSprintActive() && !ws.isCustomizeMode() && ws.adsProgress01() < 0.15f && !ws.isReloading();
			ws.physics().stepMovementKinematics(
				0.05f, sprintPose, ws.isLocalCrawling(),
				vx * rightX + vz * rightZ, vx * fwdX + vz * fwdZ, vy, client.player.onGround()
			);
		}
		ws.stepVisualTimers(0.05f, adsTimeMult, medAdsMult, horizSpeedMps, inRain, inWater);

		// Note: weapon foley cues (mag_out, mag_in, mag_seat/slap, bolt_rack, bolt_close, draw, put_away)
		// are drained and played cleanly by AUDIO_ENGINE.tickWeaponFoleyCues() with all 11 cues mapped.

		// Surface-aware prone crawl foley, diegetic jump-effort exhale & grounded landing gear thud — works BOTH armed AND unarmed!
		if (WORLD_STATE.localSeat().isEmpty() && !UavCameraState.shared().isActive()) {
			int jumpEffortTier = ws.consumePendingJumpEffortTier();
			if (jumpEffortTier >= 1) {
				AUDIO_ENGINE.playWeaponFoley(
					client,
					Sector0AudioEngine.PLAYER_VOICE_JUMP_EFFORT,
					jumpEffortTier >= 2 ? 0.56f : 0.36f,
					jumpEffortTier >= 2 ? 0.94f : 1.05f
				);
			}
			float landImp = ws.physics().consumeLandingSoundImpact01();
			if (landImp > 0.12f) {
				AUDIO_ENGINE.playWeaponFoley(
					client,
					Sector0AudioEngine.PLAYER_LAND_HEAVY,
					Math.clamp(0.28f + 0.48f * landImp, 0.28f, 0.78f),
					0.93f + 0.14f * (1.0f - landImp)
				);
				if (client.level != null && landImp >= 0.22f) {
					PARTICLE_EMITTER.emitTacticalMovementDust(
						client.level,
						client.player.getX(), client.player.getY(), client.player.getZ(),
						Math.clamp(landImp, 0.30f, 1.0f),
						landImp >= 0.55f ? 6 : 4
					);
				}
			}
			if (ws.isLocalCrawling() && client.player.onGround()) {
				crawlFoleyAccumS += 0.05f;
				float strokeInterval = (crawlStrokeParity & 1) == 0 ? 0.43f : 0.51f;
				if (crawlFoleyAccumS >= strokeInterval) {
					crawlFoleyAccumS = 0.0f;
					crawlStrokeParity++;
					net.minecraft.sounds.SoundEvent crawlSfx = resolveCrawlSurfaceSound(client);
					float pitch = ((crawlStrokeParity & 1) == 0 ? 0.92f : 1.01f) + (System.nanoTime() & 0x7) * 0.012f;
					float gain = (crawlStrokeParity & 1) == 0 ? 0.54f : 0.62f;
					AUDIO_ENGINE.playWeaponFoley(client, crawlSfx, gain, pitch);
				}
			} else {
				crawlFoleyAccumS = 0.30f;
			}
		} else {
			ws.physics().consumeLandingSoundImpact01();
			crawlFoleyAccumS = 0.0f;
		}

		// Surface server reload rejection hints ("Нет запасного магазина" / "Обойма уже полная").
		String rejectToast = ws.consumePendingRejectToast();
		if (rejectToast != null && !rejectToast.isEmpty()) {
			ws.showToast(rejectToast, 0xFFE5B44B, System.currentTimeMillis());
		}

		// Smooth barrel heat smoke wisps starting at heat01 > 0.18 with cadence ramping up as barrel gets hotter.
		if (ws.isHoldingFirearm() && ws.heat01() > 0.18f && ws.hasLastMuzzleTransform()) {
			barrelWispAccumS += 0.05f;
			float intervalS = Math.clamp(0.46f - 0.36f * ws.heat01(), 0.10f, 0.46f);
			if (barrelWispAccumS >= intervalS) {
				barrelWispAccumS = 0.0f;
				double[] mp = ws.lastMuzzleWorldPos();
				MUZZLE_BLAST_POOL.spawnBarrelOverheatWisp(mp[0], mp[1] + 0.02, mp[2], ws.heat01());
			}
		} else {
			barrelWispAccumS = 0.0f;
		}
	}

	private static net.minecraft.sounds.SoundEvent resolveCrawlSurfaceSound(Minecraft client) {
		if (client == null || client.level == null || client.player == null) {
			return Sector0AudioEngine.PLAYER_CRAWL_DIRT;
		}
		BlockPos below = BlockPos.containing(client.player.getX(), client.player.getY() - 0.25, client.player.getZ());
		var state = client.level.getBlockState(below);
		return resolveCrawlSurfaceSoundByKey(state.getBlock().getDescriptionId());
	}

	static net.minecraft.sounds.SoundEvent resolveCrawlSurfaceSoundByKey(String key) {
		if (key == null || key.isEmpty()) {
			return Sector0AudioEngine.PLAYER_CRAWL_DIRT;
		}
		if (key.contains("iron") || key.contains("copper") || key.contains("gold") || key.contains("netherite")
			|| key.contains("anvil") || key.contains("chain") || key.contains("metal") || key.contains("bars")
			|| key.contains("rail") || key.contains("hopper") || key.contains("cauldron")) {
			return Sector0AudioEngine.PLAYER_CRAWL_METAL;
		}
		if (key.contains("wood") || key.contains("plank") || key.contains("log") || key.contains("stem")
			|| key.contains("bamboo") || key.contains("fence") || key.contains("door") || key.contains("trapdoor")
			|| key.contains("chest") || key.contains("barrel") || key.contains("bookshelf") || key.contains("scaffolding")) {
			return Sector0AudioEngine.PLAYER_CRAWL_WOOD;
		}
		if (key.contains("sand") || key.contains("snow") || key.contains("powder") || key.contains("gravel")) {
			return Sector0AudioEngine.PLAYER_CRAWL_SAND;
		}
		if (key.contains("stone") || key.contains("cobble") || key.contains("brick") || key.contains("concrete")
			|| key.contains("slate") || key.contains("andesite") || key.contains("granite") || key.contains("diorite")
			|| key.contains("terracotta") || key.contains("obsidian") || key.contains("basalt") || key.contains("quartz")
			|| key.contains("prismarine") || key.contains("tuff") || key.contains("calcite") || key.contains("bedrock")
			|| key.contains("glass")) {
			return Sector0AudioEngine.PLAYER_CRAWL_STONE;
		}
		if (key.contains("grass") || key.contains("moss") || key.contains("leaves") || key.contains("fern")
			|| key.contains("bush") || key.contains("vine") || key.contains("hay") || key.contains("azalea")) {
			return Sector0AudioEngine.PLAYER_CRAWL_GRASS;
		}
		return Sector0AudioEngine.PLAYER_CRAWL_DIRT;
	}

	private static void registerWeaponAmmoTooltips() {
		ItemTooltipCallback.EVENT.register((stack, ctx, flag, lines) -> {
			if (stack == null || stack.isEmpty() || lines == null) {
				return;
			}
			String itemId = WeaponAssetRegistry.resolveHeldItemId(stack).orElse("");
			if (itemId.isEmpty()) {
				return;
			}
			WeaponCatalog catalog = WEAPON_ASSET_REGISTRY.catalog();
			if (WeaponAssetRegistry.isMagazineId(itemId)) {
				byte[] rounds = WeaponAssetRegistry.readMagRounds(stack);
				int cap = catalog.attachment(itemId).map(m -> m.capacity()).orElse(30);
				String topAmmo = rounds.length > 0
					? " • " + WeaponAssetRegistry.ammoShortNameRu(rounds[rounds.length - 1] & 0xFF)
					: "";
				ChatFormatting col = rounds.length == 0
					? ChatFormatting.RED
					: (rounds.length >= cap ? ChatFormatting.GREEN : ChatFormatting.YELLOW);
				lines.add(Component.literal("Патроны: " + rounds.length + " / " + cap + topAmmo).withStyle(col));
			} else if (WeaponAssetRegistry.isAmmoBoxId(itemId)) {
				int count = WeaponAssetRegistry.readAmmoBoxCount(stack);
				int ammoId = WeaponAssetRegistry.readAmmoBoxAmmoId(stack);
				int cap = catalog.ammoBox(itemId).map(b -> b.capacity()).orElse(30);
				String ammoName = ammoId > 0 ? " • " + WeaponAssetRegistry.ammoShortNameRu(ammoId) : "";
				ChatFormatting col = count <= 0 ? ChatFormatting.RED : ChatFormatting.GOLD;
				lines.add(Component.literal("В пачке: " + count + " / " + cap + ammoName).withStyle(col));
			} else if (catalog.weapon(itemId).isPresent()) {
				String[] atts = WeaponAssetRegistry.readWeaponAttachmentsFromNbt(stack, catalog);
				String magId = atts.length > AttachSlotKind.MAG.ordinal() ? atts[AttachSlotKind.MAG.ordinal()] : "";
				int chamber = WeaponAssetRegistry.readWeaponChamberAmmoId(stack);
				if (magId != null && !magId.isEmpty()) {
					byte[] rounds = WeaponAssetRegistry.readMagRounds(stack);
					int cap = catalog.attachment(magId).map(m -> m.capacity()).orElse(30);
					String extra = chamber > 0 ? " (+1 в стволе)" : "";
					lines.add(Component.literal("Магазин: " + rounds.length + " / " + cap + extra).withStyle(ChatFormatting.GRAY));
				} else if (chamber > 0) {
					lines.add(Component.literal("Без магазина (+1 в стволе)").withStyle(ChatFormatting.YELLOW));
				} else {
					lines.add(Component.literal("Без магазина").withStyle(ChatFormatting.RED));
				}
			}
		});
	}

	private static void processWeaponVfxEvents(
		Minecraft client,
		LevelSolidBlockQuery solidQuery,
		java.util.List<ActiveWeaponBullet> terminalBullets
	) {
		int localId = client.player != null ? client.player.getId() : Integer.MIN_VALUE;
		WeaponClientState ws = WORLD_STATE.weaponState();
		long vfxNowMs = System.currentTimeMillis();
		for (WeaponShotBroadcast shot : WORLD_STATE.drainPendingWeaponShots()) {
			double[] muzzle = shot.muzzleWorld().clone();
			float[] vel = shot.velocity();
			if (client.player != null) {
				double sdx = muzzle[0] - client.player.getX();
				double sdy = muzzle[1] - client.player.getY();
				double sdz = muzzle[2] - client.player.getZ();
				if (sdx * sdx + sdy * sdy + sdz * sdz < 40.0 * 40.0) {
					Sector0AtmosphereState.shared().addCombatHazeImpulse(0.014f);
				}
			}
			boolean isLocalShooter = localId != Integer.MIN_VALUE && shot.shooterEntityId() == localId;
			if (isLocalShooter && ws.hasLastMuzzleTransform()) {
				double[] liveLocal = ws.lastMuzzleWorldPos();
				double dx = liveLocal[0] - muzzle[0];
				double dy = liveLocal[1] - muzzle[1];
				double dz = liveLocal[2] - muzzle[2];
				if (dx * dx + dy * dy + dz * dz < 3.24) {
					muzzle[0] = liveLocal[0];
					muzzle[1] = liveLocal[1];
					muzzle[2] = liveLocal[2];
				}
			} else if (!isLocalShooter) {
				double[] live3p = new double[3];
				if (com.sector0.client.weapon.WeaponWorldRenderer.copyLastThirdPersonMuzzle(shot.shooterEntityId(), live3p, null)) {
					double dx = live3p[0] - muzzle[0];
					double dy = live3p[1] - muzzle[1];
					double dz = live3p[2] - muzzle[2];
					if (dx * dx + dy * dy + dz * dz < 4.84) {
						muzzle[0] = live3p[0];
						muzzle[1] = live3p[1];
						muzzle[2] = live3p[2];
					}
				}
			}
			boolean isM4 = shot.weaponKind() == 1 || (shot.weaponKind() == 0 && shot.ammoId() >= 5 && shot.ammoId() <= 7);
			boolean isLocalBoltAction = isLocalShooter && shot.weaponKind() == 2;
			if (!isLocalShooter || !ws.consumeLocalPredictedShotFlash(vfxNowMs)) {
				MUZZLE_BLAST_POOL.spawnSmallArmsMuzzleFlash(
					muzzle[0], muzzle[1], muzzle[2],
					vel[0], vel[1], vel[2],
					shot.weaponKind(), shot.muzzleKind(), shot.suppressed()
				);
			}
			double ex;
			double ey;
			double ez;
			if (localId != Integer.MIN_VALUE && shot.shooterEntityId() == localId && ws.hasLastEjectPortPos()) {
				double[] ep = ws.lastEjectPortWorldPos();
				ex = ep[0];
				ey = ep[1];
				ez = ep[2];
			} else {
				// Approximate receiver ejection port behind muzzle along shot axis
				float sp = (float) Math.sqrt(vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]);
				float inv = sp > 1e-4f ? 1.0f / sp : 0.0f;
				double backM = (shot.weaponKind() == 4 || shot.weaponKind() == 5) ? 0.14 : 0.48;
				ex = muzzle[0] - vel[0] * inv * backM;
				ey = muzzle[1] - vel[1] * inv * backM;
				ez = muzzle[2] - vel[2] * inv * backM;
			}
			float shooterVx = 0.0f;
			float shooterVy = 0.0f;
			float shooterVz = 0.0f;
			if (localId != Integer.MIN_VALUE && shot.shooterEntityId() == localId && client.player != null) {
				var dm = client.player.getDeltaMovement();
				shooterVx = (float) (dm.x * 20.0);
				shooterVy = (float) (dm.y * 20.0);
				shooterVz = (float) (dm.z * 20.0);
			}
			// Manual bolt-action sniper (AWM) ejects its spent .338 brass casing DURING bolt_cycle pull, not on trigger pull!
			if (!isLocalBoltAction) {
				SHELL_CASING_POOL.spawnRifleCasing(ex, ey, ez, vel[0], vel[1], vel[2], shooterVx, shooterVy, shooterVz, isM4);
			}
			// Guarantee an immediate parallax-sweeping air-wake / blazing tracer streak from muzzle downrange on shot 0!
			float shotSpd = (float) Math.sqrt(vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]);
			if (shotSpd > 25.0f) {
				boolean isTracer = shot.ammoId() == 3 || shot.ammoId() == 7;
				float invS = 1.0f / shotSpd;
				double startDist = isTracer ? 1.4 : 0.65;
				double endDist = Math.min(shotSpd * 0.042, 34.0);
				MUZZLE_BLAST_POOL.spawnSmallArmsVaporTrail(
					muzzle[0] + vel[0] * invS * startDist,
					muzzle[1] + vel[1] * invS * startDist,
					muzzle[2] + vel[2] * invS * startDist,
					muzzle[0] + vel[0] * invS * endDist,
					muzzle[1] + vel[1] * invS * endDist,
					muzzle[2] + vel[2] * invS * endDist,
					isTracer,
					shot.ammoId()
				);
			}
		}
		// Delayed .338 brass ejection triggered right as the player pulls back the AWM bolt handle!
		if (ws.consumePendingBoltCasingEject() && client.player != null) {
			double[] ep = ws.hasLastEjectPortPos()
				? ws.lastEjectPortWorldPos()
				: new double[] {client.player.getX(), client.player.getEyeY() - 0.12, client.player.getZ()};
			var look = client.player.getLookAngle();
			var dm = client.player.getDeltaMovement();
			SHELL_CASING_POOL.spawnRifleCasing(
				ep[0], ep[1], ep[2],
				(float) (look.x * 450.0), (float) (look.y * 450.0), (float) (look.z * 450.0),
				(float) (dm.x * 20.0), (float) (dm.y * 20.0), (float) (dm.z * 20.0),
				true
			);
		}
		// Persistent fading flight wake / glowing tracer trails on active bullets so even open-sky & long-range
		// shots leave crisp visible ballistic streaks through the air!
		for (ActiveWeaponBullet ab : WORLD_STATE.activeWeaponBullets()) {
			if (ab.ageS() <= 0.36f) {
				double adx = ab.x() - ab.prevX();
				double ady = ab.y() - ab.prevY();
				double adz = ab.z() - ab.prevZ();
				if (adx * adx + ady * ady + adz * adz >= 0.25) {
					MUZZLE_BLAST_POOL.spawnSmallArmsVaporTrail(
						ab.prevX(), ab.prevY(), ab.prevZ(),
						ab.x(), ab.y(), ab.z(),
						ab.isTracer(), ab.ammoId()
					);
				}
			}
		}
		for (ActiveWeaponBullet tb : terminalBullets) {
			double dx = tb.x() - tb.prevX();
			double dy = tb.y() - tb.prevY();
			double dz = tb.z() - tb.prevZ();
			if (dx * dx + dy * dy + dz * dz >= 0.0625) {
				MUZZLE_BLAST_POOL.spawnSmallArmsVaporTrail(
					tb.prevX(), tb.prevY(), tb.prevZ(),
					tb.x(), tb.y(), tb.z(),
					tb.isTracer(), tb.ammoId()
				);
			}
		}
		for (WeaponBulletImpact impact : WORLD_STATE.drainPendingWeaponImpacts()) {
			MUZZLE_BLAST_POOL.onWeaponBulletImpact(impact, solidQuery);
			if (client.level != null) {
				double[] ip = impact.pos();
				BlockPos bp = BlockPos.containing(ip[0], ip[1], ip[2]);
				if (client.level.getFluidState(bp).is(net.minecraft.tags.FluidTags.WATER)
					|| client.level.getFluidState(bp.below()).is(net.minecraft.tags.FluidTags.WATER)) {
					Sector0AmbientVfxController.emitWaterImpactSplash(
						MUZZLE_BLAST_POOL, Sector0AtmosphereState.shared(),
						ip[0], ip[1], ip[2], 0.45f, (int) (vfxNowMs & 0x7FFF)
					);
				}
			}
			if (impact.materialClass() == 8) {
				double[] pos = impact.pos();
				float[] norm = impact.normal();
				double[] exitPos = impact.exitPos().orElse(null);
				boolean stampedNpc = RAGDOLL_NPC_MANAGER.recordFleshBulletImpact(
					pos[0], pos[1], pos[2], norm[0], norm[1], norm[2], exitPos
				);
				if (!stampedNpc) {
					boolean stampedPlayer = EquipmentWorldRenderer.recordPlayerFleshImpact(
						client, pos[0], pos[1], pos[2], norm[0], norm[1], norm[2], exitPos
					);
					if (!stampedPlayer) {
						HUMANOID_RAGDOLL_SOLVER.recordFleshBulletImpact(
							pos[0], pos[1], pos[2], norm[0], norm[1], norm[2], exitPos != null
						);
					}
				}
			}
		}
		for (WeaponBulletBounce bounce : WORLD_STATE.drainPendingWeaponBounces()) {
			MUZZLE_BLAST_POOL.onWeaponBulletBounce(bounce, solidQuery);
		}
	}

	private static void tickBlock5GearRuntime(Minecraft client) {
		if (client == null || client.level == null) {
			return;
		}
		int localId = client.player != null ? client.player.getId() : Integer.MIN_VALUE;
		if (!GEAR_CLIENT_STATE.isRenderFrameDriven(System.nanoTime())) {
			for (var p : client.level.players()) {
				var sync = WORLD_STATE.playerGear(p.getId()).orElse(null);
				float walkSpeed = p.walkAnimation.speed();
				float walkPhase = p.walkAnimation.position();
				boolean sprinting = p.isSprinting();
				float totalKg = sync != null ? sync.totalGearKgQ() / 100.0f : 0.0f;
				GEAR_CLIENT_STATE.tickEntity(p.getId(), sync, 0.05f, walkSpeed, walkPhase, sprinting, 0.0f, totalKg);
			}
		}

		// Sync authoritative NVG flag, combined helmet + NVG OpenAL EFX audio muffling, and EOP hum loop
		var localGear = WORLD_STATE.localPlayerGear().orElse(null);
		boolean onFoot = WORLD_STATE.localSeat().isEmpty() && !UavCameraState.shared().isActive();
		boolean serverNvg = localGear != null && (localGear.gearFlags() & Sector0Messages.GEAR_FLAG_NVG_ACTIVE) != 0;
		boolean effNvg = onFoot && serverNvg;
		WeaponClientState ws = WORLD_STATE.weaponState();
		if (effNvg != lastSyncedLocalNvgActive) {
			lastSyncedLocalNvgActive = effNvg;
			ws.setInfantryNvgActive(effNvg);
			ws.showToast(effNvg ? "ПНВ: ВКЛ" : "ПНВ: ВЫКЛ", 0xFF54F278, System.currentTimeMillis());
			AUDIO_ENGINE.playLocalNvgToggle(client, effNvg);
			Sector0Network.send(new WeaponObstructionSync(
				Math.clamp(Math.round(ws.obstruction01() * 255.0f), 0, 255),
				Math.clamp(Math.round(ws.adsProgress01() * 255.0f), 0, 255),
				ws.buildTacticalFlags()
			));
		}
		String wornHelmet = localGear != null ? localGear.helmetId() : "";
		Sector0AudioEngine.setGearLowPassGainHf(
			GearAssetRegistry.computeGearAudioMuffleGainHf(wornHelmet, effNvg)
		);
		AUDIO_ENGINE.tickNvgHumLoop(client, effNvg);

		// Auto-open diegetic BackpackScreen once the 0.50 s pull-off-back animation completes
		var bpSync = WORLD_STATE.localBackpackContents().orElse(null);
		boolean bpOpenNow = bpSync != null && bpSync.open();
		if (bpOpenNow && !lastSyncedBackpackOpen) {
			if (client.gui != null && client.gui.screen() == null) {
				client.gui.setScreen(new BackpackScreen());
			}
		} else if (!bpOpenNow && lastSyncedBackpackOpen) {
			if (client.gui != null && client.gui.screen() instanceof BackpackScreen) {
				client.gui.setScreen(null);
			}
		}
		lastSyncedBackpackOpen = bpOpenNow;

		// Drain spatial gear foley cues (Velcro, buckle, plate slide, zipper, heavy stride rattle)
		for (var foley : GEAR_CLIENT_STATE.drainPendingFoley()) {
			AUDIO_ENGINE.playGearFoley(client, foley);
		}

		// Drain 0x3E ArmorImpactEvent: material-specific sparks/dust, 1P/3P audio & first-person armor/helmet feedback
		for (ArmorImpactEvent ev : WORLD_STATE.drainPendingArmorImpacts()) {
			long armorNowMs = System.currentTimeMillis();
			MUZZLE_BLAST_POOL.onArmorImpact(ev);
			AUDIO_ENGINE.playArmorImpact(client, ev);
			com.sector0.client.render.ArticulatedPlayerRenderer.recordPlayerArmorImpact(ev.targetEntityId(), armorNowMs);
			double[] apos = ev.pos();
			if (apos != null && apos.length >= 3) {
				RAGDOLL_NPC_MANAGER.recordArmorImpactNear(apos[0], apos[1], apos[2], armorNowMs);
			}
			if (ev.targetEntityId() == localId && client.player != null) {
				applyLocalArmorImpactFeedback(client, ev, armorNowMs);
			}
		}
	}

	private static void applyLocalArmorImpactFeedback(Minecraft client, ArmorImpactEvent ev, long nowMs) {
		int zone = ev.bodyZone();
		int outcome = ev.outcome();
		if (outcome != 0 && outcome != 2) {
			return;
		}
		boolean seatEnclosed = ConcussionController.isLocalPlayerEnclosed(WORLD_STATE, ASSET_REGISTRY);
		WeaponClientState ws = WORLD_STATE.weaponState();
		double yawRad = Math.toRadians(client.player.getYRot());
		float fwdX = (float) -Math.sin(yawRad);
		float fwdZ = (float) Math.cos(yawRad);
		float rightX = (float) -Math.cos(yawRad);
		float rightZ = (float) -Math.sin(yawRad);
		float[] n = ev.normal();
		float nx = (n != null && n.length >= 3 && Float.isFinite(n[0])) ? n[0] : -fwdX;
		float nz = (n != null && n.length >= 3 && Float.isFinite(n[2])) ? n[2] : -fwdZ;
		// Outward surface normal projected into camera basis (+localRight = hit came from right side).
		float localRight = Math.clamp(nx * rightX + nz * rightZ, -1.0f, 1.0f);
		float localFwd = Math.clamp(nx * fwdX + nz * fwdZ, -1.0f, 1.0f);
		float sideSign = Math.abs(localRight) > 0.12f ? Math.signum(localRight) : (hitFlinchParity = -hitFlinchParity);
		float awaySign = -sideSign;

		if (zone == 0 && outcome == 2) {
			// Helmet ricochet: cranial stun flash, concussion blur/diplopia/sway + ear ringing + sharp head snap + sparks.
			ConcussionController.shared().applyHelmetImpact(true, 0.56f, 0.52f, seatEnclosed);
			CAMERA_SHAKE.addTrauma(0.30f);
			CAMERA_SHAKE.addFlinchKick(-2.4f, awaySign * 3.8f, awaySign * 5.8f, 0.36f);
			CAMERA_SHAKE.addFovKick(2.2f, 0.18f);
			WeaponShaderBridge.addSuppressionPulse(0.48f);
			ws.physics().triggerFlybyFlinch(awaySign, 0.85f);
			// Spawn glancing peripheral spark streaks just ahead of the visor edge so the player sees the ricochet in 1P.
			double eyeX = client.player.getX() + fwdX * 0.42 + rightX * (sideSign * 0.24);
			double eyeY = client.player.getEyeY() + 0.08;
			double eyeZ = client.player.getZ() + fwdZ * 0.42 + rightZ * (sideSign * 0.24);
			MUZZLE_BLAST_POOL.spawnSmallArmsSparkFan(
				eyeX, eyeY, eyeZ,
				fwdX * 0.55f + rightX * (awaySign * 0.80f), 0.18f, fwdZ * 0.55f + rightZ * (awaySign * 0.80f),
				8, 6.2f
			);
		} else if (zone == 0) {
			// Direct non-ricochet helmet stop: heavier concussion bell-ringing + blunt head jolt (suppresses blood flash).
			lastLocalArmorStopMs = nowMs;
			ConcussionController.shared().applyHelmetImpact(false, 0.66f, 0.38f, seatEnclosed);
			CAMERA_SHAKE.addTrauma(0.36f);
			CAMERA_SHAKE.addFlinchKick(localFwd * 2.8f - 1.8f, awaySign * 2.2f, awaySign * 4.5f, 0.42f);
			CAMERA_SHAKE.addFovKick(2.6f, 0.20f);
			WeaponShaderBridge.addSuppressionPulse(0.60f);
			ws.physics().triggerFlybyFlinch(awaySign, 0.80f);
		} else if (outcome == 0) {
			// Body armor / ballistic plate bullet absorption: wind-knocked-out chest punch + dark vignette (no blood capillaries).
			lastLocalArmorStopMs = nowMs;
			float pitchPunch = (localFwd >= 0.0f ? -2.2f : 2.6f) + 0.6f;
			CAMERA_SHAKE.addTrauma(0.24f);
			CAMERA_SHAKE.addFlinchKick(pitchPunch, awaySign * 1.9f, awaySign * 3.4f, 0.34f);
			CAMERA_SHAKE.addFovKick(2.0f, 0.16f);
			WeaponShaderBridge.addSuppressionPulse(0.55f);
			ws.physics().triggerFlybyFlinch(awaySign, 0.68f);
		} else {
			// Steel chest plate ricochet: lighter chest kick + peripheral steel spall sparks.
			CAMERA_SHAKE.addTrauma(0.16f);
			CAMERA_SHAKE.addFlinchKick(-1.3f, awaySign * 1.4f, awaySign * 2.3f, 0.26f);
			CAMERA_SHAKE.addFovKick(1.3f, 0.14f);
			WeaponShaderBridge.addSuppressionPulse(0.34f);
			ws.physics().triggerFlybyFlinch(awaySign, 0.50f);
		}
	}

	public static void onServerMessageUav(ServerMessage msg) {
		onServerMessageUav(msg, WORLD_STATE);
	}

	public static void onServerMessageUav(ServerMessage msg, ClientWorldState worldState) {
		if (msg instanceof UavSpawn spawn
			&& worldState != null
			&& localPreppedDroneId != null
			&& worldState.localPlayerEntityId() != Integer.MIN_VALUE
			&& spawn.ownerLauncherId() == 0
			&& spawn.ownerEntityId() == worldState.localPlayerEntityId()
			&& Objects.equals(spawn.specId(), localPreppedDroneId)) {
			clearLocalPreppedDroneConfig();
		}
	}

	private static void syncLivePlayerRagdollsAndDeathScreen(Minecraft client) {
		if (client == null || client.level == null) {
			return;
		}
		if (client.player != null) {
			MedicalDetailedState det = WORLD_STATE.localDetailedMedical().orElse(null);
			boolean localDead = det != null && det.lifeState() == LifeStateKind.DEAD;
			if (localDead) {
				// Clear any prior live knockdown ragdoll WITHOUT detaching the active death corpse head camera.
				HUMANOID_RAGDOLL_SOLVER.clearLivePlayer(client.player.getId());
			} else {
				int posture = det != null ? det.posture() : HumanoidRagdollSolver.POSTURE_NORMAL;
				float[] localImp = det != null ? det.knockdownImpulse() : null;
				syncPlayerRagdollFromEntity(client.player, posture, localImp);
			}
			if (localDead) {
				if (!(client.gui.screen() instanceof MedicalDeathOverlay)
					&& !(client.gui.screen() instanceof net.minecraft.client.gui.screens.PauseScreen)) {
					client.gui.setScreen(new MedicalDeathOverlay());
				}
			} else if (client.gui.screen() instanceof MedicalDeathOverlay) {
				client.gui.setScreen(null);
			}
		}
		int localId = client.player != null ? client.player.getId() : Integer.MIN_VALUE;
		for (PeerMedicalVisualSync peer : WORLD_STATE.peerMedicalVisuals().values()) {
			if (peer.entityId() == localId) {
				continue;
			}
			if (WORLD_STATE.isEntityDead(peer.entityId())) {
				HUMANOID_RAGDOLL_SOLVER.clearLivePlayer(peer.entityId());
				continue;
			}
			Entity ent = client.level.getEntity(peer.entityId());
			if (ent instanceof AbstractClientPlayer acp) {
				syncPlayerRagdollFromEntity(acp, peer.posture(), peer.knockdownImpulse());
			}
		}
	}

	private static void syncPlayerRagdollFromEntity(AbstractClientPlayer player, int posture, float[] serverImpulse) {
		Identifier skinTex = DefaultPlayerSkin.getDefaultTexture();
		boolean slim = false;
		PlayerSkin skin = player.getSkin();
		if (skin != null) {
			if (skin.body() != null && skin.body().texturePath() != null) {
				skinTex = skin.body().texturePath();
			}
			slim = skin.model() == PlayerModelType.SLIM;
		}
		float[] imp;
		if (serverImpulse != null && serverImpulse.length == 3
			&& Float.isFinite(serverImpulse[0]) && Float.isFinite(serverImpulse[1]) && Float.isFinite(serverImpulse[2])
			&& (serverImpulse[0] * serverImpulse[0] + serverImpulse[1] * serverImpulse[1] + serverImpulse[2] * serverImpulse[2]) > 1e-4f) {
			imp = serverImpulse;
		} else {
			Vec3 vel = player.getDeltaMovement();
			imp = new float[] {(float) vel.x * 10.0f, Math.max(0.8f, (float) vel.y * 8.0f), (float) vel.z * 10.0f};
		}
		HUMANOID_RAGDOLL_SOLVER.syncLivePlayerPosture(
			player.getId(),
			player.getX(), player.getY(), player.getZ(),
			(float) Math.toRadians(player.getYRot()),
			posture,
			imp,
			skinTex,
			slim
		);
	}

	private static void registerCreativeTabs() {
		registerCreativeTab(
			"equipment",
			() -> EquipmentAssetRegistry.createEquipmentItemStack(EquipmentAssetRegistry.ID_TACTICAL_RADIO),
			output -> {
				for (String id : EquipmentAssetRegistry.CREATIVE_EQUIPMENT_ITEM_IDS) {
					output.accept(EquipmentAssetRegistry.createEquipmentItemStack(id));
				}
			}
		);
		registerCreativeTab(
			"weapons",
			() -> WeaponAssetRegistry.createWeaponItemStack(WeaponAssetRegistry.ID_AK12_2023),
			output -> {
				for (String weaponId : WeaponAssetRegistry.CREATIVE_WEAPON_IDS) {
					output.accept(WeaponAssetRegistry.createWeaponItemStack(weaponId));
				}
				for (String magId : WeaponAssetRegistry.CREATIVE_MAGAZINE_IDS) {
					output.accept(WeaponAssetRegistry.createMagazineItemStack(magId));
				}
				for (int ammoId : WeaponAssetRegistry.CREATIVE_AMMO_IDS) {
					output.accept(WeaponAssetRegistry.createAmmoBoxItemStack(ammoId));
				}
				for (String attachId : WeaponAssetRegistry.CREATIVE_ATTACHMENT_IDS) {
					output.accept(WeaponAssetRegistry.createAttachmentItemStack(attachId));
				}
			}
		);
		registerCreativeTab(
			"medical",
			() -> MedicalAssetRegistry.createMedicalOrProvisionItemStack(MedicalAssetRegistry.ID_IFAK_MEDKIT),
			output -> {
				for (String id : MedicalAssetRegistry.CREATIVE_MEDICAL_ITEM_IDS) {
					output.accept(MedicalAssetRegistry.createMedicalOrProvisionItemStack(id));
				}
			}
		);
	}

	private static void registerCreativeTab(
		String tabName,
		java.util.function.Supplier<net.minecraft.world.item.ItemStack> iconSupplier,
		java.util.function.Consumer<CreativeModeTab.Output> populator
	) {
		Identifier tabId = Identifier.fromNamespaceAndPath(MOD_ID, tabName);
		if (BuiltInRegistries.CREATIVE_MODE_TAB.containsKey(tabId)) {
			return;
		}
		CreativeModeTab tab = FabricCreativeModeTab.builder()
			.title(Component.translatable("itemGroup." + MOD_ID + "." + tabName))
			.icon(iconSupplier)
			.displayItems((params, output) -> populator.accept(output))
			.build();
		Registry.register(BuiltInRegistries.CREATIVE_MODE_TAB, tabId, tab);
	}

	private static void onServerMessageRadio(ServerMessage msg) {
		RADIO_CLIENT_STATE.onServerMessage(msg);
		switch (msg) {
			case ArmorImpactEvent ev -> {
				if (ev.targetEntityId() == WORLD_STATE.localPlayerEntityId() && ev.outcome() == 0) {
					lastLocalArmorStopMs = System.currentTimeMillis();
				}
			}
			case RadioUdpSession session -> {
				InetAddress serverAddr = resolveServerAddress(Minecraft.getInstance());
				RADIO_UDP_CLIENT.configureSession(serverAddr, session.udpPort(), session.sessionToken());
			}
			case MedicalState med -> {
				if (med.entityId() == WORLD_STATE.localPlayerEntityId() && med.lifeState() != LifeStateKind.ALIVE) {
					MICROPHONE_CAPTURE.setTransmitting(false);
					RADIO_CLIENT_STATE.setLocalPttHeld(false);
					if (med.lifeState() == LifeStateKind.DEAD) {
						RADIO_UDP_CLIENT.disconnect();
					}
				}
			}
			case MedicalDetailedState det -> {
				if (det.entityId() == WORLD_STATE.localPlayerEntityId()) {
					float newHp = MedicalClientState.totalHp(det.zones());
					int newWoundCount = 0;
					for (var z : det.zones()) {
						newWoundCount += z.wounds().size();
					}
					if (det.lifeState() == LifeStateKind.DEAD) {
						lastTrackedLocalHp = -1.0f;
						lastTrackedLocalWoundCount = 0;
						lastLocalArmorStopMs = 0L;
					} else {
						if (lastTrackedLocalHp > 0.0f) {
							float drop = lastTrackedLocalHp - newHp;
							if (drop >= 2.0f) {
								// Skip crimson blood capillary flash when blunt HP drop came from a stopped armor/helmet hit.
								boolean recentArmorStop = (System.currentTimeMillis() - lastLocalArmorStopMs) < 280L
									&& newWoundCount <= lastTrackedLocalWoundCount;
								if (!recentArmorStop) {
									float sev = Math.clamp(0.35f + drop / 65.0f, 0.35f, 1.0f);
									hitFlinchParity = -hitFlinchParity;
									MedicalShaderBridge.triggerHitFlash(sev);
									WeaponShaderBridge.addSuppressionPulse(sev * 0.45f);
									CAMERA_SHAKE.addTrauma(0.18f * sev);
									CAMERA_SHAKE.addFlinchKick(
										-1.75f * sev,
										hitFlinchParity * 1.45f * sev,
										hitFlinchParity * 3.25f * sev,
										0.32f
									);
								}
							}
						}
						lastTrackedLocalHp = newHp;
						lastTrackedLocalWoundCount = newWoundCount;
					}
					if (det.lifeState() != LifeStateKind.ALIVE) {
						MICROPHONE_CAPTURE.setTransmitting(false);
						RADIO_CLIENT_STATE.setLocalPttHeld(false);
						if (det.lifeState() == LifeStateKind.DEAD) {
							RADIO_UDP_CLIENT.disconnect();
						}
					}
				}
			}
			default -> {
			}
		}
	}

	private static void tickRadioAudioPipeline(Minecraft client) {
		boolean handheldOn = RADIO_CLIENT_STATE.handheldPower();
		boolean seatedCabOn = WORLD_STATE.localSeat()
			.flatMap(seat -> RADIO_CLIENT_STATE.vehicleRadio(seat.vehicleId()))
			.map(VehicleRadioVisual::powerOn)
			.orElse(false);
		boolean hasMicActivity = MICROPHONE_CAPTURE.isTransmitting() || MICROPHONE_CAPTURE.hasPendingFrames();
		boolean hasRadioStreams = RADIO_UDP_CLIENT.hasActiveStreams() || !RADIO_AUDIO_MIXER.isIdle();
		if (!handheldOn && !seatedCabOn && !hasMicActivity && !hasRadioStreams) {
			return;
		}
		boolean alive = client.player != null
			&& WORLD_STATE.localMedical(client.player.getId())
				.map(m -> m.lifeState() == LifeStateKind.ALIVE)
				.orElse(true)
			&& WORLD_STATE.localDetailedMedical()
				.map(d -> d.lifeState() == LifeStateKind.ALIVE)
				.orElse(true);
		boolean canTx = alive && RADIO_CLIENT_STATE.handheldPresent() && RADIO_CLIENT_STATE.handheldPower();
		if (!canTx && MICROPHONE_CAPTURE.isTransmitting()) {
			MICROPHONE_CAPTURE.setTransmitting(false);
		}
		int freqKhz = RADIO_CLIENT_STATE.handheldFreqKhz();
		Optional<MicrophoneCapture.CapturedVoiceFrame> cap;
		while ((cap = MICROPHONE_CAPTURE.pollEncodedFrame()).isPresent()) {
			MicrophoneCapture.CapturedVoiceFrame f = cap.get();
			if (canTx || f.pttEndEdge()) {
				RADIO_UDP_CLIENT.sendVoiceFrame(freqKhz, f.pttStartEdge(), f.pttEndEdge(), f.pcm640());
			}
		}
		float headsetDuck = AUDIO_ENGINE.concussionAudioMixer().worldDuckGain();
		float worldDuck = AUDIO_ENGINE.effectiveWorldDuckGain();
		RADIO_AUDIO_MIXER.tick(
			client, RADIO_CLIENT_STATE, WORLD_STATE, ASSET_REGISTRY, RADIO_UDP_CLIENT, headsetDuck, worldDuck
		);
	}

	private static InetAddress resolveServerAddress(Minecraft mc) {
		try {
			if (mc != null && mc.getConnection() != null && mc.getConnection().getConnection() != null) {
				SocketAddress addr = mc.getConnection().getConnection().getRemoteAddress();
				if (addr instanceof InetSocketAddress isa) {
					return isa.getAddress() != null ? isa.getAddress() : InetAddress.getByName(isa.getHostString());
				}
			}
			if (mc != null && mc.getConnection() != null && mc.getConnection().getServerData() != null) {
				ServerAddress sa = ServerAddress.parseString(mc.getConnection().getServerData().ip);
				return InetAddress.getByName(sa.getHost());
			}
		} catch (Exception ignored) {
		}
		return InetAddress.getLoopbackAddress();
	}

	private static double[] resolveListenerPos(Minecraft mc) {
		Optional<SeatBinding> seatOpt = WORLD_STATE.localSeat();
		if (seatOpt.isPresent()) {
			VehicleClientEntity veh = WORLD_STATE.vehicle(seatOpt.get().vehicleId()).orElse(null);
			if (veh != null) {
				return veh.currState().pos();
			}
		}
		if (mc != null && mc.player != null) {
			Vec3 eye = mc.player.getEyePosition();
			return new double[] {eye.x, eye.y, eye.z};
		}
		return null;
	}

	private static float resolveListenerYawDeg(Minecraft mc) {
		if (UavCameraState.shared().isActive() && mc != null && mc.player != null) {
			return mc.player.getYRot();
		}
		if (mc != null && mc.gameRenderer != null && mc.gameRenderer.mainCamera() != null
			&& mc.gameRenderer.mainCamera().isInitialized()) {
			return mc.gameRenderer.mainCamera().yRot();
		}
		if (mc != null && mc.player != null) {
			return mc.player.getYRot();
		}
		return 0.0f;
	}

	private static void onServerMessageCameraShake(ServerMessage msg) {
		Optional<SeatBinding> seatOpt = WORLD_STATE.localSeat();
		int localVehicleId = seatOpt.map(SeatBinding::vehicleId).orElse(Integer.MIN_VALUE);
		double[] localPos = resolveListenerPos(Minecraft.getInstance());

		switch (msg) {
			case BlastWaveEvent blast -> {
				if (localPos != null) {
					BlastWaveScheduler.shared().enqueue(blast, localPos[0], localPos[1], localPos[2]);
				}
			}
			case ProjectileSpawn shot -> {
				if (shot.ownerVehicleId() == localVehicleId) {
					CAMERA_SHAKE.onOwnCannonFire(shot.caliberMm(), OPTICS_STATE.firstPersonOptics());
				} else if (shot.caliberMm() >= 20.0f && shot.caliberMm() < 100.0f
					&& !MuzzleBlastPool.isRocketShot(shot) && localPos != null) {
					// Cannons >= 100 mm and MLRS rockets emit physical BlastWaveEvent; only mid-caliber autocannons fall back here.
					CAMERA_SHAKE.onNearbyExplosion(distance3d(localPos, shot.origin()), 0.28f);
				}
			}
			case ProjectileImpact impact -> {
				if (impact.hitVehicleId().isPresent() && impact.hitVehicleId().get() == localVehicleId) {
					CAMERA_SHAKE.onOwnVehicleHit(impact.kind());
				}
			}
			case TurretDetach detach -> {
				// Only trigger own-vehicle blast shake on initial turret toss; nearby listeners receive BlastWaveEvent.
				if (DETACHED_TURRET_SHAKE_SEEN.add(detach.vehicleId()) && detach.vehicleId() == localVehicleId) {
					CAMERA_SHAKE.onOwnVehicleHit(ImpactKind.TURRET_TOSS);
				}
			}
			case com.sector0.client.protocol.Sector0Messages.VehicleDespawn despawn ->
				DETACHED_TURRET_SHAKE_SEEN.remove(despawn.vehicleId());
			case VehicleCue cue -> {
				if (localPos != null) {
					switch (cue.kind()) {
						case BARREL_BLOCK_THUD -> {
							if (cue.vehicleId() == localVehicleId) {
								CAMERA_SHAKE.onHardBump(2.4f + cue.intensity() * 1.2f);
							}
						}
						case ERA_DETONATE -> {
							float eraScale = ConcussionController.isLocalPlayerEnclosed(WORLD_STATE, ASSET_REGISTRY)
								? 0.25f : 1.0f;
							CAMERA_SHAKE.onNearbyExplosion(distance3d(localPos, cue.pos()), 0.55f * eraScale);
						}
						case CONCUSSION_NON_PEN -> {
							if (cue.vehicleId() == localVehicleId) {
								CAMERA_SHAKE.onHardBump(3.2f + cue.intensity() * 1.4f);
							}
						}
						default -> {
						}
					}
				}
			}
			case VehicleState st -> {
				if ((st.flags() & com.sector0.client.protocol.Sector0Flags.FLAG_TURRET_DETACHED) == 0) {
					DETACHED_TURRET_SHAKE_SEEN.remove(st.vehicleId());
				}
				if (st.vehicleId() == localVehicleId) {
					float vx = st.vel()[0];
					float vy = st.vel()[1];
					float vz = st.vel()[2];
					if (lastTrackedBumpVehicleId == localVehicleId) {
						float dvX = vx - lastTrackedVelX;
						float dvY = vy - lastTrackedVelY;
						float dvZ = vz - lastTrackedVelZ;
						if (dvY > 2.2f) {
							CAMERA_SHAKE.onHardBump(dvY);
						}
						// Project horizontal acceleration onto chassis forward (-sin, -cos) and right (cos, -sin).
						float ax = dvX / 0.05f;
						float az = dvZ / 0.05f;
						float sinY = (float) Math.sin(st.yawRad());
						float cosY = (float) Math.cos(st.yawRad());
						float accelFwd = ax * (-sinY) + az * (-cosY);
						float accelRight = ax * cosY + az * (-sinY);
						if (Math.hypot(ax, az) < 40.0) {
							CAMERA_SHAKE.updateVehicleMotion(
								accelFwd, accelRight, vy, dvY, OPTICS_STATE.firstPersonOptics()
							);
						}
					}
					lastTrackedBumpVehicleId = localVehicleId;
					lastTrackedVelX = vx;
					lastTrackedVelY = vy;
					lastTrackedVelZ = vz;
				} else if (localVehicleId == Integer.MIN_VALUE && lastTrackedBumpVehicleId != Integer.MIN_VALUE) {
					lastTrackedBumpVehicleId = Integer.MIN_VALUE;
					CAMERA_SHAKE.clearMotionInertia();
				}
			}
			default -> {
			}
		}
	}

	private static double distance3d(double[] a, double[] b) {
		double dx = a[0] - b[0];
		double dy = a[1] - b[1];
		double dz = a[2] - b[2];
		return Math.sqrt(dx * dx + dy * dy + dz * dz);
	}
}
