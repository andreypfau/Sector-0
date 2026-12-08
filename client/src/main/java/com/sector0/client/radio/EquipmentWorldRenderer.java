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
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec.CabRadioDef;
import com.sector0.client.model.VehicleSpec.CabRadioStyle;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.DetailedZoneEntry;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.PeerMedicalVisualSync;
import com.sector0.client.protocol.Sector0Messages.PeerRadioVisual;
import com.sector0.client.protocol.Sector0Messages.RadioSpectrumSnapshot;
import com.sector0.client.radio.EquipmentAssetRegistry.EquipmentAssets;
import com.sector0.client.radio.RadioInteractionResolver.VehicleMountHit;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.vfx.MuzzleBlastPool;
import com.sector0.client.weapon.WeaponWorldRenderer;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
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
 * Renders 1st-person and 3rd-person held {@code tactical_radio} &amp; two-handed {@code ew_jammer_dome},
 * deployed/vehicle-mounted EW units, translucent green magnetic placement silhouettes,
 * live cab {@code radio_panel} highlights, and EW destruction electrical sparks.
 */
public final class EquipmentWorldRenderer {
	public record BoneMotion(float dx, float dy, float dz, float rotXRad, float rotYRad, float rotZRad) {
		public static final BoneMotion ZERO = new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f);
	}

	private static final Set<Integer> SEEN_DESTROYED_SPARK_IDS = new HashSet<>();

	private EquipmentWorldRenderer() {
	}

	public static void clearEphemeralState() {
		SEEN_DESTROYED_SPARK_IDS.clear();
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
	 * Submits custom 1st-person hands + 3D equipment models when holding {@code tactical_radio}
	 * or two-handed {@code ew_jammer_dome}.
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
		String equippedId = EquipmentAssetRegistry.resolveEquippedId(mainStack, offStack).orElse(null);
		String mainItemId = EquipmentAssetRegistry.resolveHeldItemId(mainStack).orElse(null);
		String offItemId = EquipmentAssetRegistry.resolveHeldItemId(offStack).orElse(null);
		boolean hasMedMain = MedicalAssetRegistry.isMedicalOrProvision(mainItemId);
		boolean hasMedOff = MedicalAssetRegistry.isMedicalOrProvision(offItemId);
		if (equippedId == null && !hasMedMain && !hasMedOff) {
			vanillaRenderer.submitHandsWithItems(partialTicks, poseStack, collector, playerState, fph);
			return;
		}
		if (equippedId == null) {
			Minecraft mc = Minecraft.getInstance();
			int packedLight = resolveLocalPlayerLight(mc, playerState);
			long nowMs = System.currentTimeMillis();
			AvatarRenderState avatarState = playerState.avatarRenderState;
			@SuppressWarnings("unchecked")
			AvatarRenderer<?> avatarRenderer = mc.getEntityRenderDispatcher().getRenderer(avatarState);
			Identifier skinTex = avatarState.skin.body().texturePath();
			poseStack.pushPose();
			poseStack.rotateDegrees(Axis.XP, (fph.viewXRot - fph.xBob) * 0.1f);
			poseStack.rotateDegrees(Axis.YP, (fph.viewYRot - fph.yBob) * 0.1f);
			if (hasMedMain && (fph.handRenderSelection == null || fph.handRenderSelection.renderMainHand)) {
				float eq = 1.0f - Mth.lerp(partialTicks, fph.oldMainHandHeight, fph.mainHandHeight);
				submitFirstPersonMedicalHand(
					poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
					avatarState.mainArm, mainItemId, eq, nowMs
				);
			}
			if (hasMedOff && (fph.handRenderSelection == null || fph.handRenderSelection.renderOffHand)) {
				float eq = 1.0f - Mth.lerp(partialTicks, fph.oldOffHandHeight, fph.offHandHeight);
				submitFirstPersonMedicalHand(
					poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
					avatarState.mainArm.getOpposite(), offItemId, eq, nowMs
				);
			}
			poseStack.popPose();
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

		if (EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(equippedId)) {
			boolean mainIsJammer = EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(
				EquipmentAssetRegistry.resolveHeldItemId(mainStack).orElse("")
			);
			float equipProgress = mainIsJammer
				? (1.0f - Mth.lerp(partialTicks, fph.oldMainHandHeight, fph.mainHandHeight))
				: (1.0f - Mth.lerp(partialTicks, fph.oldOffHandHeight, fph.offHandHeight));
			submitFirstPersonTwoHandedJammer(
				poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight, equipProgress, nowMs
			);
			poseStack.popPose();
			return;
		}

		// tactical_radio (single-handed in main or off hand; vanilla may still draw the other hand if non-empty!).
		String mainId = EquipmentAssetRegistry.resolveHeldItemId(mainStack).orElse(null);
		String offId = EquipmentAssetRegistry.resolveHeldItemId(offStack).orElse(null);
		boolean mainIsRadio = EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(mainId);
		boolean offIsRadio = EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(offId);

		if (mainIsRadio && (fph.handRenderSelection == null || fph.handRenderSelection.renderMainHand)) {
			float equipProgress = 1.0f - Mth.lerp(partialTicks, fph.oldMainHandHeight, fph.mainHandHeight);
			float swing = fph.attackHand == InteractionHand.MAIN_HAND ? avatarState.swingAnimation : 0.0f;
			submitFirstPersonTacticalRadioHand(
				poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
				avatarState.mainArm, equipProgress, swing, nowMs
			);
		}
		if (offIsRadio && (fph.handRenderSelection == null || fph.handRenderSelection.renderOffHand)) {
			float equipProgress = 1.0f - Mth.lerp(partialTicks, fph.oldOffHandHeight, fph.offHandHeight);
			float swing = fph.attackHand == InteractionHand.OFF_HAND ? avatarState.swingAnimation : 0.0f;
			submitFirstPersonTacticalRadioHand(
				poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
				avatarState.mainArm.getOpposite(), equipProgress, swing, nowMs
			);
		}
		poseStack.popPose();

		// Preserve vanilla rendering ONLY for the non-radio opposite hand if it holds a normal item.
		boolean needVanillaMain = !mainIsRadio && !mainStack.isEmpty()
			&& (fph.handRenderSelection == null || fph.handRenderSelection.renderMainHand);
		boolean needVanillaOff = !offIsRadio && !offStack.isEmpty()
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

	private static void submitFirstPersonTwoHandedJammer(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderer<?> avatarRenderer,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		float equipProgress,
		long nowMs
	) {
		Minecraft mc = Minecraft.getInstance();
		RadioClientState radioState = Sector0ClientMod.radioClientState();
		int localEntityId = mc != null && mc.player != null ? mc.player.getId() : Sector0ClientMod.worldState().localPlayerEntityId();
		EwJammerEntry carried = radioState.carriedJammer(localEntityId).orElse(null);
		boolean active = carried != null && carried.active();
		int jamMode = carried != null ? carried.jamMode() : RadioClientState.JAM_MODE_UAV_ONLY;
		int ledArgb = ewJammerLedArgb(active, jamMode, false, nowMs);

		double tSec = (nowMs & 0xFFFFFL) * 0.001;
		float breatheY = (float) Math.sin(tSec * 2.2) * 0.008f;
		float breatheRoll = (float) Math.cos(tSec * 1.6) * 0.9f;

		// Both forearms gripping the side frame using vanilla two-handed map arm geometry.
		if (!avatarState.isInvisible && avatarRenderer != null) {
			poseStack.pushPose();
			poseStack.translate(0.0f, -0.26f - equipProgress * 0.8f + breatheY, -0.72f);
			poseStack.rotateDegrees(Axis.XP, -22.0f);
			poseStack.rotateDegrees(Axis.YP, 90.0f);
			for (boolean rightSide : new boolean[] {false, true}) {
				float sideSign = rightSide ? 1.0f : -1.0f;
				poseStack.pushPose();
				poseStack.rotateDegrees(Axis.YP, 92.0f);
				poseStack.rotateDegrees(Axis.XP, 45.0f);
				poseStack.rotateDegrees(Axis.ZP, sideSign * -41.0f);
				poseStack.translate(sideSign * 0.30f, -1.10f, 0.45f);
				if (rightSide) {
					avatarRenderer.renderRightHand(poseStack, collector, packedLight, skinTex, avatarState.showRightSleeve);
				} else {
					avatarRenderer.renderLeftHand(poseStack, collector, packedLight, skinTex, avatarState.showLeftSleeve);
				}
				poseStack.popPose();
			}
			poseStack.popPose();
		}

		EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(EquipmentAssetRegistry.ID_EW_JAMMER_DOME).orElse(null);
		if (assets == null) {
			return;
		}
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(assets.geo(), assets.unitsPerMeter(), Map.of());

		poseStack.pushPose();
		poseStack.translate(0.0f, -0.36f - equipProgress * 0.8f + breatheY, -0.74f);
		poseStack.rotateDegrees(Axis.XP, 16.0f);
		poseStack.rotateDegrees(Axis.ZP, breatheRoll);
		poseStack.rotateDegrees(Axis.YP, 180.0f);
		poseStack.scale(0.84f, 0.84f, 0.84f);
		submitEquipmentModel(poseStack, collector, assets, boneMats, packedLight, 0xFFFFFFFF, "led_status", ledArgb, null, 0);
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

		if (!avatarState.isInvisible && avatarRenderer != null) {
			float f3 = -0.3f * swingSqrtSin;
			float f4 = 0.4f * Mth.sin(swingSqrt * (float) (Math.PI * 2.0));
			float f5 = -0.4f * swingSin;
			float f6 = Mth.sin(swingProgress * swingProgress * (float) Math.PI);
			poseStack.pushPose();
			poseStack.translate(
				sideSign * (f3 + 0.50f - (tx ? 0.08f : 0.0f)),
				f4 - 0.56f + equipProgress * -0.6f + txLift,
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
	 * Submits 3rd-person carried {@code tactical_radio} or two-handed {@code ew_jammer_dome} on a player avatar.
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
		if (model == null || state == null || state.isInvisible) {
			return;
		}
		// Render persistent 3D body dressings (plaster, bandage wrap, tourniquet, splint, tamponade) on limbs/torso.
		submitThirdPersonBodyDressings(model, poseStack, collector, packedLight, state);

		if (WeaponWorldRenderer.submitThirdPersonWeapon(model, poseStack, collector, packedLight, state, nowMs)) {
			return;
		}

		String mainId = EquipmentAssetRegistry.resolveHeldItemId(state.rightHandItemStack).orElse(null);
		String offId = EquipmentAssetRegistry.resolveHeldItemId(state.leftHandItemStack).orElse(null);
		PeerRadioVisual peer = radioState != null ? radioState.peerVisual(state.id).orElse(null) : null;

		// Render held medical/provision 3D items in 3rd-person hands (including backpack items during active peer anim).
		PeerMedicalVisualSync peerMed = Sector0ClientMod.worldState().peerMedicalVisual(state.id).orElse(null);
		int peerAnim = peerMed != null ? peerMed.animKind() : MedicalClientState.ANIM_NONE;
		boolean renderedRightMed = MedicalAssetRegistry.isMedicalOrProvision(mainId);
		boolean renderedLeftMed = MedicalAssetRegistry.isMedicalOrProvision(offId);
		if (renderedRightMed) {
			submitThirdPersonMedicalItem(model, poseStack, collector, packedLight, state, HumanoidArm.RIGHT, mainId, peerAnim, nowMs);
		}
		if (renderedLeftMed) {
			submitThirdPersonMedicalItem(model, poseStack, collector, packedLight, state, HumanoidArm.LEFT, offId, peerAnim, nowMs);
		}
		if (!renderedRightMed && !renderedLeftMed && peerAnim != MedicalClientState.ANIM_NONE
			&& MedicalAssetRegistry.isMedicalOrProvision(peerMed.heldItemId())) {
			submitThirdPersonMedicalItem(model, poseStack, collector, packedLight, state, state.mainArm, peerMed.heldItemId(), peerAnim, nowMs);
		}

		boolean hasJammer = EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(mainId)
			|| EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(offId)
			|| (peer != null && peer.jammerHeld());
		if (hasJammer) {
			EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(EquipmentAssetRegistry.ID_EW_JAMMER_DOME).orElse(null);
			if (assets == null) {
				return;
			}
			EwJammerEntry carried = radioState != null ? radioState.carriedJammer(state.id).orElse(null) : null;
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
			// Mounted directly in chest/forearm cradle at center-front of torso (`-Z` in player model coords).
			poseStack.translate(0.0f, 0.42f, -0.34f);
			poseStack.rotateDegrees(Axis.XP, 180.0f);
			poseStack.scale(0.84f, 0.84f, 0.84f);
			submitEquipmentModel(poseStack, collector, assets, boneMats, packedLight, 0xFFFFFFFF, "led_status", ledArgb, null, 0);
			poseStack.popPose();
			return;
		}

		// Single-handed tactical_radio (either item tag or peer visual fallback).
		boolean rightRadio = EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(mainId);
		boolean leftRadio = EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(offId);
		if (!rightRadio && !leftRadio && peer != null && peer.radioHeld()) {
			if (state.mainArm == HumanoidArm.RIGHT) {
				rightRadio = true;
			} else {
				leftRadio = true;
			}
		}
		if (!rightRadio && !leftRadio) {
			return;
		}
		EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry().tryGet(EquipmentAssetRegistry.ID_TACTICAL_RADIO).orElse(null);
		if (assets == null) {
			return;
		}
		int localId = Minecraft.getInstance() != null && Minecraft.getInstance().player != null
			? Minecraft.getInstance().player.getId()
			: Integer.MIN_VALUE;
		boolean isLocal = state.id == localId;
		boolean powerOn = isLocal
			? (radioState != null && radioState.handheldPower())
			: (peer != null && peer.radioPower());
		boolean tx = isLocal
			? (radioState != null && radioState.handheldTx())
			: (peer != null && peer.txActive());
		int ledArgb = tacticalRadioLedArgb(powerOn, tx, false, false, nowMs);
		Map<String, BoneMotion> motions = isLocal && radioState != null
			? buildLocalTacticalRadioMotions(radioState, nowMs)
			: Map.of("btn_ptt_side", new BoneMotion(tx ? -0.30f : 0.0f, 0, 0, 0, 0, 0));
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(assets.geo(), assets.unitsPerMeter(), motions);

		HumanoidArm[] arms = rightRadio && leftRadio
			? new HumanoidArm[] {HumanoidArm.RIGHT, HumanoidArm.LEFT}
			: new HumanoidArm[] {rightRadio ? HumanoidArm.RIGHT : HumanoidArm.LEFT};
		for (HumanoidArm arm : arms) {
			poseStack.pushPose();
			model.translateToHand(state, arm, poseStack);
			poseStack.rotateDegrees(Axis.XP, -92.0f);
			poseStack.rotateDegrees(Axis.YP, 180.0f);
			poseStack.translate((arm == HumanoidArm.LEFT ? -1.0f : 1.0f) / 16.0f, -0.05f, -0.60f);
			poseStack.scale(0.85f, 0.85f, 0.85f);
			submitEquipmentModel(poseStack, collector, assets, boneMats, packedLight, 0xFFFFFFFF, "led_status", ledArgb, null, 0);
			poseStack.popPose();
		}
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
		long nowMs
	) {
		MedicalModelAssets med = Sector0ClientMod.medicalAssetRegistry().tryGetByItemId(itemId).orElse(null);
		if (med == null) {
			return;
		}
		ProvisionLoopController prov = Sector0ClientMod.provisionLoopController();
		boolean activeProv = prov.isActive() && itemId.equals(prov.itemId());
		boolean isDrink = MedicalAssetRegistry.ID_WATER_BOTTLE.equals(itemId)
			|| MedicalAssetRegistry.ID_CANTEEN_WATER.equals(itemId)
			|| MedicalAssetRegistry.ID_ENERGY_DRINK.equals(itemId);
		FirstPersonHandOffset off = activeProv
			? MedicalPoseAnimator.computeFirstPersonProvisionOffset(prov.phase(), prov.phaseTimeS(), isDrink)
			: FirstPersonHandOffset.ZERO;
		String clipName = activeProv ? prov.activeClipName() : "idle";
		float animTime = activeProv ? prov.phaseTimeS() : ((nowMs & 0xFFFFFL) * 0.001f);
		Map<String, BoneMotion> motions = med.animations().sampleAll(clipName, animTime);
		Map<String, Matrix4f> boneMats = resolveEquipmentBones(med.geo(), med.unitsPerMeter(), motions);

		float sideSign = arm == HumanoidArm.RIGHT ? 1.0f : -1.0f;
		poseStack.pushPose();
		poseStack.translate(
			sideSign * (0.36f + off.dx()),
			-0.46f - equipProgress * 0.55f + off.dy(),
			-0.62f + off.dz()
		);
		poseStack.rotateDegrees(Axis.YP, sideSign * -18.0f + 180.0f + off.yawDeg());
		poseStack.rotateDegrees(Axis.XP, 10.0f + off.pitchDeg());
		poseStack.rotateDegrees(Axis.ZP, sideSign * -6.0f + off.rollDeg());
		poseStack.scale(0.90f, 0.90f, 0.90f);
		submitMedicalGeoModel(poseStack, collector, med, boneMats, packedLight);
		poseStack.popPose();

		// Render matching 1P bare sleeve forearm beneath held item
		poseStack.pushPose();
		poseStack.translate(sideSign * (0.54f + off.dx() * 0.6f), -0.62f - equipProgress * 0.55f + off.dy() * 0.6f, -0.58f + off.dz() * 0.6f);
		poseStack.rotateDegrees(Axis.YP, sideSign * 42.0f);
		poseStack.rotateDegrees(Axis.XP, -22.0f + off.pitchDeg() * 0.35f);
		if (arm == HumanoidArm.RIGHT) {
			avatarRenderer.renderRightHand(poseStack, collector, packedLight, skinTex, avatarState.showRightSleeve);
		} else {
			avatarRenderer.renderLeftHand(poseStack, collector, packedLight, skinTex, avatarState.showLeftSleeve);
		}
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
	 * sparks on {@code justDestroyed}, and renders the translucent green magnetic placement silhouette.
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

		// Translucent green magnetic placement silhouette when unseated, alive player holds ew_jammer_dome looking at a vehicle <= 3.8 m.
		Minecraft mc = Minecraft.getInstance();
		ClientLevel clipLevel = level != null ? level : (mc != null ? mc.level : null);
		if (mc != null && mc.player != null && clipLevel != null && worldState.localSeat().isEmpty()) {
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
		Sector0ClientMod.decalAtlas().ensureUploaded();
		Identifier whiteTex = Sector0ClientMod.decalAtlas().solidWhiteTextureId();
		Map<String, Matrix4f> jammerBones = resolveEquipmentBones(jammerAssets.geo(), jammerAssets.unitsPerMeter(), Map.of());

		double[] hp = hit.worldPos();
		float[] hn = hit.worldNormal();
		Quaternionf orient = orientationFromNormalAndYaw(hn[0], hn[1], hn[2], hit.yawRad());
		float pulse = 0.75f + 0.25f * (float) Math.sin((nowMs * 0.001) * Math.PI * 2.0 * 3.0);
		int fillArgb = ((Math.round(0x6C * pulse) & 0xFF) << 24) | 0x38FF78;

		poseStack.pushPose();
		poseStack.translate(hp[0] - cam.x + hn[0] * 0.01f, hp[1] - cam.y + hn[1] * 0.01f, hp[2] - cam.z + hn[2] * 0.01f);
		poseStack.rotate(orient);
		poseStack.scale(1.03f, 1.03f, 1.03f);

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
				for (GeoBone bone : jammerAssets.geo().bones()) {
					Matrix4f bm = jammerBones.get(bone.name());
					if (bm == null || bone.quads().isEmpty()) {
						continue;
					}
					worldMat.set(basePose).mul(bm);
					boneRot.set(bm);
					normalMat.set(baseNorm).mul(boneRot).scale(jammerAssets.unitsPerMeter());
					Sector0WorldRenderer.emitQuads(vc, bone.quads(), worldMat, normalMat, LightCoordsUtil.FULL_BRIGHT, fillArgb, pos, norm);
				}
			}
		);
		poseStack.popPose();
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
		Sector0ClientMod.decalAtlas().ensureUploaded();
		Identifier whiteTex = Sector0ClientMod.decalAtlas().solidWhiteTextureId();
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
				// Four glowing border strips on the crew-facing front of the cab faceplate.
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
		if (assets == null || boneMats == null || boneMats.isEmpty()) {
			return;
		}
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(assets.textureId()),
			(pose, vc) -> {
				Matrix4f basePose = pose.pose();
				Matrix3f baseNorm = pose.normal();
				Matrix4f worldMat = new Matrix4f();
				Matrix3f normalMat = new Matrix3f();
				Matrix3f boneRot = new Matrix3f();
				Vector3f pos = new Vector3f();
				Vector3f norm = new Vector3f();
				for (GeoBone bone : assets.geo().bones()) {
					String name = bone.name();
					if (name.equals(ledBoneName) || name.equals(screenBoneName)) {
						continue;
					}
					Matrix4f bm = boneMats.get(name);
					if (bm == null || bone.quads().isEmpty()) {
						continue;
					}
					worldMat.set(basePose).mul(bm);
					boneRot.set(bm);
					normalMat.set(baseNorm).mul(boneRot).scale(assets.unitsPerMeter());
					Sector0WorldRenderer.emitQuads(vc, bone.quads(), worldMat, normalMat, packedLight, tintArgb, pos, norm);
				}
			}
		);

		if (ledBoneName != null) {
			GeoBone ledBone = assets.geo().findBone(ledBoneName).orElse(null);
			Matrix4f ledMat = boneMats.get(ledBoneName);
			if (ledBone != null && ledMat != null && !ledBone.quads().isEmpty()) {
				Sector0ClientMod.decalAtlas().ensureUploaded();
				Identifier whiteTex = Sector0ClientMod.decalAtlas().solidWhiteTextureId();
				collector.submitCustomGeometry(
					poseStack,
					RenderTypes.entityCutoutCull(whiteTex),
					(pose, vc) -> {
						Matrix4f worldMat = new Matrix4f(pose.pose()).mul(ledMat);
						Matrix3f normalMat = new Matrix3f(pose.normal()).mul(new Matrix3f(ledMat)).scale(assets.unitsPerMeter());
						Sector0WorldRenderer.emitQuads(
							vc, ledBone.quads(), worldMat, normalMat,
							LightCoordsUtil.FULL_BRIGHT, ledArgb, new Vector3f(), new Vector3f()
						);
					}
				);
			}
		}

		if (screenBoneName != null) {
			GeoBone scrBone = assets.geo().findBone(screenBoneName).orElse(null);
			Matrix4f scrMat = boneMats.get(screenBoneName);
			if (scrBone != null && scrMat != null && !scrBone.quads().isEmpty()) {
				Sector0ClientMod.decalAtlas().ensureUploaded();
				Identifier whiteTex = Sector0ClientMod.decalAtlas().solidWhiteTextureId();
				collector.submitCustomGeometry(
					poseStack,
					RenderTypes.entityCutoutCull(whiteTex),
					(pose, vc) -> {
						Matrix4f worldMat = new Matrix4f(pose.pose()).mul(scrMat);
						Matrix3f normalMat = new Matrix3f(pose.normal()).mul(new Matrix3f(scrMat)).scale(assets.unitsPerMeter());
						Sector0WorldRenderer.emitQuads(
							vc, scrBone.quads(), worldMat, normalMat,
							LightCoordsUtil.FULL_BRIGHT, screenArgb, new Vector3f(), new Vector3f()
						);
					}
				);
			}
		}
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
