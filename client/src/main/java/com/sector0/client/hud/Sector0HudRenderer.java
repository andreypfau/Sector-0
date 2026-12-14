package com.sector0.client.hud;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.hud.HudIconAtlas.ActionIcon;
import com.sector0.client.hud.HudIconAtlas.MiniIcon;
import com.sector0.client.hud.VehicleXRay3DMeshBuilder.DamageVisualTier;
import com.sector0.client.hud.VehicleXRay3DMeshBuilder.InternalBox;
import com.sector0.client.hud.VehicleXRay3DMeshBuilder.ModelBounds;
import com.sector0.client.hud.VehicleXRay3DMeshBuilder.ModuleVisualState;
import com.sector0.client.hud.VehicleXRayPipRenderer.HitcamBallistics;
import com.sector0.client.hud.VehicleXRayPipRenderer.OwnTankHologramState;
import com.sector0.client.hud.VehicleXRayPipRenderer.SceneData;
import com.sector0.client.hud.VehicleXRayPipRenderer.XRayHitcamState;
import com.sector0.client.hud.XRayProjection.DamagedCrewEntry;
import com.sector0.client.hud.XRayProjection.DamagedModuleIcon;
import com.sector0.client.hud.XRayProjection.HitcamDamageSummary;
import com.sector0.client.hud.XRayProjection.VerdictKind;
import com.sector0.client.input.BallisticReticleMath;
import com.sector0.client.input.OpticsState;
import com.sector0.client.input.Sector0Keybinds;
import com.sector0.client.input.Sector0Keybinds.AimedMedicalTarget;
import com.sector0.client.input.VehicleCollisionHelper;
import com.sector0.client.input.VehicleInputController;
import com.sector0.client.input.VehicleInputController.CalloutAction;
import com.sector0.client.input.VehicleInputController.InteractionCallout;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.MedicalHintProfile;
import com.sector0.client.medical.ui.BlisterPackScreen;
import com.sector0.client.medical.ui.MedicalCalloutRenderer;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.BodyViewPose;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.MedicalPipState;
import com.sector0.client.medical.ui.MedicalInspectionScreen;
import com.sector0.client.medical.ui.SyringeDoseScreen;
import net.minecraft.world.entity.player.PlayerModelType;
import com.sector0.client.protocol.Sector0Messages.DetailedZoneEntry;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.WoundWireEntry;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleRigSolver;
import com.sector0.client.model.VehicleRigSolver.RigPose;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.CabExclusionZoneDef;
import com.sector0.client.model.VehicleSpec.DeployKind;
import com.sector0.client.model.VehicleSpec.IndirectFireSpec;
import com.sector0.client.model.VehicleSpec.MlrsFireMode;
import com.sector0.client.model.VehicleSpec.ModuleDef;
import com.sector0.client.model.VehicleSpec.ModuleKind;
import com.sector0.client.model.VehicleSpec.NationId;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpec.PropellantChargeDef;
import com.sector0.client.model.VehicleSpec.ReticleStyle;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.model.VehicleSpec.SeatRole;
import com.sector0.client.model.VehicleSpec.ShellDef;
import com.sector0.client.model.VehicleSpec.ShellKind;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WeaponRole;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.ModuleDamageDelta;
import com.sector0.client.protocol.Sector0Messages.ModuleStatusEntry;
import com.sector0.client.protocol.Sector0Messages.RadioSpectrumSnapshot;
import com.sector0.client.protocol.Sector0Messages.SpotFeedback;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.protocol.Sector0Messages.XRayHit;
import com.sector0.client.protocol.Sector0Messages.ZoneHealthEntry;
import com.sector0.client.qa.QaBridgeServer;
import com.sector0.client.qa.QaTelemetryCollector.HudRect;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.radio.RadioInteractionResolver.VehicleMountHit;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.ActiveSmokeCloud;
import com.sector0.client.state.ClientWorldState.ActiveXRayHit;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.ClientWorldState.UavClientEntity;
import com.sector0.client.state.ClientWorldState.UavLauncherClientState;
import com.sector0.client.state.VehicleClientEntity;
import com.sector0.client.uav.UavAssetRegistry;
import com.sector0.client.uav.UavCameraState;
import com.sector0.client.uav.UavHudOverlay;
import com.sector0.client.uav.UavLauncherControlScreen;
import com.sector0.client.uav.UavLookTargetResolver;
import com.sector0.client.uav.UavLookTargetResolver.AimedLauncherTarget;
import com.sector0.client.uav.UavLookTargetResolver.AimedUavTarget;
import com.sector0.client.uav.UavWorkbenchScreen;
import com.sector0.client.vfx.OpticPostEffectController;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.EnumMap;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import net.fabricmc.fabric.api.client.rendering.v1.hud.HudElementRegistry;
import net.fabricmc.fabric.api.client.rendering.v1.hud.VanillaHudElements;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.joml.Vector3fc;

/**
 * Minimalist frameless War Thunder tactical vehicle HUD:
 * slim top compass ribbon, non-overlapping optics header, 3D-projected rotating tank damage hologram,
 * War Thunder segmented aiming circle + barrel-occluded gun circle with radial reload arc,
 * bottom-center ammo & consumables strip, on-foot boarding prompt, animated X-ray hitcam, and medical HUD.
 */
public final class Sector0HudRenderer {
	public static final int OUTER_RETICLE_RADIUS_PX = 20;
	public static final int INNER_RETICLE_RADIUS_PX = 9;
	public static final int RELOAD_ARC_RADIUS_PX = 11;

	private static final int PILL_BG = 0x700A0F14;
	private static final int PILL_ACTIVE_BG = 0x94121C24;
	private static final int HAIRLINE_MUTED = 0x668CA4B4;
	private static final int SHADOW_STROKE = 0xAA060A0D;
	private static final int TEXT_BRIGHT = 0xFFEBF2F7;
	private static final int TEXT_MUTED = 0xFF98A8B4;
	private static final int TEXT_DIM = 0xFF66747E;
	private static final int COLOR_READY = 0xFF4BE365;
	private static final int COLOR_WARN = 0xFFF2BE38;
	private static final int COLOR_ORANGE = 0xFFEE8428;
	private static final int COLOR_ALERT = 0xFFE84242;
	private static final int COLOR_CYAN = 0xFF56DCF2;
	private static final int[] RANGE_LADDER_METERS = {400, 800, 1200, 1600, 2000};
	private static final float[][] SEGMENTED_CIRCLE_ARCS = {
		{20.0f, 70.0f},
		{110.0f, 160.0f},
		{200.0f, 250.0f},
		{290.0f, 340.0f}
	};

	private static final float SPOT_FEEDBACK_WINDOW_S = 2.0f;
	private static final float MLRS_BLOOM_MIN = 1.0f;
	private static final float MLRS_BLOOM_MAX = 3.5f;
	private static final float MLRS_CONVERGE_MIN_R_PX = 14.0f;
	private static final float MLRS_CONVERGE_MAX_R_PX = 48.0f;
	private static float lastObservedReload = 1.0f;
	private static long readyPulseUntilMs;
	private static int mlrsBloomVehicleId = Integer.MIN_VALUE;
	private static float mlrsDirectBloom = MLRS_BLOOM_MIN;
	private static float mlrsLastYawRad;
	private static float mlrsLastPitchRad;
	private static int mlrsLastAmmo = -1;
	private static long mlrsLastFrameNs;
	private static OwnHologramCacheKey lastOwnHologramKey;
	private static SceneData lastOwnHologramScene;
	private static final CalloutAnchorLatch CALLOUT_ANCHOR_LATCH = new CalloutAnchorLatch();

	/**
	 * Latches a callout bubble's 3D anchor to the exact spot where the player first looked at the target
	 * (in vehicle hull-local coordinates when on a vehicle, or world coordinates on ground) so the bubble
	 * never chases the crosshair/camera until the player looks away onto air and back again.
	 */
	static final class CalloutAnchorLatch {
		private String activeKey;
		private double[] latchedWorld;
		private int latchedVehicleId = -1;
		private float[] latchedHullLocal;
		private boolean touchedThisFrame;

		void beginFrame() {
			touchedThisFrame = false;
		}

		void endFrame() {
			if (!touchedThisFrame) {
				clear();
			}
		}

		void clear() {
			activeKey = null;
			latchedWorld = null;
			latchedVehicleId = -1;
			latchedHullLocal = null;
		}

		double[] resolve(String key, double[] freshWorld, int vehicleId, InterpolatedVehiclePose vehiclePose) {
			touchedThisFrame = true;
			if (key == null) {
				return freshWorld;
			}
			if (!key.equals(activeKey) || (latchedWorld == null && latchedHullLocal == null)) {
				activeKey = key;
				latchedVehicleId = -1;
				latchedHullLocal = null;
				latchedWorld = null;
				if (freshWorld != null && freshWorld.length == 3
					&& Double.isFinite(freshWorld[0]) && Double.isFinite(freshWorld[1]) && Double.isFinite(freshWorld[2])) {
					if (vehicleId >= 0 && vehiclePose != null) {
						Vector3f rel = new Vector3f(
							(float) (freshWorld[0] - vehiclePose.x()),
							(float) (freshWorld[1] - vehiclePose.y()),
							(float) (freshWorld[2] - vehiclePose.z())
						);
						new Quaternionf(vehiclePose.chassisRot()).conjugate().transform(rel);
						latchedVehicleId = vehicleId;
						latchedHullLocal = new float[] {rel.x, rel.y, rel.z};
					} else {
						latchedWorld = freshWorld.clone();
					}
				}
			}
			if (latchedHullLocal != null && vehiclePose != null && vehicleId == latchedVehicleId) {
				Vector3f wOff = vehiclePose.chassisRot().transform(
					new Vector3f(latchedHullLocal[0], latchedHullLocal[1], latchedHullLocal[2])
				);
				return new double[] {
					vehiclePose.x() + wOff.x,
					vehiclePose.y() + wOff.y,
					vehiclePose.z() + wOff.z
				};
			}
			return latchedWorld != null ? latchedWorld : freshWorld;
		}
	}

	private record OwnHologramCacheKey(
		String specId,
		int viewYawBucket,
		int turretYawBucket,
		int turretPitchBucket,
		int rcwsYawBucket,
		int rcwsPitchBucket,
		int deployBucket,
		int podReloadBucket,
		int steerBucket,
		int doorBucket,
		int leftTrackBucket,
		int rightTrackBucket,
		int[] leftWheelBuckets,
		int[] rightWheelBuckets,
		int bustleAmmo,
		int hullAmmo,
		boolean turretDetached,
		DamageVisualTier leftTrackTier,
		DamageVisualTier rightTrackTier,
		Map<String, ModuleVisualState> visualStates
	) {
		@Override
		public boolean equals(Object o) {
			if (this == o) return true;
			if (!(o instanceof OwnHologramCacheKey other)) return false;
			return viewYawBucket == other.viewYawBucket
				&& turretYawBucket == other.turretYawBucket
				&& turretPitchBucket == other.turretPitchBucket
				&& rcwsYawBucket == other.rcwsYawBucket
				&& rcwsPitchBucket == other.rcwsPitchBucket
				&& deployBucket == other.deployBucket
				&& podReloadBucket == other.podReloadBucket
				&& steerBucket == other.steerBucket
				&& doorBucket == other.doorBucket
				&& leftTrackBucket == other.leftTrackBucket
				&& rightTrackBucket == other.rightTrackBucket
				&& bustleAmmo == other.bustleAmmo
				&& hullAmmo == other.hullAmmo
				&& turretDetached == other.turretDetached
				&& Objects.equals(specId, other.specId)
				&& leftTrackTier == other.leftTrackTier
				&& rightTrackTier == other.rightTrackTier
				&& Arrays.equals(leftWheelBuckets, other.leftWheelBuckets)
				&& Arrays.equals(rightWheelBuckets, other.rightWheelBuckets)
				&& Objects.equals(visualStates, other.visualStates);
		}

		@Override
		public int hashCode() {
			int h = Objects.hash(
				specId, viewYawBucket, turretYawBucket, turretPitchBucket,
				rcwsYawBucket, rcwsPitchBucket, deployBucket, podReloadBucket,
				steerBucket, doorBucket, leftTrackBucket, rightTrackBucket,
				bustleAmmo, hullAmmo, turretDetached, leftTrackTier, rightTrackTier, visualStates
			);
			h = 31 * h + Arrays.hashCode(leftWheelBuckets);
			h = 31 * h + Arrays.hashCode(rightWheelBuckets);
			return h;
		}
	}

	public record QuadrantHudInfo(
		float azimuthDeg,
		int azimuthMils,
		float elevationDeg,
		String modeTag,
		String deployLabel,
		float deployProgress,
		boolean showDeployBar,
		String podReloadLabel,
		float podReloadProgress,
		boolean showPodReloadBar,
		List<String> warningChips,
		String primaryWarning,
		boolean showMapHint
	) {
		public QuadrantHudInfo {
			warningChips = warningChips == null ? List.of() : List.copyOf(warningChips);
			modeTag = modeTag == null ? "" : modeTag;
			deployLabel = deployLabel == null ? "" : deployLabel;
			podReloadLabel = podReloadLabel == null ? "" : podReloadLabel;
			primaryWarning = primaryWarning == null ? "" : primaryWarning;
		}
	}

	public record SpotHudState(
		boolean visible,
		String text,
		int colorArgb,
		float cooldownRatio
	) {
	}

	public record HudLayout(
		HudRect compass,
		HudRect opticsHeader,
		HudRect hologram,
		HudRect telemetry,
		HudRect weaponBar,
		HudRect reticle,
		HudRect xray,
		HudRect medical,
		HudRect enterPrompt,
		HudRect quadrant,
		HudRect spotPill
	) {
		public HudLayout(
			HudRect compass,
			HudRect opticsHeader,
			HudRect hologram,
			HudRect telemetry,
			HudRect weaponBar,
			HudRect reticle,
			HudRect xray,
			HudRect medical,
			HudRect enterPrompt
		) {
			this(compass, opticsHeader, hologram, telemetry, weaponBar, reticle, xray, medical, enterPrompt, null, null);
		}

		public List<HudRect> activeRects() {
			List<HudRect> out = new ArrayList<>(11);
			if (compass != null) out.add(compass);
			if (opticsHeader != null) out.add(opticsHeader);
			if (hologram != null) out.add(hologram);
			if (telemetry != null) out.add(telemetry);
			if (weaponBar != null) out.add(weaponBar);
			if (reticle != null) out.add(reticle);
			if (xray != null) out.add(xray);
			if (medical != null) out.add(medical);
			if (enterPrompt != null) out.add(enterPrompt);
			if (quadrant != null) out.add(quadrant);
			if (spotPill != null) out.add(spotPill);
			return List.copyOf(out);
		}
	}

	private static volatile boolean recordingHudHidden;

	public static boolean isRecordingHudHidden() {
		return recordingHudHidden;
	}

	public static boolean toggleRecordingHudHidden() {
		recordingHudHidden = !recordingHudHidden;
		return recordingHudHidden;
	}

	public static void setRecordingHudHidden(boolean hidden) {
		recordingHudHidden = hidden;
	}

	private Sector0HudRenderer() {
	}

	public static void register(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		OpticsState optics,
		VehicleInputController controller
	) {
		Objects.requireNonNull(worldState, "worldState");
		Objects.requireNonNull(assets, "assets");
		Objects.requireNonNull(optics, "optics");
		Objects.requireNonNull(controller, "controller");

		HudElementRegistry.attachElementBefore(
			VanillaHudElements.CHAT,
			Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "hud"),
			gfx -> render(gfx, worldState, assets, optics, controller)
		);
	}

	/**
	 * Pure-Java deterministic HUD layout solver guaranteeing zero overlap across all GUI scales
	 * ({@code 427x240}, {@code 480x270}, {@code 640x360}, {@code 960x540}, {@code 1280x720}, {@code 1920x1080}).
	 */
	public static HudLayout computeLayout(
		int screenW,
		int screenH,
		boolean seated,
		boolean firstPersonOptics,
		int opticsHeaderTextW,
		boolean xrayActive,
		boolean medicalActive,
		boolean enterPromptActive,
		int enterPromptTextW
	) {
		return computeLayout(
			screenW, screenH, seated, firstPersonOptics, opticsHeaderTextW,
			xrayActive, medicalActive, enterPromptActive, enterPromptTextW,
			false, false, 0
		);
	}

	/**
	 * Full HUD layout solver including Mode A indirect-fire quadrant strip and {@code [X] SPOT} pill.
	 */
	public static HudLayout computeLayout(
		int screenW,
		int screenH,
		boolean seated,
		boolean firstPersonOptics,
		int opticsHeaderTextW,
		boolean xrayActive,
		boolean medicalActive,
		boolean enterPromptActive,
		int enterPromptTextW,
		boolean quadrantActive,
		boolean spotPillActive,
		int spotPillTextW
	) {
		int cx = screenW / 2;
		int cy = screenH / 2;

		HudRect compass = null;
		HudRect opticsHeader = null;
		HudRect hologram = null;
		HudRect telemetry = null;
		HudRect weaponBar = null;
		HudRect reticle = null;
		HudRect xray = null;
		HudRect medical = null;
		HudRect enterPrompt = null;
		HudRect quadrant = null;
		HudRect spotPill = null;

		if (medicalActive) {
			medical = new HudRect("medical", 6, 6, 78, 76);
		}

		if (xrayActive) {
			int boxW = screenW < 480 ? 132 : (screenW < 540 ? 148 : 184);
			int boxH = screenH < 260 ? 64 : (screenH < 320 ? 74 : 94);
			int footerH = screenH < 260 ? 30 : 34;
			int totalH = 12 + boxH + footerH;
			int x0 = Math.max(8, screenW - boxW - 6);
			xray = new HudRect("xray", x0, 34, boxW, totalH);
		}

		if (seated) {
			int compW = Math.min(180, Math.max(110, screenW - 260));
			compass = new HudRect("compass", (screenW - compW) / 2, 4, compW, 23);

			if (firstPersonOptics) {
				int maxOptW = xray != null
					? Math.max(84, (xray.x() - cx - 8) * 2)
					: Math.max(84, screenW - 180);
				int optW = Math.clamp(opticsHeaderTextW + 12, 84, Math.min(204, maxOptW));
				opticsHeader = new HudRect("optics_header", cx - optW / 2, 34, optW, 11);
			}

			int telW = screenW < 520 ? 108 : 134;
			int telH = 20;
			telemetry = new HudRect("telemetry", 8, screenH - telH - 4, telW, telH);

			int holoSize = screenH < 280 ? 76 : (screenH < 340 ? 88 : 98);
			hologram = new HudRect("hologram", 8, telemetry.y() - 4 - holoSize, holoSize, holoSize);

			int barH = screenH < 280 ? 28 : 34;
			int telRight = telemetry.x() + telemetry.w();
			int barW = Math.min(340, Math.max(190, screenW - telRight - 14));
			int barX = Math.max((screenW - barW) / 2, telRight + 6);
			barX = Math.min(barX, Math.max(telRight + 6, screenW - barW - 4));
			weaponBar = new HudRect("weapon_bar", barX, screenH - barH - 4, barW, barH);

			int retR = OUTER_RETICLE_RADIUS_PX + 1;
			reticle = new HudRect("reticle", cx - retR, cy - retR, retR * 2, retR * 2);

			if (quadrantActive) {
				int quadH = 24;
				int minTop = reticle.y() + reticle.h() + 4;
				int quadY = Math.max(minTop, weaponBar.y() - quadH - 4);
				int leftMin = Math.max(weaponBar.x(), hologram.x() + hologram.w() + 6);
				int availW = Math.max(120, screenW - leftMin - 6);
				int quadW = Math.min(276, Math.min(availW, Math.max(180, weaponBar.w())));
				int quadX = Math.max(leftMin, Math.min(weaponBar.x() + (weaponBar.w() - quadW) / 2, screenW - quadW - 4));
				if (quadX + quadW <= screenW && quadY + quadH <= weaponBar.y() - 2) {
					quadrant = new HudRect("quadrant", quadX, quadY, quadW, quadH);
				}
			}
		} else if (enterPromptActive) {
			int pW = Math.min(Math.max(96, screenW - 24), Math.max(96, enterPromptTextW + 16));
			int pH = 15;
			int minYBelowXray = (xray != null && screenH < 300) ? xray.y() + xray.h() + 5 : 0;
			int pY = Math.max(cy + 22, minYBelowXray);
			enterPrompt = new HudRect("enter_prompt", cx - pW / 2, pY, pW, pH);
		}

		if (spotPillActive) {
			int pillH = 13;
			int pillY = 6;
			int minLeft = compass != null
				? compass.x() + compass.w() + 6
				: (medical != null ? medical.x() + medical.w() + 6 : 6);
			int maxW = Math.max(56, screenW - minLeft - 6);
			int pillW = Math.clamp(spotPillTextW + 10, 56, Math.min(128, maxW));
			int pillX = screenW - pillW - 6;
			if (pillX >= minLeft) {
				spotPill = new HudRect("spot_pill", pillX, pillY, pillW, pillH);
			}
		}

		return new HudLayout(
			compass, opticsHeader, hologram, telemetry, weaponBar, reticle,
			xray, medical, enterPrompt, quadrant, spotPill
		);
	}

	/**
	 * Samples deduplicated integer pixels along a circular arc from {@code startDeg} to {@code endDeg}
	 * (0 deg = +X right, 90 deg = +Y down, -90 deg = 12 o'clock top).
	 */
	public static List<int[]> sampleArcPixels(int cx, int cy, float radius, float startDeg, float endDeg) {
		if (!Float.isFinite(radius) || radius <= 0.5f || !Float.isFinite(startDeg) || !Float.isFinite(endDeg)) {
			return List.of();
		}
		float sweep = endDeg - startDeg;
		if (Math.abs(sweep) < 1e-4f) {
			return List.of();
		}
		int steps = Math.max(8, (int) Math.ceil(Math.abs(Math.toRadians(sweep)) * radius * 2.2));
		List<int[]> pts = new ArrayList<>(steps + 1);
		int prevX = Integer.MIN_VALUE;
		int prevY = Integer.MIN_VALUE;
		for (int i = 0; i <= steps; i++) {
			double rad = Math.toRadians(startDeg + sweep * ((double) i / steps));
			int px = cx + (int) Math.round(Math.cos(rad) * radius);
			int py = cy + (int) Math.round(Math.sin(rad) * radius);
			if (px != prevX || py != prevY) {
				pts.add(new int[] {px, py});
				prevX = px;
				prevY = py;
			}
		}
		return pts;
	}

	/**
	 * Samples pixels for the 4-arc War Thunder segmented/broken aiming circle with cardinal gaps.
	 */
	public static List<int[]> sampleSegmentedCirclePixels(int cx, int cy, float radius) {
		List<int[]> out = new ArrayList<>();
		for (float[] span : SEGMENTED_CIRCLE_ARCS) {
			out.addAll(sampleArcPixels(cx, cy, radius, span[0], span[1]));
		}
		return out;
	}

	/**
	 * Samples pixels for a clockwise radial reload arc starting at 12 o'clock (-90 deg) for {@code progress in [0..1]}.
	 */
	public static List<int[]> sampleReloadArcPixels(int cx, int cy, float radius, float reloadProgress) {
		if (!Float.isFinite(reloadProgress)) {
			return List.of();
		}
		float p = Math.clamp(reloadProgress, 0.0f, 1.0f);
		if (p <= 1e-4f) {
			return List.of();
		}
		return sampleArcPixels(cx, cy, radius, -90.0f, -90.0f + 360.0f * p);
	}

	/**
	 * Computes aspect-independent circular scope aperture radius so 21:9 ultrawide monitors show a true circle.
	 */
	public static int computeOpticsCircleRadius(int screenW, int screenH) {
		return Math.max(16, Math.round(screenH * 0.485f));
	}

	/**
	 * Projects 1st-person gunner mouse-lead angles onto screen coordinates clamped inside the circular scope aperture.
	 */
	public static int[] projectGunnerLeadPixels(
		float leadYawDeg,
		float leadPitchDeg,
		float fovDeg,
		int screenW,
		int screenH
	) {
		int cx = screenW / 2;
		int cy = screenH / 2;
		float safeYaw = Float.isFinite(leadYawDeg) ? leadYawDeg : 0.0f;
		float safePitch = Float.isFinite(leadPitchDeg) ? leadPitchDeg : 0.0f;
		float safeFov = Float.isFinite(fovDeg) ? Math.clamp(fovDeg, 1.0f, 170.0f) : 70.0f;
		float aspect = (float) Math.max(1, screenW) / (float) Math.max(1, screenH);
		double tanHalfV = Math.max(1e-4, Math.tan(Math.toRadians(safeFov * 0.5)));
		double dx = (Math.tan(Math.toRadians(Math.clamp(safeYaw, -80.0f, 80.0f))) / (tanHalfV * aspect)) * (screenW * 0.5);
		double dy = (Math.tan(Math.toRadians(Math.clamp(safePitch, -80.0f, 80.0f))) / tanHalfV) * (screenH * 0.5);
		double maxR = Math.max(4.0, computeOpticsCircleRadius(screenW, screenH) - 10.0);
		double dist = Math.hypot(dx, dy);
		if (dist > maxR && dist > 1e-6) {
			double scale = maxR / dist;
			dx *= scale;
			dy *= scale;
		}
		return new int[] {cx + (int) Math.round(dx), cy + (int) Math.round(dy)};
	}

	/**
	 * Computes reload arc color: red (0%) -> orange (50%) -> amber (99%) -> ready green (100%).
	 */
	public static int reloadArcColor(float reloadProgress, boolean disabled, boolean crewSwapping) {
		if (disabled) {
			return COLOR_ALERT;
		}
		if (crewSwapping) {
			return COLOR_WARN;
		}
		float p = Float.isFinite(reloadProgress) ? Math.clamp(reloadProgress, 0.0f, 1.0f) : 0.0f;
		if (p >= 0.999f) {
			return COLOR_READY;
		}
		if (p < 0.5f) {
			return lerpColor(COLOR_ALERT, COLOR_ORANGE, p * 2.0f);
		}
		return lerpColor(COLOR_ORANGE, COLOR_WARN, (p - 0.5f) * 2.0f);
	}

	private static void render(
		GuiGraphicsExtractor gfx,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		OpticsState optics,
		VehicleInputController controller
	) {
		if (ArtilleryStrategicCamera.shared().isActive()) {
			return;
		}
		Minecraft client = Minecraft.getInstance();
		LocalPlayer player = client.player;
		if (player == null || client.level == null) {
			return;
		}
		int screenW = gfx.guiWidth();
		int screenH = gfx.guiHeight();
		if (screenW <= 0 || screenH <= 0) {
			return;
		}
		boolean qaActive = QaBridgeServer.isActive();
		if (qaActive) {
			QaBridgeServer.telemetry().beginHudFrame(screenW, screenH);
		}
		CALLOUT_ANCHOR_LATCH.beginFrame();

		Font font = client.font;
		SeatBinding seat = worldState.localSeat().orElse(null);
		VehicleClientEntity vehicle = seat != null ? worldState.vehicle(seat.vehicleId()).orElse(null) : null;
		boolean activeVehicleSeated = seat != null && vehicle != null && !vehicle.isKnockedOut();

		boolean uavCamActive = UavCameraState.shared().isActive();
		var activeScreen = client.gui.screen();
		boolean medicalScreenOpen = activeScreen instanceof MedicalInspectionScreen
			|| activeScreen instanceof BlisterPackScreen
			|| activeScreen instanceof SyringeDoseScreen
			|| activeScreen instanceof UavWorkbenchScreen
			|| activeScreen instanceof UavLauncherControlScreen;
		MedicalState med = worldState.localMedical(player.getId()).orElse(null);
		MedicalDetailedState detMed = worldState.localDetailedMedical().orElse(null);
		// Top-left X-Ray body hologram appears ONLY when any body part is damaged/wounded/dressed or downed,
		// and always hides while a medical inspection/dosage screen is open so it never overlaps the header.
		boolean medicalVisible = !uavCamActive && !medicalScreenOpen && (
			(detMed != null && hasAnyBodyInjury(detMed))
				|| (detMed == null && med != null && shouldShowMedical(med))
		);

		ActiveXRayHit activeXRay = worldState.activeXRay().orElse(null);
		boolean xrayVisible = activeXRay != null && !XRayProjection.isExpired(activeXRay.ageSeconds());

		boolean holdEwJammer = !activeVehicleSeated && !uavCamActive && Sector0Keybinds.isHoldingEwJammerOnFoot();
		boolean holdTacticalRadio = !activeVehicleSeated && !uavCamActive && !holdEwJammer && Sector0Keybinds.isHoldingTacticalRadioOnFoot();
		boolean aimingWorldJammer = !activeVehicleSeated && !uavCamActive && Sector0Keybinds.targetWorldJammerId() > 0;
		String enterPromptText = (activeVehicleSeated || uavCamActive || holdEwJammer || aimingWorldJammer)
			? null
			: controller.enterablePrompt(holdTacticalRadio).orElse(null);

		String opticsHeaderStr = "";
		VehicleAssets va = null;
		SeatDef seatDef = null;
		OpticDef activeOptic = null;
		WeaponDef activeWeapon = null;
		ShellDef activeShell = null;
		if (activeVehicleSeated) {
			try {
				va = assets.get(vehicle.specId());
			} catch (RuntimeException ex) {
				activeVehicleSeated = false;
			}
		}
		boolean showTopStatusPill = false;
		boolean showQuadrantStrip = false;
		if (activeVehicleSeated && va != null) {
			VehicleSpec spec = va.spec();
			showQuadrantStrip = spec.indirectFire() != null;
			seatDef = spec.findSeat(seat.seatId()).orElse(null);
			boolean isRcws = seatDef != null && seatDef.role() == SeatRole.RCWS_MG;
			activeWeapon = isRcws ? findWeaponByRole(spec, WeaponRole.RCWS_MG) : findPrimaryWeapon(spec);
			activeOptic = seatDef != null && seatDef.opticId() != null
				? spec.findOptic(seatDef.opticId()).orElse(null)
				: null;
			int chamberedOrSel = vehicle.currState().loadedAmmoSlot() >= 0
				? vehicle.currState().loadedAmmoSlot()
				: vehicle.currState().selectedAmmoSlot();
			activeShell = resolveActiveShell(spec, activeWeapon, chamberedOrSel);
			boolean hkActive = optics.isHunterKillerActive()
				|| (vehicle.currState().flags() & Sector0Flags.FLAG_HUNTER_KILLER) != 0;
			showTopStatusPill = optics.firstPersonOptics() || hkActive;
			if (showTopStatusPill) {
				opticsHeaderStr = buildOpticsHeaderText(optics, activeOptic, vehicle.currState());
			}
		}

		long nowMs = System.currentTimeMillis();
		SpotHudState spotState = buildSpotHudState(
			controller.latestSpotFeedback().orElse(null),
			controller.spotCooldownRemainingS(nowMs),
			controller.spotFeedbackAgeS(nowMs)
		);

		HudLayout layout = computeLayout(
			screenW,
			screenH,
			activeVehicleSeated,
			activeVehicleSeated && showTopStatusPill,
			opticsHeaderStr.isEmpty() ? 0 : font.width(opticsHeaderStr),
			xrayVisible,
			medicalVisible,
			enterPromptText != null,
			enterPromptText != null ? font.width(enterPromptText) : 0,
			showQuadrantStrip,
			spotState.visible(),
			spotState.visible() ? font.width(spotState.text()) : 0
		);

		if (recordingHudHidden) {
			if (medicalVisible && layout.medical() != null) {
				long nowNs = System.nanoTime();
				if (detMed != null) {
					boolean slim = player.getSkin() != null && player.getSkin().model() == PlayerModelType.SLIM;
					float bleedoutS = worldState.extrapolatedLocalDetailedBleedoutS(nowNs);
					renderDetailedMedicalHud(gfx, font, detMed, bleedoutS, slim, layout.medical(), screenW, screenH);
				} else if (med != null) {
					float bleedoutS = worldState.extrapolatedLocalMedicalBleedoutS(player.getId(), nowNs);
					renderMedicalHud(gfx, font, med, bleedoutS, layout.medical(), screenW, screenH);
				}
			}
			CALLOUT_ANCHOR_LATCH.endFrame();
			if (qaActive) {
				QaBridgeServer.telemetry().endHudFrame();
			}
			return;
		}

		if (activeVehicleSeated && va != null) {
			renderVehicleOverlay(
				gfx, client, font, worldState, assets, va, optics, controller, seatDef, activeOptic, activeWeapon, activeShell,
				vehicle, opticsHeaderStr, layout, screenW, screenH
			);
		} else if (uavCamActive) {
			UavHudOverlay.renderActiveUavHud(gfx, client, font, worldState, controller, screenW, screenH, nowMs);
		} else if (enterPromptText != null) {
			InteractionCallout callout = controller.enterableCallout(holdTacticalRadio).orElse(null);
			if (callout != null) {
				Camera cam = client.gameRenderer != null ? client.gameRenderer.mainCamera() : null;
				Matrix4f viewProj = (cam != null && cam.isInitialized())
					? cam.getViewRotationProjectionMatrix(new Matrix4f())
					: null;
				double[] freshAnchor = null;
				InterpolatedVehiclePose targetPose = null;
				int targetVehId = -1;
				VehicleClientEntity targetVeh = controller.lookTargetVehicle().orElse(null);
				if (targetVeh != null) {
					targetVehId = targetVeh.vehicleId();
					try {
						long frameNs = Sector0WorldRenderer.frameTimeNs();
						VehicleAssets targetAssets = assets.get(targetVeh.specId());
						targetPose = Sector0WorldRenderer.interpolatePoseNs(targetVeh, targetAssets, frameNs);
						Vec3 eye = player.getEyePosition();
						Vec3 look = player.getLookAngle();
						freshAnchor = VehicleCollisionHelper.computeLookHitPointWorld(
							eye.x, eye.y, eye.z, look.x, look.y, look.z,
							targetVeh, targetAssets, targetPose, callout.leftSide(), frameNs
						).orElse(null);
					} catch (RuntimeException ignored) {
					}
				}
				String latchKey = callout.cabDoor()
					? ("veh:" + targetVehId + ":door:" + (callout.leftSide() ? "L" : "R"))
					: ("veh:" + targetVehId + ":hull");
				double[] anchorWorld = CALLOUT_ANCHOR_LATCH.resolve(latchKey, freshAnchor, targetVehId, targetPose);
				renderVehicleCallout(
					gfx, font, cam, viewProj, anchorWorld,
					callout.vehicleName(), callout.partLabel(), callout.actions(),
					0x9956C8E8, "enter_prompt", screenW, screenH
				);
			} else if (layout.enterPrompt() != null) {
				renderEnterPrompt(gfx, font, enterPromptText, layout.enterPrompt());
			}
		}

		if (spotState.visible() && layout.spotPill() != null) {
			renderSpotPill(gfx, font, spotState, layout.spotPill());
		}
		if (xrayVisible && layout.xray() != null) {
			renderXRayHitcam(gfx, font, worldState, assets, activeXRay, layout.xray());
		}
		if (medicalVisible && layout.medical() != null) {
			long nowNs = System.nanoTime();
			if (detMed != null) {
				boolean slim = player.getSkin() != null && player.getSkin().model() == PlayerModelType.SLIM;
				float bleedoutS = worldState.extrapolatedLocalDetailedBleedoutS(nowNs);
				renderDetailedMedicalHud(gfx, font, detMed, bleedoutS, slim, layout.medical(), screenW, screenH);
			} else if (med != null) {
				float bleedoutS = worldState.extrapolatedLocalMedicalBleedoutS(player.getId(), nowNs);
				renderMedicalHud(gfx, font, med, bleedoutS, layout.medical(), screenW, screenH);
			}
		}
		if (!activeVehicleSeated && !uavCamActive && !medicalScreenOpen && detMed != null && !player.isSpectator()) {
			renderHotbarMedicalBars(gfx, font, detMed, screenW, screenH);
		}
		if (!uavCamActive) {
			renderEquipmentPromptsAndRadioBadge(
				gfx, client, font, worldState, assets, controller, layout, activeVehicleSeated, vehicle, optics,
				enterPromptText != null, nowMs, screenW, screenH
			);
		}
		CALLOUT_ANCHOR_LATCH.endFrame();
		if (qaActive) {
			QaBridgeServer.telemetry().endHudFrame();
		}
	}

	private static void renderEquipmentPromptsAndRadioBadge(
		GuiGraphicsExtractor gfx,
		Minecraft client,
		Font font,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		VehicleInputController controller,
		HudLayout layout,
		boolean activeVehicleSeated,
		VehicleClientEntity vehicle,
		OpticsState optics,
		boolean hasVehicleEnterPrompt,
		long nowMs,
		int screenW,
		int screenH
	) {
		Camera cam = client.gameRenderer != null ? client.gameRenderer.mainCamera() : null;
		Matrix4f viewProj = (cam != null && cam.isInitialized())
			? cam.getViewRotationProjectionMatrix(new Matrix4f())
			: null;
		String interactKey = (controller != null && controller.cabDoorsKeyLabel() != null && !controller.cabDoorsKeyLabel().isBlank())
			? controller.cabDoorsKeyLabel()
			: "F";

		// 1) World-anchored callout for cab radio panel when aiming at dashboard faceplate in 1P cab.
		if (activeVehicleSeated && vehicle != null && optics.isFirstPersonCab()
			&& Sector0Keybinds.isAimingCabRadio(vehicle.vehicleId())) {
			String vehName = vehicle.specId();
			double[] radioWorld = null;
			InterpolatedVehiclePose radioPose = null;
			try {
				VehicleAssets va = assets.get(vehicle.specId());
				vehName = va.spec().displayName();
				if (va.spec().cabRadio() != null) {
					radioPose = Sector0WorldRenderer.interpolatePoseNs(
						vehicle, va, Sector0WorldRenderer.frameTimeNs()
					);
					String bone = radioPose.hullBones().containsKey(va.spec().cabRadio().panelBone())
						? va.spec().cabRadio().panelBone()
						: va.spec().cabRadio().parentBone();
					radioWorld = radioPose.toWorldPoint(bone, va.spec().cabRadio().centerU(), 1.8f);
				}
			} catch (RuntimeException ignored) {
			}
			double[] latchedRadio = CALLOUT_ANCHOR_LATCH.resolve(
				"cab_radio:" + vehicle.vehicleId(), radioWorld, vehicle.vehicleId(), radioPose
			);
			renderVehicleCallout(
				gfx, font, cam, viewProj, latchedRadio,
				vehName, "Рация", List.of(new CalloutAction("ПКМ", "Открыть рацию")),
				COLOR_WARN, "cab_radio_prompt", screenW, screenH
			);
		} else if (!activeVehicleSeated && Sector0Keybinds.isHoldingEwJammerOnFoot()) {
			// 2) World-anchored callout when holding ew_jammer_dome aiming at vehicle or flat ground.
			VehicleMountHit mountHit = Sector0Keybinds.ewMountHit();
			double[] groundPos = Sector0Keybinds.ewGroundHitPos();
			EwJammerEntry aimedJammer = Sector0Keybinds.aimedWorldJammer();
			if (mountHit != null) {
				String vehName = "Техника";
				InterpolatedVehiclePose mountPose = null;
				VehicleClientEntity targetVeh = worldState.vehicle(mountHit.vehicleId()).orElse(null);
				if (targetVeh != null) {
					try {
						VehicleAssets tva = assets.get(targetVeh.specId());
						vehName = tva.spec().displayName();
						mountPose = Sector0WorldRenderer.interpolatePoseNs(
							targetVeh, tva, Sector0WorldRenderer.frameTimeNs()
						);
					} catch (RuntimeException ignored) {
						vehName = targetVeh.specId();
					}
				}
				double[] latchedMount = CALLOUT_ANCHOR_LATCH.resolve(
					"ew_mount:" + mountHit.vehicleId(), mountHit.worldPos(), mountHit.vehicleId(), mountPose
				);
				renderVehicleCallout(
					gfx, font, cam, viewProj, latchedMount,
					vehName, "Купол РЭБ", List.of(new CalloutAction(interactKey, "Установить на технику")),
					0xBB44FF78, "ew_mount_prompt", screenW, screenH
				);
			} else if (groundPos != null) {
				double[] latchedGround = CALLOUT_ANCHOR_LATCH.resolve("ew_ground", groundPos, -1, null);
				renderVehicleCallout(
					gfx, font, cam, viewProj, latchedGround,
					"Купол РЭБ", "На грунт", List.of(new CalloutAction(interactKey, "Установить на землю")),
					0xBB44FF78, "ew_ground_prompt", screenW, screenH
				);
			} else if (aimedJammer != null) {
				renderWorldEwJammerCallout(gfx, font, cam, viewProj, worldState, assets, aimedJammer, interactKey, screenW, screenH);
			}
		} else if (!activeVehicleSeated && Sector0Keybinds.aimedWorldJammer() != null) {
			// 3) World-anchored callout when aiming at a mounted or ground-deployed EW jammer (detach / configure).
			renderWorldEwJammerCallout(
				gfx, font, cam, viewProj, worldState, assets,
				Sector0Keybinds.aimedWorldJammer(), interactKey, screenW, screenH
			);
		} else if (!activeVehicleSeated && client.gui.screen() == null && !hasVehicleEnterPrompt
			&& Sector0Keybinds.aimedLauncher() != null) {
			// 4) Tank-style floating prompt cloud when looking directly at a friendly UAV launcher.
			renderUavLauncherCallout(
				gfx, font, cam, viewProj,
				Sector0Keybinds.aimedLauncher(),
				Sector0Keybinds.heldEquipmentItemId(),
				Sector0Keybinds.enterExitKeyLabel(),
				screenW, screenH
			);
		} else if (!activeVehicleSeated && client.gui.screen() == null && !hasVehicleEnterPrompt
			&& Sector0Keybinds.aimedRecoverableUav() != null) {
			// 5) Tank-style floating prompt cloud when looking directly at a grounded/recoverable friendly UAV.
			renderRecoverableUavCallout(
				gfx, font, cam, viewProj,
				Sector0Keybinds.aimedRecoverableUav(),
				Sector0Keybinds.enterExitKeyLabel(),
				Sector0Keybinds.uavConnectKeyLabel(),
				screenW, screenH
			);
		} else if (!activeVehicleSeated && Sector0Keybinds.aimedMedicalTarget() != null) {
			// 6) World-anchored [F] ally/NPC medical inspection callout.
			AimedMedicalTarget medTarget = Sector0Keybinds.aimedMedicalTarget();
			renderVehicleCallout(
				gfx, font, cam, viewProj, medTarget.worldAnchor(),
				medTarget.label(), "Медосмотр",
				List.of(new CalloutAction(interactKey, "Осмотреть / Оказать помощь")),
				MedicalCalloutRenderer.ACCENT_TACTICAL, "ally_med_prompt", screenW, screenH
			);
		}

		// Show only the local server-confirmed action above the hotbar.
		var medicalState = Sector0ClientMod.medicalClientState();
		boolean inWorld = client.gui.screen() == null;
		String banner = medicalState.activeBanner().orElse(null);
		if (inWorld && worldState.medicalHold().active()) {
			MedicalCalloutRenderer.renderHold(gfx, font, worldState.medicalHold(), screenH - 80);
		} else if (inWorld && banner != null) {
			gfx.centeredText(font, banner, screenW / 2, screenH - 71,
				medicalState.isBannerError() ? 0xFFFF9999 : 0xFFC6F8D6);
		} else if (inWorld && !activeVehicleSeated) {
			String heldMedId = Sector0Keybinds.heldMedicalItemForPickupHint();
			if (heldMedId != null && Sector0ClientMod.medicalHintProfile().shouldShowFirstPickupHint(heldMedId)) {
				long elapsed = nowMs - Sector0Keybinds.heldMedicalItemStartMs();
				if (elapsed >= 5500L) {
					Sector0ClientMod.medicalHintProfile().markFirstPickupSeen(heldMedId);
				} else {
					String hintLine = MedicalHintProfile.firstPickupHintRu(heldMedId);
					MedicalCalloutRenderer.renderAnchoredBubble(
						gfx, font, screenW / 2, screenH - 56,
						MedicalAssetRegistry.displayNameRu(heldMedId),
						List.of(hintLine),
						MedicalCalloutRenderer.ACCENT_TACTICAL,
						screenW, screenH
					);
				}
			}
		}

		// 3) Minimal bottom-right handheld radio status indicator when powered on.
		RadioClientState radioState = Sector0ClientMod.radioClientState();
		boolean radioBadgeVisible = radioState.handheldPresent() && radioState.handheldPower();
		if (radioBadgeVisible) {
			int freqKhz = radioState.handheldFreqKhz();
			String freqStr = (freqKhz % 100) == 0
				? String.format(Locale.ROOT, "%.1f", freqKhz / 1000.0)
				: String.format(Locale.ROOT, "%.2f", freqKhz / 1000.0);
			boolean tx = radioState.handheldTx();
			boolean rx = radioState.isHandheldReceiving(nowMs);
			RadioSpectrumSnapshot snap = radioState.spectrumSnapshot(RadioClientState.DEVICE_HANDHELD).orElse(null);
			boolean jammed = snap != null && snap.jammer01() >= 0.35f;
			int ledArgb = EquipmentWorldRenderer.tacticalRadioLedArgb(true, tx, rx, jammed, nowMs);

			HudRect badgeRect = computeHandheldRadioBadgeRect(layout, screenW, screenH, font.width(freqStr));
			int bx = badgeRect.x();
			int by = badgeRect.y();
			int badgeW = badgeRect.w();
			int badgeH = badgeRect.h();
			gfx.fill(bx, by, bx + badgeW, by + badgeH, PILL_BG);
			gfx.horizontalLine(bx, bx + badgeW - 1, by + badgeH - 1, ledArgb);
			drawRadioWaveIcon(gfx, bx + 2, by + 1, 16, ledArgb, tx || rx, jammed);
			gfx.text(font, freqStr, bx + 19, by + 5, TEXT_BRIGHT);
			gfx.fill(bx + badgeW - 7, by + 7, bx + badgeW - 3, by + 11, ledArgb);
		}

		// 4) On-foot infantry grenade pin/cooking & carried active EW jammer mini-HUD.
		if (!activeVehicleSeated) {
			UavHudOverlay.renderInfantryMiniHud(gfx, Minecraft.getInstance(), font, radioBadgeVisible, screenW, screenH, nowMs);
		}
	}

	static HudRect computeHandheldRadioBadgeRect(HudLayout layout, int screenW, int screenH, int freqTextW) {
		int badgeW = 28 + Math.max(0, freqTextW);
		int badgeH = 18;
		int bx = screenW - badgeW - 6;
		int by = screenH - badgeH - 4;
		HudRect wb = layout != null ? layout.weaponBar() : null;
		if (wb != null && wb.x() + wb.w() > bx - 4) {
			by = Math.max(40, wb.y() - badgeH - 4);
		}
		HudRect q = layout != null ? layout.quadrant() : null;
		if (q != null && q.x() + q.w() > bx - 4 && q.x() < bx + badgeW + 4) {
			by = Math.max(40, Math.min(by, q.y() - badgeH - 4));
		}
		HudRect xray = layout != null ? layout.xray() : null;
		if (xray != null
			&& xray.x() < bx + badgeW + 4
			&& xray.x() + xray.w() > bx - 4
			&& by < xray.y() + xray.h() + 4
			&& by + badgeH > xray.y() - 4) {
			int belowXray = xray.y() + xray.h() + 4;
			int ceiling = q != null ? q.y() - badgeH - 4 : (wb != null ? wb.y() - badgeH - 4 : screenH - badgeH - 4);
			if (belowXray <= ceiling) {
				by = belowXray;
			} else {
				bx = Math.max(6, xray.x() - badgeW - 4);
			}
		}
		return new HudRect("radio_badge", bx, by, badgeW, badgeH);
	}

	private static void drawRadioWaveIcon(
		GuiGraphicsExtractor gfx,
		int x,
		int y,
		int size,
		int accentArgb,
		boolean emitWaves,
		boolean jammed
	) {
		int scale = size >= 15 ? 1 : 0;
		int bodyCol = 0xFFD4DEE6;
		// Tiny handheld chassis + antenna silhouette on left half.
		int bx0 = x + 2;
		int bx1 = x + 6 + scale;
		int by0 = y + 6 + scale;
		int by1 = y + size - 2;
		gfx.fill(bx0, by0, bx1, by1, bodyCol);
		gfx.fill(bx0 + 1, by0 + 1, bx1 - 1, by0 + 4, 0xFF1A2820);
		gfx.fill(bx0 + 1, y + 1 + scale, bx0 + 2, by0, bodyCol);
		// Signal wave arcs / static bars on right half.
		int wx = bx1 + 2;
		int wy = by0 - 2;
		int waveCol = emitWaves ? accentArgb : withAlpha(accentArgb, 0.55f);
		if (jammed) {
			gfx.fill(wx, wy, wx + 2, wy + 5, accentArgb);
			gfx.fill(wx + 3, wy + 1, wx + 5, wy + 6, accentArgb);
		} else {
			gfx.verticalLine(wx, wy + 1, wy + 4, waveCol);
			gfx.verticalLine(wx + 2, wy, wy + 5, emitWaves ? waveCol : withAlpha(waveCol, 0.4f));
			if (scale > 0 && emitWaves) {
				gfx.verticalLine(wx + 4, wy - 1, wy + 6, withAlpha(waveCol, 0.85f));
			}
		}
	}

	private static void drawMagnetIcon(GuiGraphicsExtractor gfx, int x, int y, int greenArgb) {
		int tipCol = 0xFFE8F0F4;
		// 10x10 pixel horseshoe magnet (arms top, rounded arch bottom).
		gfx.fill(x + 1, y + 1, x + 4, y + 3, tipCol);
		gfx.fill(x + 7, y + 1, x + 10, y + 3, tipCol);
		gfx.fill(x + 1, y + 3, x + 4, y + 8, greenArgb);
		gfx.fill(x + 7, y + 3, x + 10, y + 8, greenArgb);
		gfx.fill(x + 2, y + 8, x + 9, y + 10, greenArgb);
	}

	private static void renderVehicleOverlay(
		GuiGraphicsExtractor gfx,
		Minecraft client,
		Font font,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		VehicleAssets va,
		OpticsState optics,
		VehicleInputController controller,
		SeatDef seatDef,
		OpticDef activeOptic,
		WeaponDef activeWeapon,
		ShellDef activeShell,
		VehicleClientEntity vehicle,
		String opticsHeaderStr,
		HudLayout layout,
		int screenW,
		int screenH
	) {
		VehicleSpec spec = va.spec();
		VehicleState curr = vehicle.currState();
		long frameNs = Sector0WorldRenderer.frameTimeNs();
		if (spec.indirectFire() != null && spec.indirectFire().mlrsMode() != MlrsFireMode.NONE) {
			updateMlrsDirectConvergence(spec, vehicle.vehicleId(), curr, frameNs, client.isPaused());
		}
		InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePoseNs(vehicle, va, frameNs);
		Camera cam = client.gameRenderer.mainCamera();
		if (cam == null || !cam.isInitialized()) {
			return;
		}
		Matrix4f viewProj = cam.getViewRotationProjectionMatrix(new Matrix4f());
		float fovDeg = Math.clamp(cam.getFov(), 1.0f, 170.0f);

		if (optics.isFlirActive()) {
			renderFlirInsideSmokeVeil(gfx, worldState, cam, screenW, screenH);
		}

		// War Thunder dynamic penetration preview along the live gun boresight against alive enemy tanks.
		ArmorPenetrationPreview.PreviewResult penPreview = ArmorPenetrationPreview.PreviewResult.MISS;
		if (activeWeapon != null && activeShell != null && !vehicle.isTurretDetached()) {
			double[] muzzle = interp.toWorldPoint(activeWeapon.parentBone(), activeWeapon.muzzlePos(), 1.8f);
			float[] barrelDir = interp.toWorldDirection(activeWeapon.parentBone(), activeWeapon.muzzleDir());
			Vec3 muzzleVec = new Vec3(muzzle[0], muzzle[1], muzzle[2]);
			Vec3 dirVec = new Vec3(barrelDir[0], barrelDir[1], barrelDir[2]);
			double maxTrace = 320.0;
			BlockHitResult terrainHit = client.level.clip(
				new ClipContext(muzzleVec, muzzleVec.add(dirVec.scale(maxTrace)), ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, client.player)
			);
			double penMaxDist = terrainHit.getType() != HitResult.Type.MISS
				? muzzleVec.distanceTo(terrainHit.getLocation()) + 0.25
				: maxTrace;
			List<ArmorPenetrationPreview.TargetSnapshot> targets = collectAlivePenTargets(
				worldState, assets, vehicle.vehicleId(), frameNs
			);
			if (!targets.isEmpty()) {
				penPreview = ArmorPenetrationPreview.evaluateAimRay(
					muzzle[0], muzzle[1], muzzle[2],
					barrelDir[0], barrelDir[1], barrelDir[2],
					penMaxDist, activeShell, targets
				);
			}
		}

		if (optics.firstPersonOptics()) {
			renderOpticsOverlay(
				gfx, font, spec, optics, activeOptic, activeShell, vehicle, curr,
				controller.manualChargeIndex(), opticsHeaderStr,
				layout.opticsHeader(), penPreview, fovDeg, screenW, screenH
			);
		} else if ((optics.isHunterKillerActive() || (curr.flags() & Sector0Flags.FLAG_HUNTER_KILLER) != 0)
			&& layout.opticsHeader() != null && !opticsHeaderStr.isEmpty()) {
			HudRect hdr = layout.opticsHeader();
			recordQaHudRect(hdr);
			gfx.fill(hdr.x(), hdr.y(), hdr.x() + hdr.w(), hdr.y() + hdr.h(), PILL_BG);
			gfx.horizontalLine(hdr.x(), hdr.x() + hdr.w() - 1, hdr.y() + hdr.h() - 1, COLOR_CYAN);
			gfx.centeredText(font, opticsHeaderStr, hdr.x() + hdr.w() / 2, hdr.y() + 2, COLOR_CYAN);
			// Independent commander CITV diamond crosshair at screen center in 3rd-person Hunter-Killer mode.
			int cx = screenW / 2;
			int cy = screenH / 2;
			gfx.horizontalLine(cx - 10, cx - 4, cy, COLOR_CYAN);
			gfx.horizontalLine(cx + 4, cx + 10, cy, COLOR_CYAN);
			gfx.verticalLine(cx, cy - 10, cy - 4, COLOR_CYAN);
			gfx.verticalLine(cx, cy + 4, cy + 10, COLOR_CYAN);
		}
		if (vehicle.concussionAlpha() > 0.02f) {
			renderConcussionFlash(gfx, vehicle.concussionAlpha(), screenW, screenH);
		}

		if (optics.firstPersonOptics() || !optics.isNonAimingCameraMode()) {
			renderDualReticle(gfx, client, cam, viewProj, interp, activeWeapon, curr, optics, layout.reticle(), penPreview, fovDeg, screenW, screenH);
		}
		if (seatDef != null && client.player != null
			&& (optics.isFirstPersonCab() || vehicle.isCabDoorExitHintActive(System.currentTimeMillis()))) {
			float hullRelYawDeg = VehicleInputController.computeHullRelativeYawDeg(interp, client.player.getYRot());
			InteractionCallout cabCallout = VehicleInputController.computeInsideCabDoorCallout(
				vehicle, va, seatDef, optics, hullRelYawDeg,
				controller.cabDoorsKeyLabel(), controller.isInsideCabDoorPromptAllowed(vehicle),
				System.currentTimeMillis()
			).orElse(null);
			if (cabCallout != null) {
				double[] doorAnchor = null;
				if (!vehicle.isCabDoorExitHintActive(System.currentTimeMillis())) {
					Vec3 eye = client.player.getEyePosition();
					double[] freshDoor = VehicleCollisionHelper.computeInteractionAnchorWorld(
						vehicle, va, interp, cabCallout.leftSide(), eye.x, eye.y, eye.z
					).orElse(null);
					doorAnchor = CALLOUT_ANCHOR_LATCH.resolve(
						"inside_door:" + vehicle.vehicleId() + ":" + (cabCallout.leftSide() ? "L" : "R"),
						freshDoor,
						vehicle.vehicleId(),
						interp
					);
				}
				renderVehicleCallout(
					gfx, font, cam, viewProj, doorAnchor,
					cabCallout.vehicleName(), cabCallout.partLabel(), cabCallout.actions(),
					0x9956C8E8, "cab_door_prompt", screenW, screenH
				);
			}
		}
		renderCompass(gfx, font, cam, interp, layout.compass());
		renderHologramAndTelemetry(gfx, font, cam, va, interp, seatDef, curr, layout.hologram(), layout.telemetry());
		if (layout.quadrant() != null && spec.indirectFire() != null) {
			renderQuadrantStrip(gfx, font, spec, curr, controller, layout.quadrant());
		}
		renderWeaponBar(gfx, font, spec, activeWeapon, curr, optics, layout.weaponBar());
	}

	private static List<ArmorPenetrationPreview.TargetSnapshot> collectAlivePenTargets(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		int selfVehicleId,
		long frameNs
	) {
		List<ArmorPenetrationPreview.TargetSnapshot> targets = null;
		for (VehicleClientEntity other : worldState.vehicles()) {
			if (other.vehicleId() == selfVehicleId || other.isKnockedOut()) {
				continue;
			}
			try {
				VehicleAssets ova = assets.get(other.specId());
				InterpolatedVehiclePose oPose = Sector0WorldRenderer.interpolatePoseNs(other, ova, frameNs);
				if (targets == null) {
					targets = new ArrayList<>(4);
				}
				targets.add(new ArmorPenetrationPreview.TargetSnapshot(
					ova.spec(), ova.geo(),
					oPose.x(), oPose.y(), oPose.z(),
					oPose.chassisRot(),
					oPose.hullBones(),
					other.currState().eraDepletedMask()
				));
			} catch (RuntimeException ignored) {
			}
		}
		return targets == null ? List.of() : targets;
	}

	private static void renderWorldEwJammerCallout(
		GuiGraphicsExtractor gfx,
		Font font,
		Camera cam,
		Matrix4f viewProj,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		EwJammerEntry jammer,
		String interactKey,
		int screenW,
		int screenH
	) {
		boolean mounted = jammer.placementMode() == RadioClientState.PLACEMENT_VEHICLE_MOUNTED;
		String prefix = "Полевой";
		InterpolatedVehiclePose vehPose = null;
		int attachVehId = -1;
		if (mounted && jammer.attachVehicleId() > 0) {
			attachVehId = jammer.attachVehicleId();
			VehicleClientEntity veh = worldState.vehicle(attachVehId).orElse(null);
			if (veh != null) {
				try {
					VehicleAssets tva = assets.get(veh.specId());
					prefix = tva.spec().displayName();
					vehPose = Sector0WorldRenderer.interpolatePoseNs(veh, tva, Sector0WorldRenderer.frameTimeNs());
				} catch (RuntimeException ignored) {
					prefix = veh.specId();
				}
			} else {
				prefix = "Техника";
			}
		}
		double[] base = jammer.pos();
		float[] n = jammer.attachLocalNormal();
		double[] freshAnchor = (base != null && base.length == 3)
			? new double[] {
				base[0] + (n != null && n.length == 3 ? n[0] * 0.28 : 0.0),
				base[1] + (n != null && n.length == 3 ? n[1] * 0.28 : 0.28),
				base[2] + (n != null && n.length == 3 ? n[2] * 0.28 : 0.0)
			}
			: null;
		double[] anchor = CALLOUT_ANCHOR_LATCH.resolve(
			"ew_world:" + jammer.jammerId(), freshAnchor, attachVehId, vehPose
		);
		renderVehicleCallout(
			gfx, font, cam, viewProj, anchor,
			prefix, "Купол РЭБ",
			List.of(
				new CalloutAction("ПКМ", "Настроить РЭБ"),
				new CalloutAction(interactKey, mounted ? "Снять с техники" : "Забрать РЭБ")
			),
			0xBB56C8E8, "ew_world_prompt", screenW, screenH
		);
	}

	private static void renderUavLauncherCallout(
		GuiGraphicsExtractor gfx,
		Font font,
		Camera cam,
		Matrix4f viewProj,
		AimedLauncherTarget aimed,
		String heldItemId,
		String interactKey,
		int screenW,
		int screenH
	) {
		UavLauncherClientState launcher = aimed.launcher();
		if (launcher == null || launcher.state() == UavLauncherClientState.STATE_DESPAWNED) {
			return;
		}
		boolean isLancet = UavAssetRegistry.ID_LANCET_3_CATAPULT.equals(launcher.specId());
		String header = isLancet ? "КАТАПУЛЬТА LANCET-3" : "ПУСКОВАЯ SHAHED-136";
		String stateBadge = switch (launcher.state()) {
			case UavLauncherClientState.STATE_ARMED -> "ЗАРЯЖЕНА";
			case UavLauncherClientState.STATE_FIRING -> "ЗАПУСК";
			case UavLauncherClientState.STATE_RELOADING -> "ЗАРЯЖАНИЕ";
			default -> "ПУСТО";
		};
		String key = (interactKey != null && !interactKey.isBlank()) ? interactKey : "E";
		List<CalloutAction> actions;
		int accentArgb;
		switch (launcher.state()) {
			case UavLauncherClientState.STATE_EMPTY -> {
				boolean holdingDrone = UavLookTargetResolver.isMatchingDroneItemForLauncher(heldItemId, launcher.specId());
				actions = List.of(
					new CalloutAction(key, holdingDrone ? "Загрузить БПЛА" : "Пульт пусковой"),
					new CalloutAction("Shift+" + key, "Свернуть")
				);
				accentArgb = holdingDrone ? COLOR_WARN : 0xBB56C8E8;
			}
			case UavLauncherClientState.STATE_ARMED -> {
				actions = List.of(
					new CalloutAction(key, "Пульт запуска"),
					new CalloutAction("Shift+" + key, "Свернуть")
				);
				accentArgb = COLOR_READY;
			}
			case UavLauncherClientState.STATE_RELOADING -> {
				actions = List.of(new CalloutAction("", "\u0417\u0430\u0440\u044f\u0436\u0430\u043d\u0438\u0435 " + launcher.formatReloadProgressText()));
				accentArgb = COLOR_WARN;
			}
			case UavLauncherClientState.STATE_FIRING -> {
				actions = List.of(new CalloutAction("", "Выполняется пуск..."));
				accentArgb = COLOR_WARN;
			}
			default -> {
				return;
			}
		}
		double[] freshAnchor = {aimed.hitX(), aimed.hitY(), aimed.hitZ()};
		double[] anchor = CALLOUT_ANCHOR_LATCH.resolve(
			"uav_launcher:" + launcher.launcherId(), freshAnchor, -1, null
		);
		renderVehicleCallout(
			gfx, font, cam, viewProj, anchor,
			header, stateBadge, actions,
			accentArgb, "uav_launcher_prompt", screenW, screenH
		);
	}

	private static void renderRecoverableUavCallout(
		GuiGraphicsExtractor gfx,
		Font font,
		Camera cam,
		Matrix4f viewProj,
		AimedUavTarget aimed,
		String interactKey,
		String connectKey,
		int screenW,
		int screenH
	) {
		UavClientEntity uav = aimed.uav();
		if (uav == null) {
			return;
		}
		String droneName = switch (uav.specId()) {
			case UavAssetRegistry.ID_MAVIC_3T -> "MAVIC 3T";
			case UavAssetRegistry.ID_RQ20_PUMA -> "RQ-20 PUMA";
			default -> "FPV-ДРОН 10\"";
		};
		boolean grounded = uav.currEntry().flightPhase() == UavFlightPhase.GROUNDED_IDLE;
		String statusBadge = grounded ? "НА ЗЕМЛЕ" : "В ПОЛЁТЕ / ГОТОВ";
		String key = (interactKey != null && !interactKey.isBlank()) ? interactKey : "E";
		String conn = (connectKey != null && !connectKey.isBlank()) ? connectKey : "V";
		List<CalloutAction> actions = grounded
			? List.of(
				new CalloutAction(key, "Подобрать"),
				new CalloutAction("", "Пульт [" + conn + "] — подключиться")
			)
			: List.of(new CalloutAction(key, "Подобрать"));
		double[] freshAnchor = {aimed.hitX(), aimed.hitY(), aimed.hitZ()};
		double[] anchor = CALLOUT_ANCHOR_LATCH.resolve(
			"uav_recover:" + uav.uavId(), freshAnchor, -1, null
		);
		renderVehicleCallout(
			gfx, font, cam, viewProj, anchor,
			droneName, statusBadge, actions,
			grounded ? COLOR_CYAN : COLOR_READY, "uav_recover_prompt", screenW, screenH
		);
	}

	/**
	 * Renders a world-anchored translucent dark callout bubble pointing down at the vehicle door/hatch/EW unit
	 * (two-tier layout: {@code <vehicle> <part>} header + keycap action lines + bottom pointer triangle).
	 */
	private static void renderVehicleCallout(
		GuiGraphicsExtractor gfx,
		Font font,
		Camera cam,
		Matrix4f viewProj,
		double[] anchorWorld,
		String vehicleName,
		String partLabel,
		List<CalloutAction> actions,
		int accentArgb,
		String qaRectName,
		int screenW,
		int screenH
	) {
		if (actions == null || actions.isEmpty()) {
			return;
		}
		String safeVeh = vehicleName == null ? "" : vehicleName;
		String safePart = partLabel == null ? "" : partLabel;
		int padX = 7;
		int padTop = 5;
		int padBot = 5;
		int headerH = 11;
		int rowH = 14;
		int rowGap = 2;

		int headerW = font.width(safeVeh) + (safeVeh.isEmpty() || safePart.isEmpty() ? 0 : font.width(" ")) + font.width(safePart);
		int maxRowW = headerW;
		for (CalloutAction act : actions) {
			String keyStr = act.keyLabel();
			int rw;
			if (keyStr == null || keyStr.isBlank()) {
				rw = font.width(act.label());
			} else {
				int capW = Math.max(13, font.width(keyStr) + 6);
				rw = capW + 5 + font.width(act.label());
			}
			maxRowW = Math.max(maxRowW, rw);
		}
		int boxW = Math.min(screenW - 24, maxRowW + padX * 2);
		int boxH = padTop + headerH + 3 + actions.size() * rowH + Math.max(0, actions.size() - 1) * rowGap + padBot;
		int pointerH = 5;

		int tipX = screenW / 2;
		int tipY = screenH / 2 - 8;
		if (anchorWorld != null && anchorWorld.length == 3 && cam != null && viewProj != null
			&& Double.isFinite(anchorWorld[0]) && Double.isFinite(anchorWorld[1]) && Double.isFinite(anchorWorld[2])) {
			Vec3 camPos = cam.position();
			Vector3f camRel = new Vector3f(
				(float) (anchorWorld[0] - camPos.x),
				(float) (anchorWorld[1] - camPos.y),
				(float) (anchorWorld[2] - camPos.z)
			);
			var proj = BallisticReticleMath.projectWorldToScreen(camRel, viewProj, screenW, screenH);
			if (proj.isPresent()) {
				float[] pt = proj.get();
				tipX = Math.clamp(Math.round(pt[0]), 20, screenW - 20);
				tipY = Math.clamp(Math.round(pt[1]) - 6, boxH + pointerH + 10, screenH - 22);
			}
		}

		int x0 = Math.clamp(tipX - boxW / 2, 10, Math.max(10, screenW - boxW - 10));
		int y0 = Math.clamp(tipY - pointerH - boxH, 10, Math.max(10, screenH - boxH - pointerH - 10));
		int x1 = x0 + boxW;
		int y1 = y0 + boxH;
		int clampedTipX = Math.clamp(tipX, x0 + 8, x1 - 8);

		recordQaHudRect(new HudRect(qaRectName, x0, y0, boxW, boxH + pointerH));

		int bgCol = 0xA80B1014;
		int borderCol = accentArgb;
		// Rounded 1 px dark translucent card body
		gfx.fill(x0 + 1, y0, x1 - 1, y1, bgCol);
		gfx.fill(x0, y0 + 1, x0 + 1, y1 - 1, bgCol);
		gfx.fill(x1 - 1, y0 + 1, x1, y1 - 1, bgCol);
		// Perimeter border with clean gap at pointer triangle base
		gfx.horizontalLine(x0 + 1, x1 - 2, y0, borderCol);
		gfx.verticalLine(x0, y0 + 1, y1 - 2, borderCol);
		gfx.verticalLine(x1 - 1, y0 + 1, y1 - 2, borderCol);
		int triHalf = pointerH - 1;
		gfx.horizontalLine(x0 + 1, clampedTipX - triHalf - 1, y1 - 1, borderCol);
		gfx.horizontalLine(clampedTipX + triHalf + 1, x1 - 2, y1 - 1, borderCol);
		// Downward pointer triangle anchored toward the vehicle interaction point
		for (int dy = 0; dy < pointerH; dy++) {
			int halfSpan = pointerH - 1 - dy;
			int py = y1 + dy;
			if (halfSpan > 0) {
				gfx.fill(clampedTipX - halfSpan, py, clampedTipX + halfSpan + 1, py + 1, bgCol);
			}
			gfx.fill(clampedTipX - halfSpan, py, clampedTipX - halfSpan + 1, py + 1, borderCol);
			gfx.fill(clampedTipX + halfSpan, py, clampedTipX + halfSpan + 1, py + 1, borderCol);
		}

		// Row 1: "<Vehicle> <Part>" header (muted vehicle name + bright part name)
		int hx = x0 + padX;
		int hy = y0 + padTop;
		if (!safeVeh.isEmpty()) {
			gfx.text(font, safeVeh, hx, hy, TEXT_MUTED);
			hx += font.width(safeVeh) + font.width(" ");
		}
		if (!safePart.isEmpty()) {
			gfx.text(font, safePart, hx, hy, TEXT_BRIGHT);
		}

		// Action rows with dark raised keycap badges (or muted status/hint rows when keyLabel is blank)
		int ry = y0 + padTop + headerH + 3;
		for (CalloutAction act : actions) {
			String keyStr = act.keyLabel();
			int kx = x0 + padX;
			int ky = ry + 1;
			if (keyStr == null || keyStr.isBlank()) {
				gfx.text(font, act.label(), kx, ky + 2, TEXT_MUTED);
			} else {
				int capW = Math.max(13, font.width(keyStr) + 6);
				int capH = 12;
				gfx.fill(kx + 1, ky, kx + capW - 1, ky + capH, 0xE6141C24);
				gfx.fill(kx, ky + 1, kx + 1, ky + capH - 1, 0xE6141C24);
				gfx.fill(kx + capW - 1, ky + 1, kx + capW, ky + capH - 1, 0xE6141C24);
				gfx.horizontalLine(kx + 1, kx + capW - 2, ky, 0xBB6D8DA0);
				gfx.horizontalLine(kx + 1, kx + capW - 2, ky + capH - 1, 0xFF06090C);
				gfx.verticalLine(kx, ky + 1, ky + capH - 2, 0x99496475);
				gfx.verticalLine(kx + capW - 1, ky + 1, ky + capH - 2, 0x99496475);
				int kw = font.width(keyStr);
				gfx.text(font, keyStr, kx + (capW - kw) / 2, ky + 2, COLOR_WARN);
				gfx.text(font, act.label(), kx + capW + 5, ky + 2, TEXT_BRIGHT);
			}
			ry += rowH + rowGap;
		}
	}

	private static void renderEnterPrompt(GuiGraphicsExtractor gfx, Font font, String prompt, HudRect rect) {
		recordQaHudRect(rect);
		gfx.fill(rect.x(), rect.y(), rect.x() + rect.w(), rect.y() + rect.h(), 0x780B1014);
		gfx.horizontalLine(rect.x(), rect.x() + rect.w() - 1, rect.y() + rect.h() - 1, 0x9956C8E8);

		int ty = rect.y() + 4;
		int totalW = font.width(prompt);
		int cursorX = rect.x() + (rect.w() - totalW) / 2;
		int i = 0;
		while (i < prompt.length()) {
			if (prompt.charAt(i) == '[') {
				int close = prompt.indexOf(']', i + 1);
				if (close > i + 1) {
					String keyPart = prompt.substring(i, close + 1);
					gfx.text(font, keyPart, cursorX, ty, COLOR_WARN);
					cursorX += font.width(keyPart);
					i = close + 1;
					continue;
				}
			}
			int nextBracket = prompt.indexOf('[', i + 1);
			String chunk = nextBracket < 0 ? prompt.substring(i) : prompt.substring(i, nextBracket);
			gfx.text(font, chunk, cursorX, ty, TEXT_BRIGHT);
			cursorX += font.width(chunk);
			i += chunk.length();
		}
	}

	private static void renderFlirInsideSmokeVeil(
		GuiGraphicsExtractor gfx,
		ClientWorldState worldState,
		Camera cam,
		int screenW,
		int screenH
	) {
		// External FLIR smoke clouds are rendered in 3D as translucent multi-puff billowing clusters
		// by Sector0VfxRenderer; apply only a smooth full-screen haze when the camera is inside a cloud core.
		List<ActiveSmokeCloud> clouds = worldState.smokeClouds();
		if (clouds.isEmpty()) {
			return;
		}
		Vec3 camPos = cam.position();
		float maxVeil = 0.0f;
		for (ActiveSmokeCloud cloud : clouds) {
			if (!cloud.blocksThermal() || cloud.remainingS() <= 0.0f) {
				continue;
			}
			double[] c = cloud.center();
			double dx = c[0] - camPos.x;
			double dy = c[1] - camPos.y;
			double dz = c[2] - camPos.z;
			double dist = Math.sqrt(dx * dx + dy * dy + dz * dz);
			double coreR = Math.max(cloud.radiusM(), 0.5f) * 0.80;
			if (dist < coreR) {
				float fade = Math.clamp(cloud.remainingS() / Math.max(cloud.durationS() * 0.25f, 0.2f), 0.0f, 1.0f);
				float depth = (float) Math.clamp(1.0 - (dist / coreR), 0.0, 1.0);
				maxVeil = Math.max(maxVeil, fade * (0.45f + 0.50f * depth));
			}
		}
		if (maxVeil > 0.01f) {
			gfx.fill(0, 0, screenW, screenH, withAlpha(0xFFE0E5EA, maxVeil));
		}
	}

	static int resolveWeaponSlotCount(List<String> ammoIds) {
		if (ammoIds == null || ammoIds.isEmpty()) {
			return 3;
		}
		return Math.clamp(ammoIds.size(), 1, 4);
	}

	static int formatPerSlotCount(int[] perSlotAmmo, int slotIndex, int fallbackTotal) {
		if (perSlotAmmo != null && slotIndex >= 0 && slotIndex < perSlotAmmo.length) {
			return Math.max(0, perSlotAmmo[slotIndex]);
		}
		return Math.max(0, fallbackTotal);
	}

	static boolean isNextQueuedSlot(int loadedSlot, int selectedSlot, int slotIndex) {
		return loadedSlot != selectedSlot && slotIndex == selectedSlot;
	}

	static String formatMgCounter(int magAmmo, int reserveAmmo, float reloadProgress) {
		if (Float.isFinite(reloadProgress) && reloadProgress > 0.001f && reloadProgress < 0.999f) {
			return "ЗРД " + Math.clamp(Math.round(reloadProgress * 100.0f), 1, 99) + "%";
		}
		return Math.max(0, magAmmo) + "/" + Math.max(0, reserveAmmo);
	}

	static ReticleStyle resolveReticleStyle(OpticDef optic) {
		return (optic != null && optic.reticleStyle() != null) ? optic.reticleStyle() : ReticleStyle.NATO_ABRAMS;
	}

	static String buildOpticsHeaderText(OpticsState optics, OpticDef optic, VehicleState curr) {
		boolean hk = optics.isHunterKillerActive() || (curr.flags() & Sector0Flags.FLAG_HUNTER_KILLER) != 0;
		boolean opticsDamaged = (curr.flags() & Sector0Flags.FLAG_OPTICS_DAMAGED) != 0;
		if (hk && !optics.firstPersonOptics()) {
			return "КОМАНДИР ДУБЛЬ [ЛКМ: НАВЕСТИ]";
		}
		String sensor;
		if (optics.isFlirActive()) {
			sensor = OpticPostEffectController.flirProfile(optic).label();
		} else if (optics.isNvgActive()) {
			sensor = "ПНВ";
		} else {
			sensor = "ДЕНЬ";
		}
		String opticPrefix = "";
		if (hk) {
			opticPrefix = "КОМ. ДУБЛЬ ";
		} else if (optic != null) {
			OpticsState.FirstPersonOpticRole role = OpticsState.classifyOpticRole(optic.id());
			if (role == OpticsState.FirstPersonOpticRole.COMMANDER) {
				opticPrefix = "КОМ. ";
			} else if (role == OpticsState.FirstPersonOpticRole.RCWS) {
				opticPrefix = "ДУМВ ";
			}
		}
		String zoomLabel = formatZoom(optics.currentZoom(optic));
		String lrfHeader;
		if (opticsDamaged) {
			lrfHeader = "ОПТИКА ПОВР. \u2014 НЕТ Д/М";
		} else if (curr.lrfZeroM().isPresent()) {
			lrfHeader = String.format(Locale.ROOT, "Д/М %.0fм [СУО]", curr.lrfZeroM().get());
		} else if (curr.lrfDistanceM().isPresent()) {
			lrfHeader = String.format(Locale.ROOT, "Д/М %.0fм", curr.lrfDistanceM().get());
		} else {
			lrfHeader = "Д/М ----";
		}
		String suffix = hk ? " | ЛКМ: НАВЕСТИ" : "";
		return opticPrefix + sensor + " " + zoomLabel + " | " + lrfHeader + suffix;
	}

	private static void renderOpticsOverlay(
		GuiGraphicsExtractor gfx,
		Font font,
		VehicleSpec spec,
		OpticsState optics,
		OpticDef optic,
		ShellDef shell,
		VehicleClientEntity vehicle,
		VehicleState curr,
		int manualChargeIndex,
		String headerText,
		HudRect headerRect,
		ArmorPenetrationPreview.PreviewResult penPreview,
		float fovDeg,
		int screenW,
		int screenH
	) {
		boolean nvg = optics.isNvgActive();
		boolean flir = optics.isFlirActive();
		if (nvg) {
			for (int y = 0; y < screenH; y += 3) {
				gfx.fill(0, y, screenW, y + 1, 0x16001A08);
			}
			float irBoost = OpticPostEffectController.ownNvgSpotlightBoostAlpha(
				true, (curr.flags() & Sector0Flags.FLAG_IR_SPOTLIGHT) != 0
			);
			if (irBoost > 0.01f) {
				gfx.fill(0, 0, screenW, screenH, withAlpha(0xFF42FF70, irBoost));
			}
		}
		if (flir) {
			var flirProf = OpticPostEffectController.flirProfile(optic);
			if (flirProf.scanlineStepPx() > 0 && flirProf.scanlineAlpha() > 0) {
				int lineCol = (flirProf.scanlineAlpha() << 24) | 0x060A0E;
				for (int y = 0; y < screenH; y += flirProf.scanlineStepPx()) {
					gfx.fill(0, y, screenW, y + 1, lineCol);
				}
			}
			if (flirProf.grainAlpha() > 0.05f) {
				int bandH = Math.max(2, 5 - flirProf.gen());
				long phase = (System.currentTimeMillis() / 45L);
				int grainCol = withAlpha(0xFFD8E4EC, flirProf.grainAlpha() * 0.45f);
				for (int i = 0; i < 18; i++) {
					int h = (int) ((phase * 1103515245L + i * 2654435761L) >>> 16);
					int gy = Math.floorMod(h, Math.max(1, screenH - bandH));
					int gx = Math.floorMod(h * 31, Math.max(1, screenW - 24));
					gfx.fill(gx, gy, gx + 18 + (i & 7) * 4, gy + bandH, grainCol);
				}
			}
		}

		// Optics-damaged FLIR intermittent static glitch flicker.
		boolean opticsDamaged = (curr.flags() & Sector0Flags.FLAG_OPTICS_DAMAGED) != 0;
		if (flir && opticsDamaged && ((System.currentTimeMillis() / 90L) % 7L == 0L)) {
			int bandY = Math.floorMod((int) (System.currentTimeMillis() * 17L), Math.max(1, screenH - 18));
			gfx.fill(0, bandY, screenW, bandY + 6, 0x55DCE8F0);
			gfx.fill(0, Math.min(screenH - 2, bandY + 12), screenW, Math.min(screenH, bandY + 14), 0x44060A0E);
		}

		// 1st-person firing smoke veil inside the scope aperture (0.75 s fading gun-smoke haze after cannon shot).
		float smokeVeil = vehicle.opticSmokeVeilSec();
		if (smokeVeil > 0.01f) {
			float veilAlpha = Math.clamp(smokeVeil / 0.75f, 0.0f, 1.0f) * 0.42f;
			int veilRgb = flir ? 0xFFE8EEF2 : (nvg ? 0xFF70D884 : 0xFFC8C2B4);
			gfx.fill(0, 0, screenW, screenH, withAlpha(veilRgb, veilAlpha));
		}

		int cx = screenW / 2;
		int cy = screenH / 2;
		// True aspect-independent circular scope aperture mask (jet-black wings on 21:9 ultrawide).
		int apertureR = computeOpticsCircleRadius(screenW, screenH);
		drawOpticsVignette(gfx, cx, cy, apertureR, screenW, screenH);

		ReticleStyle style = resolveReticleStyle(optic);
		int reticleColor = resolveReticleColor(style, nvg, flir);
		int frameColor = nvg ? 0xBB44D868 : (flir ? 0xCCD8EAF5 : 0xB898B0A0);
		int bracketHalf = Math.max(24, Math.round(apertureR * 0.58f));
		if (style == ReticleStyle.NATO_ABRAMS || style == ReticleStyle.RU_SOSNA
			|| style == ReticleStyle.NATO_ARTILLERY || style == ReticleStyle.MLRS_QUADRANT) {
			drawCornerBrackets(gfx, cx - bracketHalf, cy - bracketHalf, bracketHalf * 2, bracketHalf * 2, 10, frameColor);
		}

		int ladderBottom = Math.max(cy + 8, Math.min(screenH - 42, cy + 94));
		drawNationReticleGeometry(
			gfx, font, style, spec, curr, manualChargeIndex, cx, cy, ladderBottom, reticleColor, shell, fovDeg, screenH
		);

		// War Thunder penetration indicator center cross inside 1st-person boresight gunner optics (not CITV / disabled gun).
		boolean gunDisabled = vehicle.isTurretDetached()
			|| (curr.flags() & (Sector0Flags.FLAG_BREECH_DISABLED | Sector0Flags.FLAG_BARREL_RUPTURED | Sector0Flags.FLAG_TURRET_RING_DISABLED)) != 0;
		if (!gunDisabled && optics.isBoresightCoupledOptic()
			&& penPreview != null && penPreview.verdict() != ArmorPenetrationPreview.PenVerdict.NONE) {
			int penCol = ArmorPenetrationPreview.colorForVerdict(penPreview.verdict(), reticleColor);
			drawPenetrationCrossPip(gfx, cx, cy, penCol);
		}

		// LRF auto-drop / FCS zeroing indicator
		if (!opticsDamaged && curr.lrfDistanceM().isPresent()) {
			float lrfDist = curr.lrfDistanceM().get();
			boolean fcsZeroed = curr.lrfZeroM().isPresent()
				|| (Float.isFinite(lrfDist) && lrfDist > 1.0f
					&& ((shell != null && !shell.propellantCharges().isEmpty())
						|| spec.vehicleClass() != VehicleSpec.VehicleClass.MBT));
			float muzzleVel = resolveEffectiveMuzzleVelocity(shell, curr, manualChargeIndex);
			float dragCoeff = shell != null ? shell.dragCoeff() : 0.00018f;
			int lrfDropPx = fcsZeroed ? 0 : Math.round(BallisticReticleMath.dropPixels(lrfDist, muzzleVel, dragCoeff, fovDeg, screenH));
			int ly = fcsZeroed ? cy : Math.clamp(cy + lrfDropPx, cy, ladderBottom);
			int lrfColor = fcsZeroed ? (nvg ? 0xFFB8FF80 : COLOR_CYAN) : (nvg ? 0xFFB8FF80 : COLOR_WARN);
			gfx.horizontalLine(cx - 12, cx - 3, ly, lrfColor);
			gfx.horizontalLine(cx + 3, cx + 12, ly, lrfColor);
			gfx.fill(cx - 1, ly - 1, cx + 2, ly + 2, lrfColor);
			String lrfTag = fcsZeroed
				? String.format(Locale.ROOT, "%.0fм СУО", lrfDist)
				: String.format(Locale.ROOT, "%.0fм", lrfDist);
			gfx.text(font, lrfTag, cx + 15, ly - 4, lrfColor);
		}

		if (headerRect != null && !headerText.isEmpty()) {
			recordQaHudRect(headerRect);
			gfx.fill(headerRect.x(), headerRect.y(), headerRect.x() + headerRect.w(), headerRect.y() + headerRect.h(), PILL_BG);
			gfx.horizontalLine(headerRect.x(), headerRect.x() + headerRect.w() - 1, headerRect.y() + headerRect.h() - 1, opticsDamaged ? COLOR_ALERT : frameColor);
			gfx.centeredText(font, headerText, headerRect.x() + headerRect.w() / 2, headerRect.y() + 2, opticsDamaged ? COLOR_ALERT : TEXT_BRIGHT);
		}
	}

	static int resolveReticleColor(ReticleStyle style, boolean nvg, boolean flir) {
		if (nvg) {
			return 0xDD4BFF7A;
		}
		if (flir) {
			return 0xDDECF6FC;
		}
		return switch (style) {
			case NATO_ABRAMS -> 0xDD28E05A;
			case NATO_LEOPARD -> 0xDDE4EEF4;
			case NATO_ARTILLERY -> 0xDD46E6F2;
			case RU_SOSNA -> 0xDDFF5A38;
			case RU_ARTILLERY -> 0xDDF2A438;
			case RU_TSHSM -> 0xDDE8A030;
			case MLRS_QUADRANT -> 0xDD62E882;
		};
	}

	static float resolveEffectiveMuzzleVelocity(ShellDef shell, VehicleState curr, int manualChargeIndex) {
		if (shell == null) {
			return 1680.0f;
		}
		List<PropellantChargeDef> charges = shell.propellantCharges();
		if (charges != null && !charges.isEmpty() && shell.rocketMotor() == null) {
			int idx = manualChargeIndex != VehicleInputController.CHARGE_AUTO
				? manualChargeIndex
				: (curr != null ? curr.activeChargeIndex() : charges.size() - 1);
			int clampedIdx = Math.clamp(idx, 0, charges.size() - 1);
			float mv = charges.get(clampedIdx).muzzleVelocityMps();
			if (Float.isFinite(mv) && mv > 1.0f) {
				return mv;
			}
		}
		return Float.isFinite(shell.muzzleVelocityMps()) && shell.muzzleVelocityMps() > 1.0f
			? shell.muzzleVelocityMps()
			: 1680.0f;
	}

	private static void drawNationReticleGeometry(
		GuiGraphicsExtractor gfx,
		Font font,
		ReticleStyle style,
		VehicleSpec spec,
		VehicleState curr,
		int manualChargeIndex,
		int cx, int cy,
		int ladderBottom,
		int reticleColor,
		ShellDef shell,
		float fovDeg,
		int screenH
	) {
		float muzzleVel = resolveEffectiveMuzzleVelocity(shell, curr, manualChargeIndex);
		float dragCoeff = shell != null ? shell.dragCoeff() : 0.00018f;
		float pitchDeg = curr != null && Float.isFinite(curr.turretPitchRad())
			? (float) Math.toDegrees(curr.turretPitchRad())
			: 0.0f;
		float minPitchDeg = spec != null ? spec.turret().minPitchDeg() : -5.0f;
		float maxPitchDeg = spec != null ? spec.turret().maxPitchDeg() : 65.0f;

		switch (style) {
			case NATO_ABRAMS -> {
				// US M1A2 GPS: crisp horizontal stadia + mil ticks + clean center gap + dual-side range ladder.
				drawShadowedHLine(gfx, cx - 78, cx - 8, cy, reticleColor);
				drawShadowedHLine(gfx, cx + 8, cx + 78, cy, reticleColor);
				for (int offset : new int[] {-60, -40, -20, 20, 40, 60}) {
					gfx.verticalLine(cx + offset, cy - 3, cy + 3, reticleColor);
				}
				gfx.verticalLine(cx, cy - 12, cy - 5, reticleColor);
				gfx.verticalLine(cx, cy + 5, ladderBottom, reticleColor);
			}
			case NATO_LEOPARD -> {
				// German EMES-15: bold outer stadia bars + sharp central triangle chevron ^ + left range ticks.
				drawShadowedHLine(gfx, cx - 88, cx - 24, cy, reticleColor);
				drawShadowedHLine(gfx, cx - 88, cx - 24, cy + 1, reticleColor);
				drawShadowedHLine(gfx, cx + 24, cx + 88, cy, reticleColor);
				drawShadowedHLine(gfx, cx + 24, cx + 88, cy + 1, reticleColor);
				drawShadowedHLine(gfx, cx - 22, cx - 6, cy, reticleColor);
				drawShadowedHLine(gfx, cx + 6, cx + 22, cy, reticleColor);
				drawChevron(gfx, cx, cy, 4, reticleColor);
				gfx.verticalLine(cx, cy + 7, ladderBottom, reticleColor);
			}
			case NATO_ARTILLERY -> {
				// PzH 2000 direct/panoramic artillery sight: optical cross + mil stadia ticks + cyan elevation scale.
				drawShadowedHLine(gfx, cx - 84, cx - 6, cy, reticleColor);
				drawShadowedHLine(gfx, cx + 6, cx + 84, cy, reticleColor);
				for (int m = -70; m <= 70; m += 10) {
					if (m == 0) continue;
					boolean major = (Math.abs(m) % 20) == 0;
					gfx.verticalLine(cx + m, cy - (major ? 4 : 2), cy + (major ? 4 : 2), reticleColor);
				}
				gfx.verticalLine(cx, cy - 18, cy - 6, reticleColor);
				gfx.verticalLine(cx, cy + 6, ladderBottom, reticleColor);
				gfx.text(font, "20", cx - 25, cy - 12, withAlpha(reticleColor, 0.85f));
				gfx.text(font, "20", cx + 16, cy - 12, withAlpha(reticleColor, 0.85f));
				drawElevationScale(gfx, font, cx + 68, cy, 34, pitchDeg, minPitchDeg, maxPitchDeg, reticleColor, false, 0.0f);
				if (curr != null && (curr.extFlags() & Sector0Flags.EXT_FLAG_MRSI_ACTIVE) != 0) {
					gfx.text(font, "MRSI", cx - 78, cy - 32, COLOR_CYAN);
				}
			}
			case RU_SOSNA -> {
				// Russian Sosna-U: digital bracketed chevron ^ + wide horizontal lead chevrons + stadiametric curve.
				drawShadowedHLine(gfx, cx - 82, cx - 10, cy, reticleColor);
				drawShadowedHLine(gfx, cx + 10, cx + 82, cy, reticleColor);
				for (int offset : new int[] {-64, -44, -24, 24, 44, 64}) {
					drawChevron(gfx, cx + offset, cy + 2, 2, reticleColor);
				}
				drawChevron(gfx, cx, cy, 5, reticleColor);
				gfx.verticalLine(cx, cy + 8, ladderBottom, reticleColor);
				// Bottom-right stadiametric 2.7 m tank-height rangefinder curve.
				int sx = cx + 28;
				int sy = Math.min(screenH - 46, cy + 52);
				gfx.horizontalLine(sx, sx + 40, sy, reticleColor);
				for (int i = 0; i <= 40; i += 4) {
					int ch = Math.max(2, Math.round(14.0f / (1.0f + i * 0.09f)));
					gfx.fill(sx + i, sy - ch, sx + i + 2, sy - ch + 1, reticleColor);
				}
			}
			case RU_ARTILLERY -> {
				// Msta-S PG-1M amber-gold panoramic/direct-fire sight with mil hash marks & left elevation scale.
				drawShadowedHLine(gfx, cx - 84, cx - 8, cy, reticleColor);
				drawShadowedHLine(gfx, cx + 8, cx + 84, cy, reticleColor);
				for (int m = -72; m <= 72; m += 12) {
					if (m == 0) continue;
					boolean major = (Math.abs(m) % 24) == 0;
					gfx.verticalLine(cx + m, cy - (major ? 4 : 2), cy + (major ? 4 : 2), reticleColor);
				}
				drawChevron(gfx, cx, cy, 4, reticleColor);
				gfx.verticalLine(cx, cy - 16, cy - 6, reticleColor);
				gfx.verticalLine(cx, cy + 7, ladderBottom, reticleColor);
				drawElevationScale(gfx, font, cx - 68, cy, 34, pitchDeg, minPitchDeg, maxPitchDeg, reticleColor, true, 0.0f);
				if (curr != null && spec != null && spec.deploy() != null && spec.deploy().kind() != DeployKind.NONE) {
					int ext = curr.extFlags();
					boolean jackDmg = (ext & Sector0Flags.EXT_FLAG_JACK_DISABLED) != 0;
					boolean deployed = (ext & Sector0Flags.EXT_FLAG_DEPLOYED) != 0;
					String spadeTag = jackDmg ? "СОШН. ПОВР" : (deployed ? "СОШН. ОК" : "СОШН. ПОДН");
					int spadeCol = jackDmg ? COLOR_ALERT : (deployed ? COLOR_READY : COLOR_WARN);
					gfx.text(font, spadeTag, cx + 26, cy + 28, spadeCol);
				}
			}
			case RU_TSHSM -> {
				// Classic Soviet TShSM analog sight: heavy outer T-posts + chevron-tree drop axis.
				drawShadowedHLine(gfx, cx - 90, cx - 28, cy, reticleColor);
				drawShadowedHLine(gfx, cx - 90, cx - 28, cy - 1, reticleColor);
				drawShadowedHLine(gfx, cx + 28, cx + 90, cy, reticleColor);
				drawShadowedHLine(gfx, cx + 28, cx + 90, cy - 1, reticleColor);
				drawShadowedHLine(gfx, cx - 26, cx - 5, cy, reticleColor);
				drawShadowedHLine(gfx, cx + 5, cx + 26, cy, reticleColor);
				drawChevron(gfx, cx, cy, 5, reticleColor);
				gfx.verticalLine(cx, cy + 7, ladderBottom, reticleColor);
			}
			case MLRS_QUADRANT -> {
				// BM-21 Grad / M142 HIMARS quadrant sight: crisp quadrant ticks + hull-relative cab-hazard arc.
				drawShadowedHLine(gfx, cx - 76, cx - 10, cy, reticleColor);
				drawShadowedHLine(gfx, cx + 10, cx + 76, cy, reticleColor);
				for (int m : new int[] {-64, -48, -32, -16, 16, 32, 48, 64}) {
					int halfT = (Math.abs(m) % 32 == 0) ? 4 : 2;
					gfx.verticalLine(cx + m, cy - halfT, cy + halfT, reticleColor);
				}
				gfx.verticalLine(cx, cy - 32, cy - 10, reticleColor);
				gfx.verticalLine(cx, cy + 10, cy + 32, reticleColor);
				drawCornerBrackets(gfx, cx - 6, cy - 6, 12, 12, 3, reticleColor);

				// Top hull-relative azimuth bar showing cab-exclusion hazard zone & current pod yaw caret.
				CabExclusionZoneDef cabZone = (spec != null && spec.indirectFire() != null)
					? spec.indirectFire().cabExclusionZone()
					: null;
				boolean cabHazard = curr != null && (curr.extFlags() & Sector0Flags.EXT_FLAG_CAB_HAZARD) != 0;
				float relYawDeg = curr != null && Float.isFinite(curr.turretYawRad())
					? (float) wrapDegrees(Math.toDegrees(-curr.turretYawRad()))
					: 0.0f;
				int tapeHalfW = 54;
				int tapeY = cy - 42;
				gfx.horizontalLine(cx - tapeHalfW, cx + tapeHalfW, tapeY, withAlpha(reticleColor, 0.75f));
				if (cabZone != null && cabZone.yawHalfDeg() > 0.5f) {
					int hazHalfPx = Math.max(4, Math.round(Math.clamp(cabZone.yawHalfDeg() / 90.0f, 0.0f, 1.0f) * tapeHalfW));
					int hazCol = cabHazard ? 0xCCEE3838 : 0x66E86438;
					gfx.fill(cx - hazHalfPx, tapeY - 2, cx + hazHalfPx + 1, tapeY + 3, hazCol);
				}
				int yawCaretX = Math.clamp(cx + Math.round((relYawDeg / 90.0f) * tapeHalfW), cx - tapeHalfW, cx + tapeHalfW);
				gfx.verticalLine(yawCaretX, tapeY - 5, tapeY + 4, cabHazard ? COLOR_ALERT : COLOR_READY);

				boolean inCabArc = cabZone != null && Math.abs(relYawDeg) <= cabZone.yawHalfDeg();
				drawElevationScale(
					gfx, font, cx + 64, cy, 34, pitchDeg, minPitchDeg, maxPitchDeg,
					reticleColor, false, inCabArc ? cabZone.minPitchDeg() : Float.NaN
				);

				// Live direct-sight convergence ring + cardinal ticks + Russian readiness percentage.
				float bloomNorm = Math.clamp(
					(mlrsDirectBloom - MLRS_BLOOM_MIN) / (MLRS_BLOOM_MAX - MLRS_BLOOM_MIN), 0.0f, 1.0f
				);
				int convergePct = Math.clamp(Math.round((1.0f - bloomNorm) * 100.0f), 0, 100);
				float ringR = MLRS_CONVERGE_MIN_R_PX + bloomNorm * (MLRS_CONVERGE_MAX_R_PX - MLRS_CONVERGE_MIN_R_PX);
				int convCol = convergePct >= 98 ? COLOR_READY : (convergePct >= 65 ? COLOR_WARN : COLOR_ORANGE);
				int ringCol = withAlpha(convCol, 0.90f);
				drawPixelCurve(gfx, sampleArcPixels(cx, cy, ringR, -90.0f, 270.0f), ringCol, true);
				int ir = Math.round(ringR);
				gfx.verticalLine(cx, cy - ir - 4, cy - ir + 2, ringCol);
				gfx.verticalLine(cx, cy + ir - 2, cy + ir + 4, ringCol);
				gfx.horizontalLine(cx - ir - 4, cx - ir + 2, cy, ringCol);
				gfx.horizontalLine(cx + ir - 2, cx + ir + 4, cy, ringCol);

				if (cabHazard) {
					gfx.centeredText(font, "ЗОНА КАБИНЫ", cx, cy + 38, COLOR_ALERT);
				}
				String convTxt = "СВЕДЕНИЕ " + convergePct + "%";
				int convW = font.width(convTxt) + 8;
				int convY = Math.max(50, cy - 60);
				gfx.fill(cx - convW / 2, convY - 1, cx + convW / 2, convY + 10, PILL_BG);
				gfx.centeredText(font, convTxt, cx, convY + 1, convCol);
				return;
			}
		}

		int lastLabelY = cy + 2;
		for (int i = 0; i < RANGE_LADDER_METERS.length; i++) {
			int rangeM = RANGE_LADDER_METERS[i];
			int dropPx = Math.round(BallisticReticleMath.dropPixels(rangeM, muzzleVel, dragCoeff, fovDeg, screenH));
			int ty = cy + dropPx;
			if (dropPx < 6 || ty > ladderBottom - 2) {
				continue;
			}
			if (style == ReticleStyle.RU_TSHSM || style == ReticleStyle.RU_ARTILLERY) {
				drawChevron(gfx, cx, ty, 3, reticleColor);
			} else {
				gfx.horizontalLine(cx - 5, cx + 5, ty, reticleColor);
			}
			if (ty - lastLabelY >= 9) {
				String tag = Integer.toString(rangeM / 100);
				int lx = (style == ReticleStyle.NATO_LEOPARD)
					? cx - 8 - font.width(tag)
					: ((i & 1) == 0 ? cx + 8 : cx - 8 - font.width(tag));
				gfx.text(font, tag, lx, ty - 4, reticleColor);
				lastLabelY = ty;
			}
		}
	}

	private static void drawElevationScale(
		GuiGraphicsExtractor gfx,
		Font font,
		int sx,
		int cy,
		int halfH,
		float pitchDeg,
		float minPitchDeg,
		float maxPitchDeg,
		int color,
		boolean ticksLeft,
		float hazardBelowDeg
	) {
		int topY = cy - halfH;
		int botY = cy + halfH;
		gfx.verticalLine(sx, topY, botY, withAlpha(color, 0.8f));
		float span = Math.max(10.0f, maxPitchDeg - minPitchDeg);
		int tickSign = ticksLeft ? -1 : 1;
		for (int i = 0; i <= 4; i++) {
			int ty = botY - Math.round((halfH * 2.0f) * (i / 4.0f));
			int x0 = Math.min(sx, sx + tickSign * 4);
			int x1 = Math.max(sx, sx + tickSign * 4);
			gfx.horizontalLine(x0, x1, ty, color);
		}
		if (Float.isFinite(hazardBelowDeg) && hazardBelowDeg > minPitchDeg) {
			float hazFrac = Math.clamp((hazardBelowDeg - minPitchDeg) / span, 0.0f, 1.0f);
			int hazTopY = botY - Math.round(hazFrac * (halfH * 2.0f));
			gfx.fill(sx - 1, hazTopY, sx + 2, botY + 1, 0xAAE83838);
		}
		float frac = Math.clamp((pitchDeg - minPitchDeg) / span, 0.0f, 1.0f);
		int py = botY - Math.round(frac * (halfH * 2.0f));
		int px0 = Math.min(sx, sx + tickSign * 7);
		int px1 = Math.max(sx, sx + tickSign * 7);
		gfx.horizontalLine(px0, px1, py, TEXT_BRIGHT);
		String elTxt = String.format(Locale.ROOT, "%+.0f\u00B0", pitchDeg);
		int tx = ticksLeft ? (sx - 10 - font.width(elTxt)) : (sx + 10);
		gfx.text(font, elTxt, tx, py - 4, color);
	}

	private static void drawChevron(GuiGraphicsExtractor gfx, int cx, int tipY, int size, int color) {
		gfx.fill(cx, tipY, cx + 1, tipY + 1, color);
		for (int d = 1; d <= size; d++) {
			gfx.fill(cx - d, tipY + d, cx - d + 1, tipY + d + 1, color);
			gfx.fill(cx + d, tipY + d, cx + d + 1, tipY + d + 1, color);
		}
	}

	private static void renderDualReticle(
		GuiGraphicsExtractor gfx,
		Minecraft client,
		Camera cam,
		Matrix4f viewProj,
		InterpolatedVehiclePose interp,
		WeaponDef weapon,
		VehicleState curr,
		OpticsState optics,
		HudRect reticleRect,
		ArmorPenetrationPreview.PreviewResult penPreview,
		float fovDeg,
		int screenW,
		int screenH
	) {
		if (reticleRect != null) {
			recordQaHudRect(reticleRect);
		}

		// Track reload completion for brief green ready-pulse feedback
		float reload = Math.clamp(curr.reloadProgress(), 0.0f, 1.0f);
		long nowMs = System.currentTimeMillis();
		if (lastObservedReload < 0.995f && reload >= 0.999f) {
			readyPulseUntilMs = nowMs + 450L;
		}
		lastObservedReload = reload;
		boolean readyPulse = nowMs < readyPulseUntilMs;

		Vec3 camPos = cam.position();
		Vector3fc fwd = cam.forwardVector();
		Vec3 dir = new Vec3(fwd.x(), fwd.y(), fwd.z());
		if (dir.lengthSqr() < 1e-8) {
			dir = new Vec3(0.0, 0.0, -1.0);
		} else {
			dir = dir.normalize();
		}
		Vec3 rayEnd = camPos.add(dir.scale(VehicleInputController.MAX_AIM_DISTANCE_M));
		BlockHitResult hit = client.level.clip(
			new ClipContext(camPos, rayEnd, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, client.player)
		);
		Vec3 desiredWorld = hit.getType() != HitResult.Type.MISS ? hit.getLocation() : rayEnd;

		int cx = screenW / 2;
		int cy = screenH / 2;
		boolean mainWeapon = weapon != null && weapon.role().isPrimary();
		boolean disabled = mainWeapon
			&& (curr.flags() & (Sector0Flags.FLAG_BREECH_DISABLED | Sector0Flags.FLAG_TURRET_RING_DISABLED)) != 0;
		boolean swapping = mainWeapon && curr.crewSwapTimerS().isPresent();
		int reloadColor = reloadArcColor(reload, disabled, swapping);

		if (!optics.firstPersonOptics()) {
			// Outer War Thunder broken/segmented mouse-aim circle
			Vector3f camRelDesired = new Vector3f(
				(float) (desiredWorld.x - camPos.x),
				(float) (desiredWorld.y - camPos.y),
				(float) (desiredWorld.z - camPos.z)
			);
			var desiredScreen = BallisticReticleMath.projectWorldToScreen(camRelDesired, viewProj, screenW, screenH);
			int rx = desiredScreen.isPresent() ? Math.round(desiredScreen.get()[0]) : cx;
			int ry = desiredScreen.isPresent() ? Math.round(desiredScreen.get()[1]) : cy;
			drawPixelCurve(gfx, sampleSegmentedCirclePixels(rx, ry, OUTER_RETICLE_RADIUS_PX), 0xEEF4FAFF, true);
			// Crisp center aim dot with dark shadow halo
			gfx.fill(rx - 1, ry - 1, rx + 2, ry + 2, SHADOW_STROKE);
			gfx.fill(rx, ry, rx + 1, ry + 1, 0xFFF5FAFF);
		} else if (optics.isBoresightCoupledOptic()) {
			// In 1st-person boresight sight, draw radial reload arc around center cross + white segmented mouse-lead ring.
			drawReloadArcIndicator(gfx, cx, cy, 13.0f, reload, reloadColor, readyPulse, disabled || swapping);
			int[] leadPx = projectGunnerLeadPixels(
				optics.gunnerLeadYawDeg(),
				optics.gunnerLeadPitchDeg(),
				fovDeg,
				screenW,
				screenH
			);
			drawPixelCurve(gfx, sampleSegmentedCirclePixels(leadPx[0], leadPx[1], 8.0f), 0xEEF4FAFF, true);
			gfx.fill(leadPx[0], leadPx[1], leadPx[0] + 1, leadPx[1] + 1, 0xFFF5FAFF);
			return;
		}

		if (weapon == null) {
			return;
		}
		double[] muzzle = interp.toWorldPoint(weapon.parentBone(), weapon.muzzlePos(), 1.8f);
		float[] barrelDir = interp.toWorldDirection(weapon.parentBone(), weapon.muzzleDir());
		double dx = desiredWorld.x - muzzle[0];
		double dy = desiredWorld.y - muzzle[1];
		double dz = desiredWorld.z - muzzle[2];
		double aimDist = Math.clamp(Math.sqrt(dx * dx + dy * dy + dz * dz), 5.0, VehicleInputController.MAX_AIM_DISTANCE_M);

		// Real barrel occlusion raycast from muzzle so obstacles snap the inner gun circle accurately.
		Vec3 muzzleVec = new Vec3(muzzle[0], muzzle[1], muzzle[2]);
		Vec3 barrelDirVec = new Vec3(barrelDir[0], barrelDir[1], barrelDir[2]);
		double clipDist = Math.min(aimDist, 320.0);
		Vec3 clipEnd = muzzleVec.add(barrelDirVec.scale(clipDist));
		BlockHitResult barrelHit = client.level.clip(
			new ClipContext(muzzleVec, clipEnd, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, client.player)
		);
		boolean occluded = false;
		Vec3 barrelTarget;
		if (barrelHit.getType() != HitResult.Type.MISS) {
			barrelTarget = barrelHit.getLocation();
			occluded = barrelTarget.distanceTo(muzzleVec) < aimDist - 1.5;
		} else {
			barrelTarget = muzzleVec.add(barrelDirVec.scale(aimDist));
		}

		Vector3f camRelBarrel = new Vector3f(
			(float) (barrelTarget.x - camPos.x),
			(float) (barrelTarget.y - camPos.y),
			(float) (barrelTarget.z - camPos.z)
		);
		var barrelScreen = BallisticReticleMath.projectWorldToScreen(camRelBarrel, viewProj, screenW, screenH);
		if (barrelScreen.isEmpty()) {
			return;
		}
		int gx = Math.round(barrelScreen.get()[0]);
		int gy = Math.round(barrelScreen.get()[1]);
		if (gx < -16 || gx > screenW + 16 || gy < -16 || gy > screenH + 16) {
			return;
		}

		// Inner segmented lagging gun circle (tinted subtly toward penetration verdict when aimed at an alive enemy tank)
		boolean hasPenVerdict = !disabled && !occluded && penPreview != null
			&& penPreview.verdict() != ArmorPenetrationPreview.PenVerdict.NONE;
		int penColor = hasPenVerdict
			? ArmorPenetrationPreview.colorForVerdict(penPreview.verdict(), COLOR_READY)
			: COLOR_READY;
		int innerRingColor = hasPenVerdict
			? withAlpha(penColor, 0.90f)
			: (occluded ? 0xD8F2BE38 : (reload >= 0.999f && !disabled && !swapping ? 0xC8D8EEF6 : 0x8090A4B0));
		drawPixelCurve(gfx, sampleSegmentedCirclePixels(gx, gy, INNER_RETICLE_RADIUS_PX), innerRingColor, true);

		// Radial circular reload arc around inner gun circle
		drawReloadArcIndicator(gfx, gx, gy, RELOAD_ARC_RADIUS_PX, reload, reloadColor, readyPulse, disabled || swapping);

		// Crisp inner center cross pip colored by War Thunder penetration verdict (Green / Yellow / Red)
		if (hasPenVerdict) {
			drawPenetrationCrossPip(gfx, gx, gy, penColor);
		} else {
			int pipColor = disabled ? COLOR_ALERT : (occluded ? COLOR_WARN : (reload >= 0.999f && !swapping ? COLOR_READY : reloadColor));
			gfx.horizontalLine(gx - 4, gx - 2, gy, pipColor);
			gfx.horizontalLine(gx + 2, gx + 4, gy, pipColor);
			gfx.verticalLine(gx, gy - 4, gy - 2, pipColor);
			gfx.verticalLine(gx, gy + 2, gy + 4, pipColor);
			gfx.fill(gx, gy, gx + 1, gy + 1, pipColor);
		}
	}

	private static void drawPenetrationCrossPip(GuiGraphicsExtractor gfx, int cx, int cy, int color) {
		gfx.horizontalLine(cx - 5, cx - 1, cy - 1, SHADOW_STROKE);
		gfx.horizontalLine(cx - 5, cx - 1, cy + 1, SHADOW_STROKE);
		gfx.horizontalLine(cx + 1, cx + 5, cy - 1, SHADOW_STROKE);
		gfx.horizontalLine(cx + 1, cx + 5, cy + 1, SHADOW_STROKE);
		gfx.verticalLine(cx - 1, cy - 5, cy - 1, SHADOW_STROKE);
		gfx.verticalLine(cx + 1, cy - 5, cy - 1, SHADOW_STROKE);
		gfx.verticalLine(cx - 1, cy + 1, cy + 5, SHADOW_STROKE);
		gfx.verticalLine(cx + 1, cy + 1, cy + 5, SHADOW_STROKE);
		gfx.horizontalLine(cx - 5, cx - 2, cy, color);
		gfx.horizontalLine(cx + 2, cx + 5, cy, color);
		gfx.verticalLine(cx, cy - 5, cy - 2, color);
		gfx.verticalLine(cx, cy + 2, cy + 5, color);
		gfx.fill(cx, cy, cx + 1, cy + 1, color);
	}

	private static void drawReloadArcIndicator(
		GuiGraphicsExtractor gfx,
		int cx,
		int cy,
		float radius,
		float reload,
		int reloadColor,
		boolean readyPulse,
		boolean fault
	) {
		if (fault) {
			drawPixelCurve(gfx, sampleArcPixels(cx, cy, radius, -90.0f, 270.0f), withAlpha(reloadColor, 0.85f), true);
			return;
		}
		if (reload >= 0.999f) {
			int ringColor = readyPulse ? 0xFF56F274 : withAlpha(COLOR_READY, 0.42f);
			drawPixelCurve(gfx, sampleArcPixels(cx, cy, radius, -90.0f, 270.0f), ringColor, readyPulse);
			return;
		}
		// Subtle dim track + active progress arc sweeping clockwise from 12 o'clock
		drawPixelCurve(gfx, sampleArcPixels(cx, cy, radius, -90.0f, 270.0f), 0x3810161C, false);
		drawPixelCurve(gfx, sampleReloadArcPixels(cx, cy, radius, reload), reloadColor, true);
	}

	private static void renderCompass(
		GuiGraphicsExtractor gfx,
		Font font,
		Camera cam,
		InterpolatedVehiclePose interp,
		HudRect rect
	) {
		if (rect == null) {
			return;
		}
		recordQaHudRect(rect);

		Vector3fc camFwd = cam.forwardVector();
		double lookDeg = headingDegrees(camFwd.x(), camFwd.z());
		Vector3f hullFwd = interp.chassisRot().transform(new Vector3f(0.0f, 0.0f, -1.0f));
		double hullDeg = headingDegrees(hullFwd.x, hullFwd.z);

		int x0 = rect.x();
		int y0 = rect.y();
		int barW = rect.w();
		int ribbonH = 12;
		int cx = x0 + barW / 2;

		// Frameless translucent hairline ribbon (no bulky opaque box)
		gfx.fill(x0, y0, x0 + barW, y0 + ribbonH, 0x34080D12);
		gfx.horizontalLine(x0, x0 + barW - 1, y0 + ribbonH, HAIRLINE_MUTED);

		double pxPerDeg = barW / 120.0;
		int compassLeft = x0 + 2;
		int compassRight = x0 + barW - 2;
		gfx.enableScissor(compassLeft, y0, compassRight, y0 + ribbonH + 1);
		for (int deg = 0; deg < 360; deg += 15) {
			double delta = wrapDegrees(deg - lookDeg);
			if (Math.abs(delta) > 65.0) {
				continue;
			}
			int tx = cx + (int) Math.round(delta * pxPerDeg);
			boolean major = (deg % 45) == 0;
			if (tx >= compassLeft + 1 && tx <= compassRight - 1) {
				gfx.verticalLine(tx, y0, y0 + (major ? 3 : 2), major ? TEXT_BRIGHT : TEXT_MUTED);
			}
			if (major) {
				String label = cardinalLabel(deg);
				int labelW = font.width(label);
				int labelX = tx - labelW / 2;
				if (fitsInsideCompass(labelX, labelW, compassLeft, compassRight)) {
					gfx.text(font, label, labelX, y0 + 3, deg == 0 ? COLOR_WARN : TEXT_BRIGHT);
				}
			}
		}

		// Hull-facing cyan chevron along bottom edge of ribbon
		double hullDelta = wrapDegrees(hullDeg - lookDeg);
		int hx = Math.clamp(cx + (int) Math.round(hullDelta * pxPerDeg), x0 + 4, x0 + barW - 5);
		gfx.fill(hx - 2, y0 + ribbonH - 1, hx + 3, y0 + ribbonH + 1, COLOR_CYAN);
		gfx.fill(hx - 1, y0 + ribbonH - 3, hx + 2, y0 + ribbonH - 1, COLOR_CYAN);
		gfx.disableScissor();

		// Center lubber needle + compact digital heading pill cleanly beneath (y = 18..27)
		gfx.verticalLine(cx, y0, y0 + 3, COLOR_READY);
		String hdg = String.format(Locale.ROOT, "%03d", Math.floorMod((int) Math.round(lookDeg), 360));
		int pillW = font.width(hdg) + 6;
		int pillY = y0 + ribbonH + 2;
		gfx.fill(cx - pillW / 2, pillY, cx + pillW / 2, pillY + 9, PILL_BG);
		gfx.centeredText(font, hdg, cx, pillY + 1, TEXT_BRIGHT);
	}

	private static void renderHologramAndTelemetry(
		GuiGraphicsExtractor gfx,
		Font font,
		Camera cam,
		VehicleAssets va,
		InterpolatedVehiclePose interp,
		SeatDef seatDef,
		VehicleState curr,
		HudRect holoRect,
		HudRect telRect
	) {
		HudIconAtlas.ensureUploaded();
		int flags = curr.flags();
		int crewMask = curr.tick() == 0 && curr.crewAliveMask() == 0 ? 0b1111 : curr.crewAliveMask();
		int aliveCount = Integer.bitCount(crewMask & 0xF);

		if (holoRect != null) {
			recordQaHudRect(holoRect);

			int hx = holoRect.x();
			int hy = holoRect.y();
			int hw = holoRect.w();
			int hh = holoRect.h();

			// Frameless ultra-soft War Thunder radial shadow vignette (3 feather bands, zero hard edge)
			int r = Math.min(hw, hh) / 2;
			int cx = hx + hw / 2;
			int cy = hy + hh / 2;
			drawSoftCircleBackdrop(gfx, cx, cy, r - 1, 0x18060A0E);
			drawSoftCircleBackdrop(gfx, cx, cy, Math.round(r * 0.80f), 0x1C080D12);
			drawSoftCircleBackdrop(gfx, cx, cy, Math.round(r * 0.56f), 0x180A1016);

			// Rotate hull relative to camera look direction so hull angling ("diamond/ромб") & turret match WT!
			Vector3fc camFwd = cam.forwardVector();
			double camAzRad = Math.atan2(camFwd.x(), -camFwd.z());
			Vector3f hullFwd = interp.chassisRot().transform(new Vector3f(0.0f, 0.0f, -1.0f));
			double hullAzRad = Math.atan2(hullFwd.x, -hullFwd.z);
			float viewYawRad = (float) -(hullAzRad - camAzRad);
			float viewPitchRad = 0.76f; // ~43.5 deg high 3/4 isometric War Thunder view

			VehicleSpec spec = va.spec();
			Map<String, ModuleVisualState> visualStates = buildLiveModuleVisualStates(
				spec, curr.moduleHealth(), flags, curr.extFlags(), crewMask
			);
			DamageVisualTier leftTrackTier = resolveLiveTrackTier("left_track", curr.moduleHealth());
			DamageVisualTier rightTrackTier = resolveLiveTrackTier("right_track", curr.moduleHealth());

			float unitsPerMeter = Float.isFinite(spec.unitsPerMeter()) && spec.unitsPerMeter() > 0.0f
				? spec.unitsPerMeter()
				: 16.0f;
			float wheelStepU = 0.025f * unitsPerMeter;
			float qViewYawRad = VehicleXRayPipRenderer.quantizeAngleRad(viewYawRad, 2.0f);
			int viewYawBucket = Math.round((float) Math.toDegrees(viewYawRad) * 0.5f);
			int turretYawBucket = Math.round((float) Math.toDegrees(curr.turretYawRad()));
			int turretPitchBucket = Math.round((float) Math.toDegrees(curr.turretPitchRad()));
			int rcwsYawBucket = Math.round((float) Math.toDegrees(curr.rcwsYawRad()) * 0.5f);
			int rcwsPitchBucket = Math.round((float) Math.toDegrees(curr.rcwsPitchRad()) * 0.5f);
			int deployBucket = Math.round(curr.deployProgress() * 50.0f);
			int podReloadBucket = (curr.extFlags() & Sector0Flags.EXT_FLAG_POD_RELOADING) != 0
				? Math.round(curr.podReloadProgress() * 50.0f)
				: 0;
			int steerBucket = Math.round((float) Math.toDegrees(curr.steerAngleRad()) * 0.5f);
			Matrix4f doorMat = interp.hullBones().get("door_left");
			int doorBucket = doorMat != null ? Math.round(doorMat.m00() * 20.0f) : 0;
			int leftTrackBucket = Math.round(interp.leftTrackDist() * 2.0f);
			int rightTrackBucket = Math.round(interp.rightTrackDist() * 2.0f);
			int[] leftWheelBuckets = quantizeWheelBuckets(interp.leftOffsets(), wheelStepU);
			int[] rightWheelBuckets = quantizeWheelBuckets(interp.rightOffsets(), wheelStepU);
			boolean turretDetached = (flags & Sector0Flags.FLAG_TURRET_DETACHED) != 0;

			OwnHologramCacheKey cacheKey = new OwnHologramCacheKey(
				spec.id(), viewYawBucket, turretYawBucket, turretPitchBucket,
				rcwsYawBucket, rcwsPitchBucket, deployBucket, podReloadBucket,
				steerBucket, doorBucket, leftTrackBucket, rightTrackBucket,
				leftWheelBuckets, rightWheelBuckets, curr.bustleAmmoCount(), curr.hullAmmoCount(),
				turretDetached, leftTrackTier, rightTrackTier, visualStates
			);
			SceneData scene;
			if (cacheKey.equals(lastOwnHologramKey) && lastOwnHologramScene != null) {
				scene = lastOwnHologramScene;
			} else {
				Map<String, DamageVisualTier> boneDamageTiers = VehicleXRayPipRenderer.buildModuleBoneDamageTiers(spec, visualStates);
				List<InternalBox> internalBoxes = VehicleXRay3DMeshBuilder.buildInternalModules(
					spec, interp.hullBones(), visualStates,
					curr.bustleAmmoCount(), curr.hullAmmoCount(), false
				);
				ModelBounds bounds = VehicleXRay3DMeshBuilder.computeModelBounds(va.geo(), spec, interp.hullBones());
				scene = new SceneData(
					va,
					interp.hullBones(),
					VehicleXRayPipRenderer.quantizeOffsets(interp.leftOffsets(), wheelStepU),
					VehicleXRayPipRenderer.quantizeOffsets(interp.rightOffsets(), wheelStepU),
					VehicleXRayPipRenderer.quantizeStep(interp.leftTrackDist(), 0.5f),
					VehicleXRayPipRenderer.quantizeStep(interp.rightTrackDist(), 0.5f),
					bounds,
					internalBoxes,
					leftTrackTier,
					rightTrackTier,
					qViewYawRad,
					viewPitchRad,
					1.0f,
					false,
					null,
					boneDamageTiers
				);
				lastOwnHologramKey = cacheKey;
				lastOwnHologramScene = scene;
			}
			float pipScale = (Math.min(hw, hh) * 0.50f) / Math.max(2.6f, scene.bounds().radiusM());
			gfx.guiRenderState.addPicturesInPictureState(
				new OwnTankHologramState(scene, hx, hy, hx + hw, hy + hh, pipScale, null)
			);

			// War Thunder bottom-left crew helmet icon + live crew count inside hologram corner
			int crewIconColor = aliveCount >= 3 ? 0xFFEAF2F8 : (aliveCount >= 2 ? COLOR_WARN : COLOR_ALERT);
			drawActionIcon(gfx, ActionIcon.CREW_HELMET, hx + 2, hy + hh - 13, 12, crewIconColor);
			gfx.text(font, Integer.toString(aliveCount), hx + 15, hy + hh - 11, crewIconColor);

			// Pulsing FIRE / BLOWOUT / REPAIRING badge inside hologram corner (zero extra HudRect).
			boolean fire = (flags & Sector0Flags.FLAG_FIRE_ACTIVE) != 0;
			boolean blowout = (flags & Sector0Flags.FLAG_BLOWOUT_VENTING) != 0;
			boolean repairing = (flags & Sector0Flags.FLAG_REPAIRING) != 0;
			if (fire || blowout) {
				float pulse = 0.65f + 0.35f * (float) Math.sin(System.currentTimeMillis() * 0.012);
				String alert = fire ? "ПОЖАР" : "ВЫШИБ.";
				int baseColor = fire ? COLOR_ALERT : COLOR_WARN;
				int aw = font.width(alert) + 6;
				gfx.fill(hx, hy, hx + aw, hy + 10, withAlpha(0xCC240808, pulse));
				gfx.text(font, alert, hx + 3, hy + 1, withAlpha(baseColor, pulse));
			} else if (repairing) {
				float prog = Math.clamp(curr.repairProgress(), 0.0f, 1.0f);
				String repTxt = "РЕМ " + Math.round(prog * 100.0f) + "%";
				int rw = Math.min(hw, Math.max(font.width(repTxt) + 6, 48));
				gfx.fill(hx, hy, hx + rw, hy + 11, 0xCC161C22);
				gfx.fill(hx, hy + 9, hx + Math.round(rw * prog), hy + 11, COLOR_WARN);
				gfx.text(font, repTxt, hx + 3, hy + 1, COLOR_WARN);
			}
		}

		if (telRect != null) {
			recordQaHudRect(telRect);
			float[] vel = curr.vel();
			int kmh = Math.round((float) Math.hypot(vel[0], vel[2]) * 3.6f);
			String gearStr = formatGear(curr.gear());
			int rpm = Math.round(curr.engineRpm());

			int x = telRect.x();
			int y1 = telRect.y();
			int y2 = telRect.y() + 10;

			// Line 1: 42 КМ/Ч · П4 · 2150 ОБ/М (shadowed, frameless)
			String spd = kmh + " КМ/Ч";
			gfx.text(font, spd, x, y1, TEXT_BRIGHT);
			int cursor = x + font.width(spd);
			String sep = " \u00B7 ";
			gfx.text(font, sep, cursor, y1, TEXT_DIM);
			cursor += font.width(sep);
			gfx.text(font, gearStr, cursor, y1, COLOR_CYAN);
			cursor += font.width(gearStr);
			if (telRect.w() >= 120) {
				gfx.text(font, sep, cursor, y1, TEXT_DIM);
				cursor += font.width(sep);
				gfx.text(font, rpm + " ОБ/М", cursor, y1, TEXT_MUTED);
			}

			// Line 2: Seat tag (plus crew-swap timer when active; live crew count sits on hologram helmet icon)
			String seatTag = formatCompactSeatLabel(seatDef);
			gfx.text(font, seatTag, x, y2, COLOR_CYAN);
			if (curr.crewSwapTimerS().isPresent()) {
				int c2 = x + font.width(seatTag) + 4;
				gfx.text(font, String.format(Locale.ROOT, "ПЕРЕС. %.1fс", curr.crewSwapTimerS().get()), c2, y2, COLOR_WARN);
			}
		}
	}

	private static void renderWeaponBar(
		GuiGraphicsExtractor gfx,
		Font font,
		VehicleSpec spec,
		WeaponDef activeWeapon,
		VehicleState curr,
		OpticsState optics,
		HudRect rect
	) {
		if (rect == null) {
			return;
		}
		HudIconAtlas.ensureUploaded();
		recordQaHudRect(rect);

		int flags = curr.flags();
		int totalAmmo = curr.bustleAmmoCount() + curr.hullAmmoCount();
		float reload = Math.clamp(curr.reloadProgress(), 0.0f, 1.0f);
		boolean breechDmg = (flags & Sector0Flags.FLAG_BREECH_DISABLED) != 0;
		boolean barrelRupt = (flags & Sector0Flags.FLAG_BARREL_RUPTURED) != 0;
		boolean gunFault = breechDmg || barrelRupt;
		boolean crewSwapping = curr.crewSwapTimerS().isPresent();
		boolean compact = rect.h() < 32;

		List<String> ammoIds;
		if (activeWeapon != null && !activeWeapon.ammoIds().isEmpty()) {
			ammoIds = activeWeapon.ammoIds();
		} else {
			List<String> nonBullet = new ArrayList<>();
			for (ShellDef s : spec.shells()) {
				if (s.kind() != ShellKind.BULLET) {
					nonBullet.add(s.id());
				}
			}
			ammoIds = nonBullet;
		}
		int slotCount = ammoIds.isEmpty() ? 0 : resolveWeaponSlotCount(ammoIds);
		int selectedSlot = slotCount > 0 ? Math.clamp(curr.selectedAmmoSlot(), 0, slotCount - 1) : 0;
		int loadedSlot = slotCount > 0 ? Math.clamp(curr.loadedAmmoSlot(), 0, slotCount - 1) : 0;

		int x = rect.x();
		int y = rect.y();
		int h = rect.h();
		int rightEdge = rect.x() + rect.w();
		int slotW = compact ? 26 : (slotCount == 1 ? 42 : (slotCount >= 4 ? 32 : 36));
		int iconSz = compact ? 15 : 18;
		int keyBandH = compact ? 8 : 9;

		boolean isRcws = activeWeapon != null && activeWeapon.role() == WeaponRole.RCWS_MG;
		if (isRcws) {
			int rcwsW = compact ? 52 : 62;
			int rcwsIdx = findWeaponIndexByRole(spec, WeaponRole.RCWS_MG);
			int mag = rcwsIdx >= 0 && rcwsIdx < curr.mgMagAmmo().length ? curr.mgMagAmmo()[rcwsIdx] : 100;
			int res = rcwsIdx >= 0 && rcwsIdx < curr.mgReserveAmmo().length ? curr.mgReserveAmmo()[rcwsIdx] : 400;
			float mgRld = rcwsIdx >= 0 && rcwsIdx < curr.mgReloadProgress().length ? curr.mgReloadProgress()[rcwsIdx] : 0.0f;
			String cntTxt = formatMgCounter(mag, res, mgRld);
			boolean reloadingMg = mgRld > 0.001f && mgRld < 0.999f;
			if (x + rcwsW <= rightEdge) {
				drawActionSlotFrame(gfx, x, y, rcwsW, h, keyBandH, true, mag == 0 && res == 0, reloadingMg ? mgRld : 1.0f, reloadingMg ? COLOR_WARN : COLOR_READY);
				gfx.centeredText(font, formatRcwsCaliberHeader(spec, activeWeapon), x + rcwsW / 2, y + 1, TEXT_BRIGHT);
				drawActionIcon(gfx, ActionIcon.BULLET, x + (rcwsW - iconSz) / 2, y + keyBandH + Math.max(0, (h - keyBandH - iconSz) / 2 - 2), iconSz, 0xFFFFFFFF);
				gfx.text(font, cntTxt, x + rcwsW - font.width(cntTxt) - 2, y + h - 9, reloadingMg ? COLOR_WARN : (mag == 0 ? COLOR_ALERT : COLOR_READY));
				x += rcwsW + 2;
			}
		} else {
			// Dynamic 1..4 War Thunder pictorial shell slots: green loaded border + amber [NEXT] queue badge + per-slot counts!
			for (int i = 0; i < slotCount; i++) {
				if (x + slotW > rightEdge) {
					break;
				}
				boolean loaded = i == loadedSlot || slotCount == 1;
				boolean queuedNext = isNextQueuedSlot(loadedSlot, selectedSlot, i);
				int slotAmmo = formatPerSlotCount(curr.perSlotAmmo(), i, totalAmmo);
				String shellId = ammoIds.get(i);
				ShellKind shellKind = spec.findShell(shellId).map(ShellDef::kind).orElseGet(() -> {
					ShellKind guessed = guessShellKind(shellId);
					return guessed != null ? guessed : ShellKind.APFSDS;
				});
				ActionIcon icon = ActionIcon.forShellKind(shellKind);
				int barCol = reloadArcColor(reload, gunFault, crewSwapping);

				drawActionSlotFrame(
					gfx, x, y, slotW, h, keyBandH,
					loaded, gunFault && loaded,
					loaded ? reload : 1.0f,
					barCol,
					loaded ? COLOR_READY : (queuedNext ? COLOR_WARN : 0)
				);

				String chip = microShellLabel(shellKind);
				String fullHdr = (i + 1) + " " + chip;
				String hdr;
				if (compact) {
					hdr = Integer.toString(i + 1);
				} else if (font.width(fullHdr) <= slotW - 2) {
					hdr = fullHdr;
				} else if (font.width(chip) <= slotW - 2) {
					hdr = chip;
				} else {
					hdr = Integer.toString(i + 1);
				}
				gfx.centeredText(font, hdr, x + slotW / 2, y + 1, loaded ? TEXT_BRIGHT : (queuedNext ? COLOR_WARN : TEXT_MUTED));

				int iconX = x + (slotW - iconSz) / 2;
				int iconY = y + keyBandH + Math.max(0, (h - keyBandH - iconSz) / 2 - 2);
				int iconTint = loaded
					? (slotAmmo == 0 ? 0x88FF7070 : 0xFFFFFFFF)
					: (slotAmmo == 0 ? 0x55888888 : (queuedNext ? 0xE8FFE8A0 : 0xB8DCE6EE));
				drawActionIcon(gfx, icon, iconX, iconY, iconSz, iconTint);

				if (queuedNext) {
					gfx.text(font, "СЛЕД", x + 2, y + keyBandH + 1, COLOR_WARN);
				}

				String countTxt = (gunFault && loaded)
					? (barrelRupt ? "РАЗР" : "ПОВР")
					: Integer.toString(slotAmmo);
				int countColor = (gunFault && loaded)
					? COLOR_ALERT
					: (slotAmmo == 0 ? COLOR_ALERT : (slotAmmo <= 4 ? COLOR_WARN : (loaded ? TEXT_BRIGHT : TEXT_MUTED)));
				int cw = font.width(countTxt);
				gfx.text(font, countTxt, x + slotW - cw - 2, y + h - 9, countColor);
				x += slotW + 2;
			}

			// Compact Roof/RCWS MG belt counter slot when available (coax barrel-side MG firing is disabled).
			int rcwsIdx = findWeaponIndexByRole(spec, WeaponRole.RCWS_MG);
			int mgSlotW = compact ? 36 : 48;
			if (rcwsIdx >= 0 && rcwsIdx < spec.weapons().size()
				&& spec.weapons().get(rcwsIdx).magCapacity() > 0
				&& rcwsIdx < curr.mgMagAmmo().length
				&& x + mgSlotW + 64 <= rightEdge) {
				int mag = curr.mgMagAmmo()[rcwsIdx];
				int res = rcwsIdx < curr.mgReserveAmmo().length ? curr.mgReserveAmmo()[rcwsIdx] : 0;
				float mgRld = rcwsIdx < curr.mgReloadProgress().length ? curr.mgReloadProgress()[rcwsIdx] : 0.0f;
				boolean reloadingMg = mgRld > 0.001f && mgRld < 0.999f;
				drawActionSlotFrame(
					gfx, x, y, mgSlotW, h, keyBandH,
					false, mag == 0 && res == 0,
					reloadingMg ? mgRld : 1.0f,
					reloadingMg ? COLOR_WARN : HAIRLINE_MUTED,
					reloadingMg ? COLOR_WARN : 0
				);
				String id = spec.weapons().get(rcwsIdx).id().toLowerCase(Locale.ROOT);
				String mgTag = id.contains("kord") ? "КОРД"
					: (id.contains("nsvt") ? "НСВТ"
					: (id.contains("dshk") ? "ДШК"
					: (id.contains("m2") || id.contains("crows") ? "M2HB" : "ДУМВ")));
				gfx.centeredText(font, mgTag, x + mgSlotW / 2, y + 1, reloadingMg ? COLOR_WARN : TEXT_MUTED);
				drawActionIcon(gfx, ActionIcon.BULLET, x + (mgSlotW - iconSz) / 2, y + keyBandH + Math.max(0, (h - keyBandH - iconSz) / 2 - 2), iconSz, mag > 0 ? 0xFFEAF2F8 : 0x66888888);
				String mgTxt = reloadingMg
					? Math.clamp(Math.round(mgRld * 100.0f), 1, 99) + "%"
					: (compact ? Integer.toString(mag) : formatMgCounter(mag, res, 0.0f));
				if (font.width(mgTxt) > mgSlotW - 4) {
					mgTxt = Integer.toString(mag);
				}
				gfx.text(font, mgTxt, x + mgSlotW - font.width(mgTxt) - 2, y + h - 9, reloadingMg ? COLOR_WARN : (mag == 0 ? COLOR_ALERT : TEXT_BRIGHT));
				if (reloadingMg) {
					int bw = Math.round(mgSlotW * Math.clamp(mgRld, 0.0f, 1.0f));
					gfx.fill(x, y + h - 2, x + bw, y + h, COLOR_WARN);
				}
				x += mgSlotW + 2;
			}
		}

		// Subtle vertical separator between weapons and consumables
		if (x + 4 < rightEdge) {
			gfx.verticalLine(x + 1, y + 3, y + h - 4, HAIRLINE_MUTED);
			x += 5;
		}

		// [G] Smoke Grenades pictorial square slot
		int utilW = compact ? 24 : 28;
		int smoke = curr.smokeCharges();
		if (x + utilW <= rightEdge) {
			drawActionSlotFrame(gfx, x, y, utilW, h, keyBandH, false, false, 1.0f, HAIRLINE_MUTED);
			gfx.centeredText(font, "G", x + utilW / 2, y + 1, smoke > 0 ? TEXT_MUTED : TEXT_DIM);
			int iconX = x + (utilW - iconSz) / 2;
			int iconY = y + keyBandH + Math.max(0, (h - keyBandH - iconSz) / 2 - 2);
			drawActionIcon(gfx, ActionIcon.SMOKE, iconX, iconY, iconSz, smoke > 0 ? 0xFFEAF2F8 : 0x55707C84);
			String sCnt = Integer.toString(smoke);
			gfx.text(font, sCnt, x + utilW - font.width(sCnt) - 2, y + h - 9, smoke > 0 ? TEXT_BRIGHT : TEXT_DIM);
			x += utilW + 2;
		}

		// [6] Fire Extinguisher (FPE) pictorial square slot (pulses crimson when on fire!)
		int fpe = curr.fpeCharges();
		boolean onFire = (flags & Sector0Flags.FLAG_FIRE_ACTIVE) != 0;
		if (x + utilW <= rightEdge) {
			drawActionSlotFrame(gfx, x, y, utilW, h, keyBandH, onFire, onFire, 1.0f, onFire ? COLOR_ALERT : HAIRLINE_MUTED);
			gfx.centeredText(font, "6", x + utilW / 2, y + 1, onFire ? COLOR_WARN : (fpe > 0 ? TEXT_MUTED : COLOR_ALERT));
			int iconX = x + (utilW - iconSz) / 2;
			int iconY = y + keyBandH + Math.max(0, (h - keyBandH - iconSz) / 2 - 2);
			drawActionIcon(gfx, ActionIcon.FPE, iconX, iconY, iconSz, fpe > 0 ? 0xFFFFFFFF : 0x55886060);
			String fCnt = Integer.toString(fpe);
			gfx.text(font, fCnt, x + utilW - font.width(fCnt) - 2, y + h - 9, fpe > 0 ? TEXT_BRIGHT : COLOR_ALERT);
			x += utilW + 5;
		}

		// Compact keybind & tactical status chips (T STAB, L LGT, H ESS, C HK, V LRF <m> [FCS], R REP)
		int remW = rightEdge - x;
		if (remW >= 24) {
			boolean stab = (flags & Sector0Flags.FLAG_STABILIZER) != 0;
			boolean lgt = (flags & Sector0Flags.FLAG_HEADLIGHTS) != 0;
			boolean ess = (flags & Sector0Flags.FLAG_ESS_ACTIVE) != 0;
			boolean hk = optics.isHunterKillerActive() || (flags & Sector0Flags.FLAG_HUNTER_KILLER) != 0;
			boolean repairing = (flags & Sector0Flags.FLAG_REPAIRING) != 0;
			boolean opticsDmg = (flags & Sector0Flags.FLAG_OPTICS_DAMAGED) != 0;
			int row1Y = y + (compact ? 3 : 5);
			int row2Y = y + (compact ? 15 : 19);

			int cx1 = x;
			cx1 = drawChipIfFits(gfx, font, cx1, row1Y, rightEdge, remW >= 54 ? "T СТАБ" : "СТБ", stab ? COLOR_READY : TEXT_DIM);
			cx1 = drawChipIfFits(gfx, font, cx1, row1Y, rightEdge, "L ФАРЫ", lgt ? COLOR_WARN : TEXT_DIM);
			if (spec.mobility().hasEss()) {
				cx1 = drawChipIfFits(gfx, font, cx1, row1Y, rightEdge, "H ТДА", ess ? 0xFFFFFFFF : TEXT_DIM);
			}
			if (OpticsState.hasHunterKiller(spec)) {
				cx1 = drawChipIfFits(gfx, font, cx1, row1Y, rightEdge, "C ДУБЛЬ", hk ? COLOR_CYAN : TEXT_DIM);
			}

			int cx2 = x;
			String lrfChip;
			int lrfCol;
			if (opticsDmg) {
				lrfChip = "ОПТ ПОВР";
				lrfCol = COLOR_ALERT;
			} else if (curr.lrfZeroM().isPresent()) {
				lrfChip = String.format(Locale.ROOT, "V Д/М %.0fм [СУО]", curr.lrfZeroM().get());
				if (cx2 + font.width(lrfChip) > rightEdge) {
					lrfChip = String.format(Locale.ROOT, "Д/М %.0fм", curr.lrfZeroM().get());
				}
				lrfCol = COLOR_CYAN;
			} else if (curr.lrfDistanceM().isPresent()) {
				lrfChip = String.format(Locale.ROOT, "V Д/М %.0fм", curr.lrfDistanceM().get());
				lrfCol = COLOR_CYAN;
			} else {
				lrfChip = "V Д/М";
				lrfCol = TEXT_DIM;
			}
			cx2 = drawChipIfFits(gfx, font, cx2, row2Y, rightEdge, lrfChip, lrfCol);

			String repChip = repairing
				? "R ОТМ " + Math.round(Math.clamp(curr.repairProgress(), 0.0f, 1.0f) * 100.0f) + "%"
				: (hasDamagedRepairableModule(curr) ? "R РЕМ!" : "R РЕМ");
			int repCol = repairing ? COLOR_WARN : (hasDamagedRepairableModule(curr) ? COLOR_ORANGE : TEXT_DIM);
			drawChipIfFits(gfx, font, cx2, row2Y, rightEdge, repChip, repCol);
		}
	}

	private static int drawChipIfFits(
		GuiGraphicsExtractor gfx,
		Font font,
		int x, int y,
		int rightEdge,
		String text,
		int color
	) {
		int w = font.width(text);
		if (x + w > rightEdge) {
			return x;
		}
		gfx.text(font, text, x, y, color);
		return x + w + 5;
	}

	private static int findWeaponIndexByRole(VehicleSpec spec, WeaponRole role) {
		if (spec == null) {
			return -1;
		}
		List<WeaponDef> ws = spec.weapons();
		for (int i = 0; i < ws.size(); i++) {
			if (ws.get(i).role() == role) {
				return i;
			}
		}
		return -1;
	}

	private static boolean hasDamagedRepairableModule(VehicleState curr) {
		int flags = curr.flags();
		if ((flags & (Sector0Flags.FLAG_BARREL_RUPTURED | Sector0Flags.FLAG_OPTICS_DAMAGED
			| Sector0Flags.FLAG_BREECH_DISABLED | Sector0Flags.FLAG_ENGINE_DISABLED)) != 0) {
			return true;
		}
		for (ModuleStatusEntry m : curr.moduleHealth()) {
			if (m.destroyed() || m.hpRatio() < 0.649f) {
				String id = m.id();
				if (!"driver".equals(id) && !"gunner".equals(id) && !"loader".equals(id)
					&& !"commander".equals(id) && !id.contains("ammo")) {
					return true;
				}
			}
		}
		return false;
	}

	private static void drawActionSlotFrame(
		GuiGraphicsExtractor gfx,
		int x, int y, int w, int h,
		int keyBandH,
		boolean active,
		boolean alert,
		float reload,
		int accentColor
	) {
		drawActionSlotFrame(gfx, x, y, w, h, keyBandH, active, alert, reload, accentColor, 0);
	}

	private static void drawActionSlotFrame(
		GuiGraphicsExtractor gfx,
		int x, int y, int w, int h,
		int keyBandH,
		boolean active,
		boolean alert,
		float reload,
		int accentColor,
		int borderOverrideArgb
	) {
		int bodyBg = alert ? 0xA83A0C0E : (active ? 0xB4141F28 : 0x8C0A0F14);
		int hdrBg = active ? 0xCC1E2C38 : 0xAA070B0F;
		gfx.fill(x, y, x + w, y + h, bodyBg);
		gfx.fill(x, y, x + w, y + keyBandH, hdrBg);

		// Bottom-to-top translucent reload fill wipe inside the active slot (War Thunder style!)
		if (active && !alert && reload < 0.999f) {
			int innerH = Math.max(1, h - keyBandH - 2);
			int fillH = Math.round(innerH * Math.clamp(reload, 0.0f, 1.0f));
			if (fillH > 0) {
				gfx.fill(x + 1, y + h - 2 - fillH, x + w - 1, y + h - 2, withAlpha(accentColor, 0.28f));
			}
			int barW = Math.round(w * Math.clamp(reload, 0.0f, 1.0f));
			if (barW > 0) {
				gfx.fill(x, y + h - 2, x + barW, y + h, accentColor);
			}
		} else if (active) {
			gfx.fill(x, y + h - 2, x + w, y + h, alert ? COLOR_ALERT : COLOR_READY);
		}

		int borderColor = alert
			? COLOR_ALERT
			: (borderOverrideArgb != 0 ? borderOverrideArgb : (active ? 0xF0EAF4FC : 0x70566A78));
		gfx.outline(x, y, w, h, borderColor);
		gfx.horizontalLine(x + 1, x + w - 2, y + keyBandH, 0x553A4A56);
	}

	private static void renderXRayHitcam(
		GuiGraphicsExtractor gfx,
		Font font,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		ActiveXRayHit active,
		HudRect rect
	) {
		XRayHit hit = active.hit();
		float age = active.ageSeconds();
		float alpha = XRayProjection.fadeAlpha(age);
		if (alpha <= 0.01f) {
			return;
		}
		final VehicleAssets va;
		try {
			va = assets.get(hit.targetSpecId());
		} catch (RuntimeException ex) {
			return;
		}
		HudIconAtlas.ensureUploaded();
		recordQaHudRect(rect);

		VehicleSpec spec = va.spec();
		List<ModuleStatusEntry> targetHealth = worldState
			.vehicle(hit.targetVehicleId())
			.map(v -> v.currState().moduleHealth())
			.orElse(List.of());

		int x0 = rect.x();
		int y0 = rect.y();
		int boxW = rect.w();
		int footerH = rect.h() < 115 ? 30 : 34;
		int boxH = Math.max(48, rect.h() - 12 - footerH);
		int boxY = y0 + 12;
		int totalH = rect.h();

		// Sleek dark translucent War Thunder hit-cam backdrop (no heavy chrome)
		gfx.fill(x0, y0, x0 + boxW, y0 + totalH, withAlpha(0xB8080D12, alpha));
		gfx.outline(x0, y0, boxW, totalH, withAlpha(0x78566876, alpha));
		gfx.horizontalLine(x0 + 1, x0 + boxW - 2, boxY - 1, withAlpha(0x48384A56, alpha));

		// Top War Thunder header: shell tag left + crisp verdict title centered/right without overlap.
		VerdictKind verdictKind = XRayProjection.classifyVerdict(hit, spec);
		String shortVerdict = verdictKind.label();
		String verdict = formatWarThunderVerdict(verdictKind, hit.targetKnockedOut());
		int verdictColor = verdictColor(verdictKind);
		String shellHdr = compactAmmoTag(spec, hit.shellId());
		int shellW = font.width(shellHdr);
		if (shellW + 6 + font.width(verdict) > boxW - 6 && font.width(shortVerdict) < font.width(verdict)) {
			verdict = shortVerdict;
		}
		gfx.text(font, shellHdr, x0 + 4, y0 + 2, withAlpha(TEXT_MUTED, alpha));
		int vw = font.width(verdict);
		int vx = Math.max(x0 + shellW + 6, x0 + (boxW - vw) / 2);
		if (vx + vw > x0 + boxW - 3) {
			vx = Math.max(x0 + shellW + 4, x0 + boxW - vw - 3);
		}
		gfx.text(font, verdict, vx, y0 + 2, withAlpha(verdictColor, alpha));

		// Solve REAL target vehicle .geo.json rig at exact struck turret orientation!
		int leftWheelSlots = spec.tracksLeft() != null ? spec.tracksLeft().roadwheelCenters().size() : 0;
		int rightWheelSlots = spec.tracksRight() != null ? spec.tracksRight().roadwheelCenters().size() : 0;
		RigPose targetPose = new RigPose(
			hit.targetTurretYawRad(),
			hit.targetTurretPitchRad(),
			0.0f, 0.0f,
			new float[leftWheelSlots],
			new float[rightWheelSlots],
			0.0f, 0.0f,
			false
		);
		Map<String, Matrix4f> hullBones = VehicleRigSolver.solveHullLocalBones(va.geo(), spec, targetPose);
		ModelBounds bounds = VehicleXRay3DMeshBuilder.computeModelBounds(va.geo(), spec, hullBones);

		float shellProg = XRayProjection.shellProgress(age);
		float flashAlpha = XRayProjection.entryFlashAlpha(age);
		float spallProg = XRayProjection.spallProgress(age);
		float modReveal = XRayProjection.moduleRevealProgress(age);

		Map<String, ModuleVisualState> visualStates = buildHitcamModuleVisualStates(spec, hit, targetHealth, modReveal);
		DamageVisualTier leftTrackTier = resolveHitcamTrackTier("left_track", hit, targetHealth, modReveal);
		DamageVisualTier rightTrackTier = resolveHitcamTrackTier("right_track", hit, targetHealth, modReveal);
		Map<String, DamageVisualTier> boneDamageTiers = VehicleXRayPipRenderer.buildModuleBoneDamageTiers(spec, visualStates);

		List<InternalBox> internalBoxes = VehicleXRay3DMeshBuilder.buildInternalModules(
			spec, hullBones, visualStates, -1, -1, true
		);

		HitcamBallistics ballistics = new HitcamBallistics(
			XRayProjection.computeIncomingStartHull(hit),
			hit.entryPoint(),
			hit.pathPoints(),
			hit.spallRays(),
			hit.apheBurstPoint().orElse(null),
			shellProg,
			flashAlpha,
			spallProg
		);

		float viewYawRad = -XRayProjection.computeStruckSideViewYawRad(hit);
		float viewPitchRad = 0.24f; // ~14 deg cinematic War Thunder hit-cam side elevation
		float pipScale = Math.min(
			(boxW * 0.48f) / Math.max(3.2f, bounds.halfZ() * 0.96f),
			(boxH * 0.46f) / Math.max(1.4f, bounds.halfY() * 1.18f)
		);

		SceneData hitScene = new SceneData(
			va,
			hullBones,
			new float[leftWheelSlots],
			new float[rightWheelSlots],
			0.0f, 0.0f,
			bounds,
			internalBoxes,
			leftTrackTier,
			rightTrackTier,
			viewYawRad,
			viewPitchRad,
			alpha,
			true,
			ballistics,
			boneDamageTiers
		);
		gfx.guiRenderState.addPicturesInPictureState(
			new XRayHitcamState(hitScene, x0 + 1, boxY, x0 + boxW - 1, boxY + boxH, pipScale, null)
		);

		// Bottom War Thunder Damage Icon Strip (module icons bottom-left, cubic crew icons & roles bottom-right!)
		int footerY = boxY + boxH + 1;
		gfx.horizontalLine(x0 + 1, x0 + boxW - 2, footerY - 1, withAlpha(0x48384A56, alpha));

		HitcamDamageSummary summary = XRayProjection.extractHitcamDamageSummary(hit, spec);
		boolean revealIcons = modReveal > 0.05f;
		int iconRowY = footerY + 1;

		// Left: damaged module pictorial icons (engine, breech, trans, ammo, fuel, track, ring)
		int modIconX = x0 + 4;
		int maxLeftX = x0 + (boxW * 3) / 5;
		if (revealIcons) {
			for (DamagedModuleIcon mi : summary.moduleIcons()) {
				if (modIconX + 12 > maxLeftX) {
					break;
				}
				drawMiniIcon(gfx, mi.icon(), modIconX, iconRowY, withAlpha(mi.colorArgb(), alpha));
				modIconX += 13;
			}
		}

		// Right: cubic Minecraft crewman damage icons (colored orange/red for struck crew!)
		if (revealIcons && !summary.crewEntries().isEmpty()) {
			int count = Math.min(4, summary.crewEntries().size());
			int crewX = x0 + boxW - 4 - count * 13;
			for (int i = 0; i < count; i++) {
				DamagedCrewEntry ce = summary.crewEntries().get(i);
				drawMiniIcon(gfx, MiniIcon.CREW, crewX + i * 13, iconRowY, withAlpha(ce.colorArgb(), alpha));
			}
		}

		// Second footer row: armor/penetration on left, struck crew roles summary on right
		int textRowY = footerY + 15;
		if (hit.effectiveArmorMm() > 0.0f || hit.penetrationMm() > 0.0f) {
			String armPen = String.format(Locale.ROOT, "%.0f / %.0fмм", hit.effectiveArmorMm(), hit.penetrationMm());
			gfx.text(font, armPen, x0 + 4, textRowY, withAlpha(TEXT_MUTED, alpha));
		}
		if (revealIcons && !summary.crewEntries().isEmpty()) {
			StringBuilder sb = new StringBuilder();
			int shown = Math.min(2, summary.crewEntries().size());
			for (int i = 0; i < shown; i++) {
				if (i > 0) sb.append(", ");
				sb.append(summary.crewEntries().get(i).label());
			}
			if (summary.crewEntries().size() > shown) {
				sb.append(" +").append(summary.crewEntries().size() - shown);
			}
			String crewList = sb.toString();
			int cw = font.width(crewList);
			int worstCrewCol = summary.crewEntries().getFirst().colorArgb();
			if (x0 + boxW - cw - 4 > x0 + 62) {
				gfx.text(font, crewList, x0 + boxW - cw - 4, textRowY, withAlpha(worstCrewCol, alpha));
			}
		}
	}

	static QuadrantHudInfo buildQuadrantHudInfo(
		VehicleSpec spec,
		VehicleState curr,
		int manualChargeIndex,
		int manualArc,
		int manualSalvoCount
	) {
		Objects.requireNonNull(spec, "spec");
		Objects.requireNonNull(curr, "curr");
		IndirectFireSpec ind = spec.indirectFire();
		int ext = curr.extFlags();

		float hullYaw = Float.isFinite(curr.yawRad()) ? curr.yawRad() : 0.0f;
		float turretYaw = Float.isFinite(curr.turretYawRad()) ? curr.turretYawRad() : 0.0f;
		float rawAzDeg = (float) Math.toDegrees(-(hullYaw + turretYaw));
		float azDeg = ((rawAzDeg % 360.0f) + 360.0f) % 360.0f;
		int fullMils = spec.nation() == NationId.RU ? 6000 : 6400;
		int azMils = Math.floorMod(Math.round(azDeg * (fullMils / 360.0f)), fullMils);
		float elDeg = Float.isFinite(curr.turretPitchRad()) ? (float) Math.toDegrees(curr.turretPitchRad()) : 0.0f;

		String modeTag = "";
		if (ind != null) {
			if (ind.mlrsMode() != MlrsFireMode.NONE) {
				if ((ext & Sector0Flags.EXT_FLAG_SALVO_ACTIVE) != 0 && curr.remainingSalvoRounds() > 0) {
					modeTag = "ОГОНЬ \u00D7" + curr.remainingSalvoRounds();
				} else if (ind.mlrsMode() != MlrsFireMode.MULTI_TARGET_GMLRS) {
					int salvo = manualSalvoCount > 0
						? manualSalvoCount
						: (!ind.salvoPresets().isEmpty() ? ind.salvoPresets().getFirst() : 1);
					modeTag = ind.allowHighAngle()
						? "ЗАЛП \u00D7" + salvo + (manualArc == VehicleInputController.ARC_HIGH ? " ВЫС" : " НИЗ")
						: "ЗАЛП \u00D7" + salvo;
				}
			} else {
				String chargeTag = manualChargeIndex == VehicleInputController.CHARGE_AUTO
					? ("АВТО(З" + (Math.max(0, curr.activeChargeIndex()) + 1) + ")")
					: ("З" + (Math.max(0, manualChargeIndex) + 1));
				String arcTag = ind.allowHighAngle()
					? (manualArc == VehicleInputController.ARC_HIGH ? " ВЫС" : " НИЗ")
					: "";
				String mrsiTag = (ext & Sector0Flags.EXT_FLAG_MRSI_ACTIVE) != 0 ? " MRSI" : "";
				modeTag = chargeTag + arcTag + mrsiTag;
			}
		}

		String deployLabel = "";
		float deployProgress = 0.0f;
		boolean showDeployBar = false;
		if (spec.deploy() != null && spec.deploy().kind() != DeployKind.NONE) {
			deployProgress = Float.isFinite(curr.deployProgress()) ? Math.clamp(curr.deployProgress(), 0.0f, 1.0f) : 0.0f;
			if ((ext & Sector0Flags.EXT_FLAG_DEPLOYED) != 0) {
				deployLabel = "НА ОПОРАХ";
				deployProgress = 1.0f;
			} else if ((ext & Sector0Flags.EXT_FLAG_DEPLOYING) != 0) {
				deployLabel = "РАЗВЁРТ. " + Math.round(deployProgress * 100.0f) + "%";
				showDeployBar = true;
			} else if ((ext & Sector0Flags.EXT_FLAG_UNDEPLOYING) != 0) {
				deployLabel = "СВЁРТ. " + Math.round(deployProgress * 100.0f) + "%";
				showDeployBar = true;
			} else {
				deployLabel = "[N] ОПОРЫ";
			}
		}

		String podReloadLabel = "";
		float podReloadProgress = 0.0f;
		boolean showPodReloadBar = false;
		if (ind != null && ind.podReload() != null) {
			podReloadProgress = Float.isFinite(curr.podReloadProgress()) ? Math.clamp(curr.podReloadProgress(), 0.0f, 1.0f) : 0.0f;
			if ((ext & Sector0Flags.EXT_FLAG_POD_RELOADING) != 0) {
				podReloadLabel = "ПЕРЕЗАР. " + Math.round(podReloadProgress * 100.0f) + "%";
				showPodReloadBar = true;
			} else if (podReloadProgress > 0.01f) {
				podReloadLabel = "ПОПОЛН. " + Math.round(podReloadProgress * 100.0f) + "%";
				showPodReloadBar = true;
			} else {
				podReloadLabel = "[O] БК";
			}
		}

		List<String> warnings = new ArrayList<>(4);
		if ((ext & Sector0Flags.EXT_FLAG_CAB_HAZARD) != 0) {
			warnings.add("ЗОНА КАБИНЫ");
		}
		if ((ext & Sector0Flags.EXT_FLAG_POD_DISABLED) != 0) {
			warnings.add("ПАКЕТ ПОВР.");
		}
		if ((ext & Sector0Flags.EXT_FLAG_FCC_DISABLED) != 0) {
			warnings.add("СУО ПОВР.");
		}
		if ((ext & Sector0Flags.EXT_FLAG_JACK_DISABLED) != 0) {
			warnings.add("ОПОРЫ ПОВР.");
		}
		String primaryWarning = warnings.isEmpty() ? "" : warnings.getFirst();
		boolean showMapHint = ind != null && ind.supportsArtilleryMap();

		return new QuadrantHudInfo(
			azDeg, azMils, elDeg, modeTag,
			deployLabel, deployProgress, showDeployBar,
			podReloadLabel, podReloadProgress, showPodReloadBar,
			warnings, primaryWarning, showMapHint
		);
	}

	static SpotHudState buildSpotHudState(SpotFeedback feedback, float cooldownRemainingS, float feedbackAgeS) {
		float cd = Float.isFinite(cooldownRemainingS) ? Math.max(0.0f, cooldownRemainingS) : 0.0f;
		float age = Float.isFinite(feedbackAgeS) ? feedbackAgeS : Float.POSITIVE_INFINITY;
		float totalCd = feedback != null && Float.isFinite(feedback.cooldownS()) && feedback.cooldownS() > 0.01f
			? feedback.cooldownS()
			: 5.0f;
		float ratio = Math.clamp(cd / totalCd, 0.0f, 1.0f);

		if (feedback != null && age >= 0.0f && age <= SPOT_FEEDBACK_WINDOW_S) {
			if (feedback.hit()) {
				return new SpotHudState(true, "[X] ЦЕЛЬ ОТМЕЧЕНА", COLOR_READY, ratio);
			}
			return new SpotHudState(true, "[X] НЕТ ЦЕЛИ", COLOR_WARN, ratio);
		}
		if (cd > 0.01f) {
			return new SpotHudState(true, String.format(Locale.ROOT, "ОТМЕТКА %.1fс", cd), TEXT_MUTED, ratio);
		}
		return new SpotHudState(false, "", TEXT_DIM, 0.0f);
	}

	private static void renderQuadrantStrip(
		GuiGraphicsExtractor gfx,
		Font font,
		VehicleSpec spec,
		VehicleState curr,
		VehicleInputController controller,
		HudRect rect
	) {
		recordQaHudRect(rect);
		QuadrantHudInfo info = buildQuadrantHudInfo(
			spec, curr,
			controller.manualChargeIndex(),
			controller.manualArc(),
			controller.manualSalvoCount()
		);

		int x = rect.x();
		int y = rect.y();
		int w = rect.w();
		int h = rect.h();
		int rightEdge = x + w - 4;
		boolean hasWarn = !info.primaryWarning().isEmpty();
		boolean deployed = (curr.extFlags() & Sector0Flags.EXT_FLAG_DEPLOYED) != 0;

		gfx.fill(x, y, x + w, y + h, hasWarn ? 0x94240B0D : PILL_BG);
		int topBorder = hasWarn ? COLOR_ALERT : (deployed ? COLOR_READY : HAIRLINE_MUTED);
		gfx.horizontalLine(x, x + w - 1, y, topBorder);

		// Row 1: АЗ deg (т) · УГ deg   ...   [M] КАРТА
		int row1Y = y + 2;
		String azEl = String.format(
			Locale.ROOT, "АЗ %05.1f\u00B0 (%04dт)  УГ %+.1f\u00B0",
			info.azimuthDeg(), info.azimuthMils(), info.elevationDeg()
		);
		int mapRightLimit = rightEdge;
		if (info.showMapHint()) {
			boolean fccOff = (curr.extFlags() & Sector0Flags.EXT_FLAG_FCC_DISABLED) != 0;
			String mapHint = "[M] КАРТА";
			int mw = font.width(mapHint);
			if (x + 4 + font.width(azEl) + 6 + mw <= rightEdge) {
				gfx.text(font, mapHint, rightEdge - mw, row1Y, fccOff ? COLOR_ALERT : COLOR_CYAN);
				mapRightLimit = rightEdge - mw - 6;
			}
		}
		if (x + 4 + font.width(azEl) > mapRightLimit) {
			azEl = String.format(Locale.ROOT, "АЗ %03.0f\u00B0/%04dт УГ %+.0f\u00B0", info.azimuthDeg(), info.azimuthMils(), info.elevationDeg());
		}
		gfx.text(font, azEl, x + 4, row1Y, TEXT_BRIGHT);

		// Row 2: Charge/Salvo mode · Deploy status/bar · Pod reload status/bar   ...   Primary red warning chip
		int row2Y = y + 13;
		int warnLeftLimit = rightEdge;
		if (hasWarn) {
			String warn = info.primaryWarning();
			int ww = font.width(warn) + 6;
			int wx = Math.max(x + 4, rightEdge - ww + 2);
			gfx.fill(wx - 2, row2Y - 1, rightEdge + 2, row2Y + 9, 0xCC3C0A0E);
			gfx.text(font, warn, wx + 1, row2Y, COLOR_ALERT);
			warnLeftLimit = wx - 6;
		}

		int cursor = x + 4;
		if (!info.modeTag().isEmpty()) {
			cursor = drawChipIfFits(gfx, font, cursor, row2Y, warnLeftLimit, info.modeTag(), COLOR_CYAN);
		}
		if (!info.deployLabel().isEmpty()) {
			int depCol = deployed ? COLOR_READY : (info.showDeployBar() ? COLOR_WARN : TEXT_MUTED);
			int startX = cursor;
			cursor = drawChipIfFits(gfx, font, cursor, row2Y, warnLeftLimit, info.deployLabel(), depCol);
			if (info.showDeployBar() && cursor > startX) {
				int barW = Math.max(12, cursor - startX - 5);
				gfx.fill(startX, y + h - 2, startX + Math.round(barW * info.deployProgress()), y + h, COLOR_WARN);
			}
		}
		if (!info.podReloadLabel().isEmpty()) {
			int rldCol = info.showPodReloadBar() ? COLOR_WARN : TEXT_MUTED;
			int startX = cursor;
			cursor = drawChipIfFits(gfx, font, cursor, row2Y, warnLeftLimit, info.podReloadLabel(), rldCol);
			if (info.showPodReloadBar() && cursor > startX) {
				int barW = Math.max(12, cursor - startX - 5);
				gfx.fill(startX, y + h - 2, startX + Math.round(barW * info.podReloadProgress()), y + h, COLOR_WARN);
			}
		}
	}

	private static void renderSpotPill(GuiGraphicsExtractor gfx, Font font, SpotHudState state, HudRect rect) {
		recordQaHudRect(rect);
		int x = rect.x();
		int y = rect.y();
		int w = rect.w();
		int h = rect.h();
		gfx.fill(x, y, x + w, y + h, PILL_BG);
		if (state.cooldownRatio() > 0.01f) {
			int barW = Math.round(w * state.cooldownRatio());
			gfx.fill(x, y + h - 2, x + barW, y + h, withAlpha(state.colorArgb(), 0.85f));
		} else {
			gfx.horizontalLine(x, x + w - 1, y + h - 1, state.colorArgb());
		}
		gfx.centeredText(font, state.text(), x + w / 2, y + 2, state.colorArgb());
	}

	static Map<String, ModuleVisualState> buildLiveModuleVisualStates(
		VehicleSpec spec,
		List<ModuleStatusEntry> moduleHealth,
		int flags,
		int crewAliveMask
	) {
		return buildLiveModuleVisualStates(spec, moduleHealth, flags, 0, crewAliveMask);
	}

	static Map<String, ModuleVisualState> buildLiveModuleVisualStates(
		VehicleSpec spec,
		List<ModuleStatusEntry> moduleHealth,
		int flags,
		int extFlags,
		int crewAliveMask
	) {
		Map<String, ModuleStatusEntry> byId = new HashMap<>();
		if (moduleHealth != null) {
			for (ModuleStatusEntry e : moduleHealth) {
				byId.put(e.id(), e);
			}
		}
		Map<String, ModuleVisualState> out = new HashMap<>();
		for (ModuleDef mod : spec.modules()) {
			ModuleStatusEntry e = byId.get(mod.id());
			DamageVisualTier tier = e != null
				? VehicleXRay3DMeshBuilder.classifyTier(e.hpRatio(), e.destroyed())
				: DamageVisualTier.INTACT;
			if (mod.kind() == ModuleKind.ENGINE
				&& !mod.id().toLowerCase(Locale.ROOT).contains("radiator")
				&& (flags & Sector0Flags.FLAG_ENGINE_DISABLED) != 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.BREECH && (flags & Sector0Flags.FLAG_BREECH_DISABLED) != 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.CANNON_BARREL && (flags & Sector0Flags.FLAG_BARREL_RUPTURED) != 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.OPTICS && (flags & Sector0Flags.FLAG_OPTICS_DAMAGED) != 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.FIRE_CONTROL_COMPUTER && (extFlags & Sector0Flags.EXT_FLAG_FCC_DISABLED) != 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.STABILIZER_JACK && (extFlags & Sector0Flags.EXT_FLAG_JACK_DISABLED) != 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.ROCKET_POD && (extFlags & Sector0Flags.EXT_FLAG_POD_DISABLED) != 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.DRIVER && (crewAliveMask & 0b0001) == 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.GUNNER && (crewAliveMask & 0b0010) == 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.LOADER && (crewAliveMask & 0b0100) == 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.COMMANDER && (crewAliveMask & 0b1000) == 0) {
				tier = DamageVisualTier.DESTROYED;
			}
			out.put(mod.id(), new ModuleVisualState(tier, tier != DamageVisualTier.INTACT, 1.0f));
		}
		return out;
	}

	private static Map<String, ModuleVisualState> buildHitcamModuleVisualStates(
		VehicleSpec spec,
		XRayHit hit,
		List<ModuleStatusEntry> targetHealth,
		float revealAlpha
	) {
		Map<String, ModuleStatusEntry> liveById = new HashMap<>();
		for (ModuleStatusEntry e : targetHealth) {
			liveById.put(e.id(), e);
		}
		Map<String, ModuleDamageDelta> deltaById = new HashMap<>();
		for (ModuleDamageDelta d : hit.moduleDeltas()) {
			deltaById.put(d.id(), d);
		}
		Map<String, ModuleVisualState> out = new HashMap<>();
		for (ModuleDef mod : spec.modules()) {
			ModuleDamageDelta d = deltaById.get(mod.id());
			if (d != null) {
				float ratio = d.maxHp() > 1e-4f ? Math.clamp(d.newHp() / d.maxHp(), 0.0f, 1.0f) : (d.destroyed() ? 0.0f : 1.0f);
				DamageVisualTier tier = VehicleXRay3DMeshBuilder.classifyTier(ratio, d.destroyed());
				if (tier == DamageVisualTier.INTACT) {
					tier = DamageVisualTier.LIGHT;
				}
				out.put(mod.id(), new ModuleVisualState(tier, true, revealAlpha));
			} else {
				ModuleStatusEntry live = liveById.get(mod.id());
				DamageVisualTier tier = live != null
					? VehicleXRay3DMeshBuilder.classifyTier(live.hpRatio(), live.destroyed())
					: DamageVisualTier.INTACT;
				out.put(mod.id(), new ModuleVisualState(tier, false, 0.0f));
			}
		}
		return out;
	}

	private static DamageVisualTier resolveLiveTrackTier(String trackId, List<ModuleStatusEntry> health) {
		if (health == null) {
			return DamageVisualTier.INTACT;
		}
		for (ModuleStatusEntry e : health) {
			if (trackId.equals(e.id())) {
				return VehicleXRay3DMeshBuilder.classifyTier(e.hpRatio(), e.destroyed());
			}
		}
		return DamageVisualTier.INTACT;
	}

	private static DamageVisualTier resolveHitcamTrackTier(
		String trackId,
		XRayHit hit,
		List<ModuleStatusEntry> health,
		float revealAlpha
	) {
		if (revealAlpha > 0.05f) {
			for (ModuleDamageDelta d : hit.moduleDeltas()) {
				if (trackId.equals(d.id())) {
					float ratio = d.maxHp() > 1e-4f ? Math.clamp(d.newHp() / d.maxHp(), 0.0f, 1.0f) : (d.destroyed() ? 0.0f : 1.0f);
					DamageVisualTier tier = VehicleXRay3DMeshBuilder.classifyTier(ratio, d.destroyed());
					return tier == DamageVisualTier.INTACT ? DamageVisualTier.LIGHT : tier;
				}
			}
		}
		return resolveLiveTrackTier(trackId, health);
	}

	private static void drawActionIcon(GuiGraphicsExtractor gfx, ActionIcon icon, int x, int y, int drawSize, int tintArgb) {
		gfx.blit(
			GuiPipeline.TEXTURED,
			HudIconAtlas.actionAtlasId(),
			x, y,
			(float) icon.uPx(), 0.0f,
			drawSize, drawSize,
			HudIconAtlas.ACTION_TILE_PX, HudIconAtlas.ACTION_TILE_PX,
			HudIconAtlas.ACTION_ATLAS_W, HudIconAtlas.ACTION_ATLAS_H,
			tintArgb
		);
	}

	private static void drawMiniIcon(GuiGraphicsExtractor gfx, MiniIcon icon, int x, int y, int tintArgb) {
		gfx.blit(
			GuiPipeline.TEXTURED,
			HudIconAtlas.miniAtlasId(),
			x, y,
			(float) icon.uPx(), 0.0f,
			HudIconAtlas.MINI_TILE_PX, HudIconAtlas.MINI_TILE_PX,
			HudIconAtlas.MINI_TILE_PX, HudIconAtlas.MINI_TILE_PX,
			HudIconAtlas.MINI_ATLAS_W, HudIconAtlas.MINI_ATLAS_H,
			tintArgb
		);
	}

	private static void drawSoftCircleBackdrop(GuiGraphicsExtractor gfx, int cx, int cy, int r, int argb) {
		if (r <= 2) {
			return;
		}
		int rSq = r * r;
		for (int dy = -r; dy <= r; dy += 2) {
			int dx = (int) Math.sqrt(Math.max(0, rSq - dy * dy));
			if (dx > 0) {
				gfx.fill(cx - dx, cy + dy, cx + dx, Math.min(cy + r + 1, cy + dy + 2), argb);
			}
		}
	}

	private static ShellKind guessShellKind(String shellId) {
		if (shellId == null || shellId.isEmpty()) {
			return null;
		}
		String lower = shellId.toLowerCase(Locale.ROOT);
		// Check specialized artillery/MLRS & APHE tags before generic HE so ids never collide.
		if (lower.contains("m31") || lower.contains("gmlrs")) return ShellKind.GUIDED_ROCKET;
		if (lower.contains("9m22") || lower.contains("rocket") || lower.contains("grad")) return ShellKind.ROCKET;
		if (lower.contains("excalibur") || lower.contains("m982") || lower.contains("krasnopol") || lower.contains("3of39")) return ShellKind.GUIDED_ARTILLERY;
		if (lower.contains("smoke") || lower.startsWith("dm105") || lower.startsWith("3d4")) return ShellKind.SMOKE_SHELL;
		if (lower.contains("aphe") || lower.startsWith("br412")) return ShellKind.APHE;
		if (lower.contains("heat") || lower.contains("m830") || lower.startsWith("3bk") || lower.startsWith("dm12")) return ShellKind.HEAT;
		if (lower.contains("_he") || lower.contains("m908") || lower.endsWith("he") || lower.startsWith("3of") || lower.startsWith("of412") || lower.startsWith("dm11") || lower.startsWith("l15a2")) return ShellKind.HE;
		if (lower.contains("762") || lower.contains("127") || lower.contains("145")) return ShellKind.BULLET;
		if (lower.contains("apfsds") || lower.contains("m829") || lower.startsWith("3bm") || lower.startsWith("dm63")) return ShellKind.APFSDS;
		return null;
	}

	private static String microShellLabel(ShellKind kind) {
		return switch (kind) {
			case APFSDS -> "ОБПС";
			case HEAT -> "КС";
			case HE -> "ОФ";
			case APHE -> "КМ";
			case BULLET -> "ПУЛ";
			case ROCKET -> "РС";
			case GUIDED_ROCKET -> "ГМЛРС";
			case GUIDED_ARTILLERY -> "УАС";
			case SMOKE_SHELL -> "ДЫМ";
		};
	}

	static int verdictColor(VerdictKind kind) {
		return switch (kind) {
			case AMMO_RACK, CREW_KO, TARGET_DESTROYED, OVERPRESSURE -> COLOR_ALERT;
			case RICOCHET, NON_PENETRATION, BLOWOUT -> COLOR_WARN;
			case PENETRATION -> COLOR_READY;
			case BLAST -> TEXT_BRIGHT;
		};
	}

	static String formatWarThunderVerdict(VerdictKind kind, boolean targetKnockedOut) {
		return switch (kind) {
			case CREW_KO -> targetKnockedOut ? "ЭКИПАЖ ВЫБИТ" : "РАНЕНИЕ ЭКИПАЖА";
			case AMMO_RACK -> "ПОДРЫВ БК";
			case OVERPRESSURE -> "ИЗБЫТ. ДАВЛЕНИЕ";
			default -> kind.label();
		};
	}

	private static void renderConcussionFlash(GuiGraphicsExtractor gfx, float alpha, int screenW, int screenH) {
		int edge = Math.max(8, Math.min(screenW, screenH) / 14);
		int col = withAlpha(0xFF9E8C72, Math.clamp(alpha * 0.42f, 0.0f, 0.45f));
		gfx.fill(0, 0, screenW, edge, col);
		gfx.fill(0, screenH - edge, screenW, screenH, col);
		gfx.fill(0, edge, edge, screenH - edge, col);
		gfx.fill(screenW - edge, edge, screenW, screenH - edge, col);
	}

	private static final Identifier MED_ICONS_TEXTURE =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "textures/hud/med_icons.png");

	/**
	 * Returns true ONLY when any body part has lost HP, carries a wound/dressing, or the player is downed/dead.
	 * Keeps the top-left corner completely clean while healthy.
	 */
	public static boolean hasAnyBodyInjury(MedicalDetailedState det) {
		if (det == null) {
			return false;
		}
		if (det.lifeState() != LifeStateKind.ALIVE) {
			return true;
		}
		for (DetailedZoneEntry z : det.zones()) {
			if (!z.wounds().isEmpty() || z.dressingsMask() != 0 || z.hp() < z.baseMaxHp() - 0.5f) {
				return true;
			}
		}
		return false;
	}

	/**
	 * Renders Health (left, vanilla hearts slot) and Water + Energy (right, vanilla food slot)
	 * directly above the bottom hotbar in Sector-0 minimalist tactical style.
	 */
	private static void renderHotbarMedicalBars(
		GuiGraphicsExtractor gfx,
		Font font,
		MedicalDetailedState det,
		int screenW,
		int screenH
	) {
		int cx = screenW / 2;
		int barY = screenH - 39;
		int barH = 9;
		int leftX = cx - 91;
		int leftW = 81;
		int rightX = cx + 10;
		int halfW = 39;
		int gap = 3;
		recordQaHudRect(new HudRect("medical_hotbar_bars", leftX, barY, 182, barH));

		// Left: Total Health bar (440/440) with CMS surgical cap hatching on the right end.
		float totalHp = MedicalClientState.totalHp(det.zones());
		float baseMaxHp = Math.max(1.0f, MedicalClientState.totalMaxHp(det.zones()));
		float capMaxHp = Math.clamp(MedicalClientState.totalMaxHpCap(det.zones()), 0.0f, baseMaxHp);
		float hpRatio = Math.clamp(totalHp / baseMaxHp, 0.0f, 1.0f);
		float capRatio = Math.clamp(capMaxHp / baseMaxHp, 0.0f, 1.0f);

		int hpFillCol = hpRatio < 0.30f ? COLOR_ALERT : (hpRatio < 0.65f ? COLOR_WARN : COLOR_READY);
		drawHotbarStatBar(
			gfx, font, leftX, barY, leftW, barH,
			hpRatio, capRatio, hpFillCol,
			Math.round(totalHp) + "/" + Math.round(capMaxHp),
			det.lifeState() == LifeStateKind.DOWNED ? COLOR_ALERT : 0x88586B78
		);

		// Right-left: Water (cyan)
		int waterPct = Math.round(Math.clamp(det.hydration(), 0.0f, 100.0f));
		int waterCol = waterPct < 20 ? COLOR_ALERT : 0xFF3CAEE0;
		drawHotbarStatBar(
			gfx, font, rightX, barY, halfW, barH,
			waterPct / 100.0f, 1.0f, waterCol,
			"В " + waterPct,
			waterPct < 20 ? COLOR_ALERT : 0x88486B78
		);

		// Right-right: Energy / Food (amber)
		int energyPct = Math.round(Math.clamp(det.energy(), 0.0f, 100.0f));
		int energyCol = energyPct < 20 ? COLOR_ALERT : 0xFFE0A43B;
		drawHotbarStatBar(
			gfx, font, rightX + halfW + gap, barY, halfW, barH,
			energyPct / 100.0f, 1.0f, energyCol,
			"Э " + energyPct,
			energyPct < 20 ? COLOR_ALERT : 0x886B5E42
		);
	}

	private static void drawHotbarStatBar(
		GuiGraphicsExtractor gfx,
		Font font,
		int x, int y, int w, int h,
		float fillRatio,
		float capRatio,
		int fillCol,
		String label,
		int borderCol
	) {
		gfx.fill(x, y, x + w, y + h, 0xB80A0F14);
		int innerW = Math.max(1, w - 2);
		int fw = Math.round(innerW * Math.clamp(fillRatio, 0.0f, 1.0f));
		if (fw > 0) {
			gfx.fill(x + 1, y + 1, x + 1 + fw, y + h - 1, withAlpha(fillCol, 0.78f));
			gfx.horizontalLine(x + 1, x + fw, y + 1, withAlpha(fillCol, 1.0f));
		}
		if (capRatio < 0.995f) {
			int capX = x + 1 + Math.round(innerW * Math.clamp(capRatio, 0.0f, 1.0f));
			if (capX < x + w - 1) {
				gfx.fill(capX, y + 1, x + w - 1, y + h - 1, 0xCC1E1216);
				for (int sx = capX; sx < x + w - 1; sx += 3) {
					gfx.verticalLine(sx, y + 1, y + h - 2, 0x887C4448);
				}
			}
		}
		gfx.outline(x, y, w, h, borderCol);
		gfx.centeredText(font, label, x + w / 2, y + 1, TEXT_BRIGHT);
	}

	/**
	 * Renders a frameless War Thunder Tank-XRay-style 3D translucent humanoid hologram top-left
	 * whenever any body part is wounded/damaged/dressed, plus compact wound badges & speed indicator.
	 */
	private static void renderDetailedMedicalHud(
		GuiGraphicsExtractor gfx,
		Font font,
		MedicalDetailedState det,
		float bleedoutS,
		boolean slimArms,
		HudRect baseRect,
		int screenW,
		int screenH
	) {
		int holoW = 62;
		int holoH = 88;
		int x0 = Math.max(6, baseRect.x());
		int y0 = Math.clamp(baseRect.y(), 6, Math.max(6, screenH - holoH - 28));
		recordQaHudRect(new HudRect("medical_hud", x0, y0, holoW + 26, holoH + 14));

		boolean downed = det.lifeState() == LifeStateKind.DOWNED;
		boolean hasLight = false, hasHeavy = false, hasFrac = false, hasShrap = false, hasBurn = false, hasDress = false;
		for (DetailedZoneEntry z : det.zones()) {
			if (z.dressingsMask() != 0) {
				hasDress = true;
			}
			for (WoundWireEntry w : z.wounds()) {
				switch (w.kind()) {
					case MedicalClientState.WOUND_LIGHT_BLEED -> hasLight = true;
					case MedicalClientState.WOUND_HEAVY_BLEED -> hasHeavy = true;
					case MedicalClientState.WOUND_FRACTURE -> hasFrac = true;
					case MedicalClientState.WOUND_LODGED_SHRAPNEL -> hasShrap = true;
					case MedicalClientState.WOUND_BURN -> hasBurn = true;
					default -> {}
				}
			}
		}

		// Frameless Tank-XRay-style 3D translucent Fresnel hologram with glowing damaged internal parts!
		float animS = (System.currentTimeMillis() & 0xFFFFFL) * 0.001f;
		float subtleYaw = -16.0f + (float) Math.sin(animS * 0.7f) * 5.0f;
		BodyViewPose xrayPose = new BodyViewPose(
			subtleYaw, 6.0f, null, 0.0f, slimArms, det.limpMode(), downed, true
		);
		float pipScale = MedicalInspectionPipRenderer.computeXRayHudPipScale(holoH);
		gfx.guiRenderState.addPicturesInPictureState(new MedicalPipState(
			xrayPose, null, det.zones(), null, 0,
			null, 0.0f, 0, 0.0f, null,
			null, Map.of(), animS,
			x0, y0, x0 + holoW, y0 + holoH,
			pipScale, null
		));

		// Compact 10x10 pixel-art wound & drug status icons neatly beside the hologram
		int[] activeIcons = new int[10];
		int iconCount = 0;
		if (hasHeavy) activeIcons[iconCount++] = 1;
		if (hasLight) activeIcons[iconCount++] = 0;
		if (hasFrac) activeIcons[iconCount++] = 2;
		if (hasShrap) activeIcons[iconCount++] = 3;
		if (hasBurn) activeIcons[iconCount++] = 4;
		if (det.effectivePain01() >= 0.15f) activeIcons[iconCount++] = 5;
		if (det.painkillerS() > 0.0f) activeIcons[iconCount++] = 6;
		if (det.adrenalineS() > 0.0f) activeIcons[iconCount++] = 7;
		if (det.nausea01() >= 0.15f) activeIcons[iconCount++] = 8;
		if (hasDress) activeIcons[iconCount++] = 9;

		int ixBase = x0 + holoW + 2;
		for (int i = 0; i < iconCount && i < 8; i++) {
			int col = i % 2;
			int row = i / 2;
			int ix = ixBase + col * 12;
			int iy = y0 + 6 + row * 12;
			gfx.blit(
				GuiPipeline.TEXTURED, MED_ICONS_TEXTURE,
				ix, iy, activeIcons[i] * 10.0f, 0.0f,
				10, 10, 10, 10, 100, 10, 0xFFFFFFFF
			);
		}

		if (downed) {
			int bx = screenW / 2 - 84;
			int by = screenH / 2 - 48;
			gfx.fill(bx, by, bx + 168, by + 26, 0xCC2A0808);
			gfx.outline(bx, by, 168, 26, COLOR_ALERT);
			gfx.centeredText(font, "НОКАУТ — ТРЕБУЕТСЯ ПОМОЩЬ", screenW / 2, by + 4, COLOR_ALERT);
			gfx.centeredText(
				font,
				String.format(Locale.ROOT, "КРОВОПОТЕРЯ: %.1f с", Math.max(0.0f, bleedoutS)),
				screenW / 2, by + 14, COLOR_WARN
			);
		}
	}

	private static boolean shouldShowMedical(MedicalState med) {
		if (med.lifeState() == LifeStateKind.DOWNED || med.lifeState() == LifeStateKind.DEAD) {
			return true;
		}
		for (ZoneHealthEntry z : med.zones()) {
			if (z.bleeding() || z.fractured() || z.hp() < z.maxHp() - 0.5f) {
				return true;
			}
		}
		return false;
	}

	private static void renderMedicalHud(
		GuiGraphicsExtractor gfx,
		Font font,
		MedicalState med,
		float bleedoutS,
		HudRect rect,
		int screenW,
		int screenH
	) {
		recordQaHudRect(rect);

		boolean downed = med.lifeState() == LifeStateKind.DOWNED;
		boolean dead = med.lifeState() == LifeStateKind.DEAD;
		boolean anyBleeding = false;
		boolean anyFracture = false;

		EnumMap<BodyZone, ZoneHealthEntry> zones = new EnumMap<>(BodyZone.class);
		for (ZoneHealthEntry z : med.zones()) {
			zones.put(z.zone(), z);
			anyBleeding |= z.bleeding();
			anyFracture |= z.fractured();
		}

		int x0 = rect.x();
		int y0 = rect.y();
		gfx.fill(x0, y0, x0 + rect.w(), y0 + rect.h(), 0x6C0A0F14);
		gfx.horizontalLine(x0, x0 + rect.w() - 1, y0, downed || dead ? COLOR_ALERT : HAIRLINE_MUTED);

		drawZoneBox(gfx, zones.get(BodyZone.HEAD), x0 + 18, y0 + 5, 9, 9);
		drawZoneBox(gfx, zones.get(BodyZone.THORAX), x0 + 15, y0 + 16, 15, 14);
		drawZoneBox(gfx, zones.get(BodyZone.STOMACH), x0 + 16, y0 + 32, 13, 11);
		drawZoneBox(gfx, zones.get(BodyZone.RIGHT_ARM), x0 + 7, y0 + 16, 6, 20);
		drawZoneBox(gfx, zones.get(BodyZone.LEFT_ARM), x0 + 32, y0 + 16, 6, 20);
		drawZoneBox(gfx, zones.get(BodyZone.RIGHT_LEG), x0 + 15, y0 + 45, 6, 22);
		drawZoneBox(gfx, zones.get(BodyZone.LEFT_LEG), x0 + 24, y0 + 45, 6, 22);

		int tx = x0 + 44;
		gfx.text(font, "МЕД", tx, y0 + 5, TEXT_BRIGHT);
		if (anyBleeding) {
			gfx.text(font, "КРОВ", tx, y0 + 17, COLOR_ALERT);
		}
		if (anyFracture) {
			gfx.text(font, "ПЕР", tx, y0 + 28, COLOR_WARN);
		}
		int spdPct = Math.round(Math.clamp(med.movementSpeedMult(), 0.0f, 1.5f) * 100.0f);
		gfx.text(font, spdPct + "%", tx, y0 + 41, spdPct < 70 ? COLOR_WARN : TEXT_MUTED);

		if (downed) {
			int bx = screenW / 2 - 78;
			int by = screenH / 2 - 48;
			gfx.fill(bx, by, bx + 156, by + 24, 0xCC2A0808);
			gfx.outline(bx, by, 156, 24, COLOR_ALERT);
			gfx.centeredText(font, "РАНЕН \u2014 ПОЛЗКОМ", screenW / 2, by + 3, COLOR_ALERT);
			gfx.centeredText(
				font,
				String.format(Locale.ROOT, "КРОВОПОТЕРЯ %.1fс", Math.max(0.0f, bleedoutS)),
				screenW / 2,
				by + 13,
				COLOR_WARN
			);
		} else if (dead) {
			int bx = screenW / 2 - 52;
			int by = screenH / 2 - 40;
			gfx.fill(bx, by, bx + 104, by + 16, 0xCC200606);
			gfx.outline(bx, by, 104, 16, COLOR_ALERT);
			gfx.centeredText(font, "УБИТ", screenW / 2, by + 4, COLOR_ALERT);
		}
	}

	private static void drawZoneBox(GuiGraphicsExtractor gfx, ZoneHealthEntry entry, int x, int y, int w, int h) {
		float ratio = 1.0f;
		boolean destroyed = false;
		if (entry != null) {
			float max = entry.maxHp() > 1e-3f ? entry.maxHp() : 1.0f;
			ratio = Math.clamp(entry.hp() / max, 0.0f, 1.0f);
			destroyed = entry.hp() <= 0.0f;
		}
		int fillColor = destroyed ? 0xFF281010 : XRayProjection.moduleColorArgb(ratio, false);
		gfx.fill(x, y, x + w, y + h, fillColor);
		int border = entry != null && entry.bleeding()
			? COLOR_ALERT
			: (entry != null && entry.fractured() ? COLOR_WARN : 0xFF1A2024);
		gfx.outline(x, y, w, h, border);
	}

	private static void drawOpticsVignette(
		GuiGraphicsExtractor gfx,
		int cx,
		int cy,
		int radius,
		int screenW,
		int screenH
	) {
		// Deep jet-black true circular scope mask (1px strips, smooth curve, solid black 21:9 ultrawide wings) + 2px bevel ring.
		int maskColor = 0xFF020305;
		int bevelOuter = 0xC41A242D;
		int bevelInner = 0x7A485E6E;

		int topY = Math.clamp(cy - radius, 0, screenH);
		int botY = Math.clamp(cy + radius + 1, 0, screenH);
		if (topY > 0) {
			gfx.fill(0, 0, screenW, topY, maskColor);
		}
		if (botY < screenH) {
			gfx.fill(0, botY, screenW, screenH, maskColor);
		}

		float rOuter = radius;
		float rOuterSq = rOuter * rOuter;
		float rMid = Math.max(1.0f, rOuter - 1.0f);
		float rMidSq = rMid * rMid;
		float rInner = Math.max(0.0f, rOuter - 2.0f);
		float rInnerSq = rInner * rInner;

		for (int y = topY; y < botY; y++) {
			float dy = (y + 0.5f) - cy;
			float dySq = dy * dy;
			float remOuter = rOuterSq - dySq;
			if (remOuter <= 0.0f) {
				gfx.fill(0, y, screenW, y + 1, maskColor);
				continue;
			}
			float spanOuter = (float) Math.sqrt(remOuter);
			int leftOuter = Math.clamp(Math.round(cx - spanOuter), 0, screenW);
			int rightOuter = Math.clamp(Math.round(cx + spanOuter), 0, screenW);
			if (leftOuter > 0) {
				gfx.fill(0, y, leftOuter, y + 1, maskColor);
			}
			if (rightOuter < screenW) {
				gfx.fill(rightOuter, y, screenW, y + 1, maskColor);
			}

			// Crisp 2px optical housing bevel along circular aperture boundary.
			float remInner = rInnerSq - dySq;
			if (remInner <= 0.0f) {
				gfx.fill(leftOuter, y, rightOuter, y + 1, bevelOuter);
				continue;
			}
			float spanMid = (float) Math.sqrt(Math.max(0.0f, rMidSq - dySq));
			float spanInner = (float) Math.sqrt(remInner);
			int leftMid = Math.clamp(Math.round(cx - spanMid), leftOuter, rightOuter);
			int rightMid = Math.clamp(Math.round(cx + spanMid), leftOuter, rightOuter);
			int leftInner = Math.clamp(Math.round(cx - spanInner), leftMid, rightMid);
			int rightInner = Math.clamp(Math.round(cx + spanInner), leftMid, rightMid);

			if (leftMid > leftOuter) {
				gfx.fill(leftOuter, y, leftMid, y + 1, bevelOuter);
			}
			if (rightOuter > rightMid) {
				gfx.fill(rightMid, y, rightOuter, y + 1, bevelOuter);
			}
			if (leftInner > leftMid) {
				gfx.fill(leftMid, y, leftInner, y + 1, bevelInner);
			}
			if (rightMid > rightInner) {
				gfx.fill(rightInner, y, rightMid, y + 1, bevelInner);
			}
		}
	}

	private static void drawPixelCurve(GuiGraphicsExtractor gfx, List<int[]> pixels, int color, boolean shadow) {
		if (shadow) {
			for (int[] pt : pixels) {
				gfx.fill(pt[0] + 1, pt[1] + 1, pt[0] + 2, pt[1] + 2, SHADOW_STROKE);
			}
		}
		for (int[] pt : pixels) {
			gfx.fill(pt[0], pt[1], pt[0] + 1, pt[1] + 1, color);
		}
	}

	private static int[] quantizeWheelBuckets(float[] offsets, float step) {
		if (offsets == null || offsets.length == 0 || !Float.isFinite(step) || step <= 0.0f) {
			return new int[0];
		}
		int[] out = new int[offsets.length];
		for (int i = 0; i < offsets.length; i++) {
			out[i] = Float.isFinite(offsets[i]) ? Math.round(offsets[i] / step) : 0;
		}
		return out;
	}

	private static void updateMlrsDirectConvergence(
		VehicleSpec spec,
		int vehicleId,
		VehicleState curr,
		long frameNs,
		boolean paused
	) {
		float yawRad = Float.isFinite(curr.turretYawRad()) ? curr.turretYawRad() : 0.0f;
		float pitchRad = Float.isFinite(curr.turretPitchRad()) ? curr.turretPitchRad() : 0.0f;
		int ammo = resolveMlrsAmmoCount(curr);
		if (vehicleId != mlrsBloomVehicleId || mlrsLastFrameNs == 0L) {
			mlrsBloomVehicleId = vehicleId;
			mlrsDirectBloom = 2.0f;
			mlrsLastYawRad = yawRad;
			mlrsLastPitchRad = pitchRad;
			mlrsLastAmmo = ammo;
			mlrsLastFrameNs = frameNs;
			return;
		}
		float dtS = paused ? 0.0f : Math.clamp((float) ((frameNs - mlrsLastFrameNs) * 1e-9), 0.0f, 0.1f);
		float dYaw = Math.abs((float) Math.atan2(Math.sin(yawRad - mlrsLastYawRad), Math.cos(yawRad - mlrsLastYawRad)));
		float dPitch = Math.abs(pitchRad - mlrsLastPitchRad);
		float[] vel = curr.vel();
		float speedMps = (float) Math.hypot(vel[0], vel[2]);
		int ammoDrop = (mlrsLastAmmo >= 0 && ammo < mlrsLastAmmo) ? (mlrsLastAmmo - ammo) : 0;
		IndirectFireSpec ind = spec.indirectFire();
		float settleS = (ind != null && Float.isFinite(ind.aimSettleTimeS()) && ind.aimSettleTimeS() > 0.1f)
			? ind.aimSettleTimeS()
			: 2.2f;
		mlrsDirectBloom = stepMlrsDirectBloom(mlrsDirectBloom, dYaw, dPitch, speedMps, ammoDrop, settleS, dtS);
		mlrsLastYawRad = yawRad;
		mlrsLastPitchRad = pitchRad;
		mlrsLastAmmo = ammo;
		mlrsLastFrameNs = frameNs;
	}

	static float stepMlrsDirectBloom(
		float currentBloom,
		float absDeltaYawRad,
		float absDeltaPitchRad,
		float speedMps,
		int ammoDrop,
		float aimSettleTimeS,
		float dtS
	) {
		float bloom = Float.isFinite(currentBloom)
			? Math.clamp(currentBloom, MLRS_BLOOM_MIN, MLRS_BLOOM_MAX)
			: MLRS_BLOOM_MIN;
		float slew = (Float.isFinite(absDeltaYawRad) ? Math.abs(absDeltaYawRad) : 0.0f)
			+ (Float.isFinite(absDeltaPitchRad) ? Math.abs(absDeltaPitchRad) : 0.0f);
		bloom += slew * 4.5f;
		if (ammoDrop > 0) {
			bloom += 0.95f * ammoDrop;
		}
		float spd = Float.isFinite(speedMps) ? Math.max(0.0f, speedMps) : 0.0f;
		float moveFloor = spd > 0.35f
			? Math.clamp(MLRS_BLOOM_MIN + spd * 0.28f, MLRS_BLOOM_MIN, MLRS_BLOOM_MAX)
			: MLRS_BLOOM_MIN;
		float settle = (Float.isFinite(aimSettleTimeS) && aimSettleTimeS > 0.1f) ? aimSettleTimeS : 2.2f;
		float dt = Float.isFinite(dtS) ? Math.max(0.0f, dtS) : 0.0f;
		float decay = ((MLRS_BLOOM_MAX - MLRS_BLOOM_MIN) / settle) * dt;
		bloom = Math.max(moveFloor, Math.min(MLRS_BLOOM_MAX, bloom) - decay);
		return Math.clamp(bloom, MLRS_BLOOM_MIN, MLRS_BLOOM_MAX);
	}

	private static int resolveMlrsAmmoCount(VehicleState curr) {
		int total = Math.max(0, curr.bustleAmmoCount()) + Math.max(0, curr.hullAmmoCount());
		if (total > 0) {
			return total;
		}
		int[] slots = curr.perSlotAmmo();
		if (slots != null) {
			for (int n : slots) {
				if (n > 0) {
					total += n;
				}
			}
		}
		return total;
	}

	private static void drawShadowedHLine(GuiGraphicsExtractor gfx, int x0, int x1, int y, int color) {
		gfx.horizontalLine(x0, x1, y + 1, SHADOW_STROKE);
		gfx.horizontalLine(x0, x1, y, color);
	}

	static boolean fitsInsideCompass(int labelX, int labelW, int compassLeft, int compassRight) {
		return labelX >= compassLeft + 3 && labelX + labelW <= compassRight - 3;
	}

	static String compactRcwsLabel(WeaponDef weapon) {
		if (weapon == null) {
			return "ДУМВ";
		}
		String id = weapon.id().toLowerCase(Locale.ROOT);
		if (id.contains("kord")) {
			return "КОРД 12.7";
		}
		if (id.contains("nsvt")) {
			return "НСВТ 12.7";
		}
		if (id.contains("dshk")) {
			return "ДШК 12.7";
		}
		if (id.contains("m2") || id.contains("crows")) {
			return "M2HB 12.7";
		}
		return weapon.ammoIds().isEmpty() ? "ДУМВ" : "ДУМВ " + compactAmmoTag(weapon.ammoIds().getFirst());
	}

	static String formatRcwsCaliberHeader(VehicleSpec spec, WeaponDef weapon) {
		ShellDef shell = resolveActiveShell(spec, weapon, 0);
		if (shell != null && Float.isFinite(shell.caliberMm()) && shell.caliberMm() > 0.0f) {
			return formatCaliberNumber(shell.caliberMm());
		}
		return "ПУЛ";
	}

	static String formatWeaponSlotCount(WeaponRole role, boolean active, boolean breechDamaged, int totalMainAmmo) {
		if (role == WeaponRole.RCWS_MG) {
			return "ГОТОВ";
		}
		if (breechDamaged && active) {
			return "ПОВР";
		}
		if (active) {
			return Integer.toString(Math.max(0, totalMainAmmo));
		}
		return totalMainAmmo <= 0 ? "0" : "---";
	}

	private static void drawCornerBrackets(
		GuiGraphicsExtractor gfx,
		int x,
		int y,
		int w,
		int h,
		int len,
		int color
	) {
		int x1 = x + w;
		int y1 = y + h;
		gfx.horizontalLine(x, x + len, y, color);
		gfx.verticalLine(x, y, y + len, color);
		gfx.horizontalLine(x1 - len, x1, y, color);
		gfx.verticalLine(x1, y, y + len, color);
		gfx.horizontalLine(x, x + len, y1, color);
		gfx.verticalLine(x, y1 - len, y1, color);
		gfx.horizontalLine(x1 - len, x1, y1, color);
		gfx.verticalLine(x1, y1 - len, y1, color);
	}

	private static void drawThickLineGpu(
		GuiGraphicsExtractor gfx,
		float x0, float y0,
		float x1, float y1,
		float thickness,
		int color
	) {
		float dx = x1 - x0;
		float dy = y1 - y0;
		float len = (float) Math.hypot(dx, dy);
		if (len < 0.5f) {
			int ix = Math.round(x0);
			int iy = Math.round(y0);
			gfx.fill(ix, iy, ix + 1, iy + 1, color);
			return;
		}
		int thick = Math.max(1, Math.round(thickness));
		int halfT = thick / 2;
		int iLen = Math.max(1, Math.round(len));
		gfx.pose().pushMatrix();
		gfx.pose().translate(x0, y0);
		gfx.pose().rotate((float) Math.atan2(dy, dx));
		gfx.fill(0, -halfT, iLen, thick - halfT, color);
		gfx.pose().popMatrix();
	}

	private static void drawArrowHeadGpu(
		GuiGraphicsExtractor gfx,
		float fromX, float fromY,
		float tipX, float tipY,
		float wingLen,
		int color
	) {
		float dx = tipX - fromX;
		float dy = tipY - fromY;
		float len = (float) Math.hypot(dx, dy);
		if (len < 3.0f) {
			return;
		}
		float baseAngle = (float) Math.atan2(dy, dx) + (float) Math.PI;
		float spread = 0.52f;
		float w1x = tipX + (float) Math.cos(baseAngle + spread) * wingLen;
		float w1y = tipY + (float) Math.sin(baseAngle + spread) * wingLen;
		float w2x = tipX + (float) Math.cos(baseAngle - spread) * wingLen;
		float w2y = tipY + (float) Math.sin(baseAngle - spread) * wingLen;
		drawThickLineGpu(gfx, tipX, tipY, w1x, w1y, 1.0f, color);
		drawThickLineGpu(gfx, tipX, tipY, w2x, w2y, 1.0f, color);
	}

	private static WeaponDef findPrimaryWeapon(VehicleSpec spec) {
		for (WeaponDef w : spec.weapons()) {
			if (w.role().isPrimary()) {
				return w;
			}
		}
		return spec.weapons().isEmpty() ? null : spec.weapons().getFirst();
	}

	private static WeaponDef findWeaponByRole(VehicleSpec spec, WeaponRole role) {
		for (WeaponDef w : spec.weapons()) {
			if (w.role() == role) {
				return w;
			}
		}
		return spec.weapons().isEmpty() ? null : spec.weapons().getFirst();
	}

	private static ShellDef resolveActiveShell(VehicleSpec spec, WeaponDef weapon, int slot) {
		if (spec == null || weapon == null || weapon.ammoIds().isEmpty()) {
			return null;
		}
		int idx = Math.clamp(slot, 0, weapon.ammoIds().size() - 1);
		return spec.findShell(weapon.ammoIds().get(idx)).orElse(null);
	}

	static String compactAmmoTag(String shellId) {
		return compactAmmoTag(null, shellId);
	}

	static String compactAmmoTag(VehicleSpec spec, String shellId) {
		if (shellId == null || shellId.isEmpty()) {
			return "СНАРЯД";
		}
		ShellDef def = spec != null ? spec.findShell(shellId).orElse(null) : null;
		if (def != null) {
			if (def.kind() == ShellKind.BULLET) {
				return formatCaliberNumber(def.caliberMm());
			}
			return microShellLabel(def.kind());
		}
		String lower = shellId.toLowerCase(Locale.ROOT);
		if (lower.startsWith("127") || lower.contains("12.7")) {
			return "12.7";
		}
		if (lower.startsWith("762") || lower.contains("7.62")) {
			return "7.62";
		}
		if (lower.startsWith("145") || lower.contains("14.5")) {
			return "14.5";
		}
		ShellKind guessed = guessShellKind(shellId);
		if (guessed != null) {
			return microShellLabel(guessed);
		}
		return shellId.length() > 6 ? shellId.substring(0, 6).toUpperCase(Locale.ROOT) : shellId.toUpperCase(Locale.ROOT);
	}

	private static String formatCaliberNumber(float cal) {
		if (!Float.isFinite(cal) || cal <= 0.0f) {
			return "ПУЛ";
		}
		int rounded = Math.round(cal);
		if (Math.abs(cal - rounded) < 0.05f) {
			return Integer.toString(rounded);
		}
		int tenths = Math.round(cal * 10.0f);
		if (Math.abs(cal * 10.0f - tenths) < 0.05f) {
			return String.format(Locale.ROOT, "%.1f", cal);
		}
		return String.format(Locale.ROOT, "%.2f", cal);
	}

	private static String formatCompactSeatLabel(SeatDef seatDef) {
		if (seatDef == null) {
			return "ЭКИПАЖ";
		}
		return switch (seatDef.role()) {
			case DRIVER_MAIN -> "МЕХВОД";
			case RCWS_MG -> "ДУМВ";
			case GUNNER_OVERRIDE -> "НАВОДЧИК";
			case COMMANDER_SIGHT -> "КОМАНДИР";
		};
	}

	private static String formatGear(byte gear) {
		if (gear == 0) {
			return "Н";
		}
		return gear < 0 ? "З" + (-gear) : "П" + gear;
	}

	private static String formatZoom(float zoom) {
		int rounded = Math.round(zoom);
		return Math.abs(zoom - rounded) < 0.05f
			? rounded + "x"
			: String.format(Locale.ROOT, "%.1fx", zoom);
	}

	private static double headingDegrees(double dx, double dz) {
		double deg = Math.toDegrees(Math.atan2(dx, -dz));
		return (deg % 360.0 + 360.0) % 360.0;
	}

	private static double wrapDegrees(double delta) {
		double wrapped = (delta + 180.0) % 360.0;
		if (wrapped < 0.0) {
			wrapped += 360.0;
		}
		return wrapped - 180.0;
	}

	private static String cardinalLabel(int deg) {
		return switch (Math.floorMod(deg, 360)) {
			case 0 -> "С";
			case 45 -> "СВ";
			case 90 -> "В";
			case 135 -> "ЮВ";
			case 180 -> "Ю";
			case 225 -> "ЮЗ";
			case 270 -> "З";
			case 315 -> "СЗ";
			default -> Integer.toString(deg);
		};
	}

	private static void recordQaHudRect(HudRect rect) {
		if (rect != null && QaBridgeServer.isActive()) {
			QaBridgeServer.telemetry().recordHudRect(rect.name(), rect.x(), rect.y(), rect.w(), rect.h());
		}
	}

	private static int withAlpha(int argb, float alphaScale) {
		int baseA = (argb >>> 24) & 0xFF;
		int a = Math.clamp(Math.round(baseA * Math.clamp(alphaScale, 0.0f, 1.0f)), 0, 255);
		return (a << 24) | (argb & 0x00FFFFFF);
	}

	private static int lerpColor(int c0, int c1, float t) {
		float cl = Math.clamp(t, 0.0f, 1.0f);
		int a = Math.round(((c0 >>> 24) & 0xFF) + (((c1 >>> 24) & 0xFF) - ((c0 >>> 24) & 0xFF)) * cl);
		int r = Math.round(((c0 >>> 16) & 0xFF) + (((c1 >>> 16) & 0xFF) - ((c0 >>> 16) & 0xFF)) * cl);
		int g = Math.round(((c0 >>> 8) & 0xFF) + (((c1 >>> 8) & 0xFF) - ((c0 >>> 8) & 0xFF)) * cl);
		int b = Math.round((c0 & 0xFF) + ((c1 & 0xFF) - (c0 & 0xFF)) * cl);
		return (Math.clamp(a, 0, 255) << 24)
			| (Math.clamp(r, 0, 255) << 16)
			| (Math.clamp(g, 0, 255) << 8)
			| Math.clamp(b, 0, 255);
	}
}
