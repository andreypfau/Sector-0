package com.sector0.client.weapon;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.math.Axis;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.protocol.Sector0Messages.PlayerWeaponVisualSync;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.uav.UavCameraState;
import com.sector0.client.weapon.WeaponAssetRegistry.WeaponModelAssets;
import com.sector0.client.weapon.WeaponClientState.WeaponActionAnim;
import com.sector0.client.weapon.WeaponProceduralPhysics.ObstructionPose;
import com.sector0.client.weapon.WeaponSpecLoader.AttachSlotKind;
import com.sector0.client.weapon.WeaponSpecLoader.FireMode;
import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponModelMeta;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.model.player.PlayerModel;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.player.AvatarRenderer;
import net.minecraft.client.renderer.entity.state.AvatarRenderState;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.FirstPersonHandsAndItemsRenderState;
import net.minecraft.client.renderer.state.level.PlayerRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.util.Mth;
import net.minecraft.world.entity.HumanoidArm;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.LightLayer;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix3f;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * 1st-person and 3rd-person modular Sector-0 firearm renderer ({@code 32 u = 1 m}, 1:1 physical world scale):
 * docks child {@code .geo.json} attachments onto canonical {@code slot_*} bone frames, folds M4 irons under
 * optics, drives moving rifle parts, applies procedural recoil / wall-obstruction / prone-crawl / customize
 * transforms, and renders the crisp {@code #FFFFFF} inverted-hull 3D outline on the targeted customization slot.
 */
public final class WeaponWorldRenderer {
	private static final float OUTLINE_SCALE = 1.045f;
	private static final float OUTLINE_NORMAL_PUSH_U = 0.065f;
	private static final int OUTLINE_COLOR_WHITE = 0xFFFFFFFF;
	private static final int EMPTY_SLOT_MARKER_ARGB = 0xDDFFFFFF;

	private WeaponWorldRenderer() {
	}

	public static boolean shouldHandleFirstPerson(ItemStack mainStack, ItemStack offStack) {
		String mainId = WeaponAssetRegistry.resolveHeldItemId(mainStack).orElse(null);
		return WeaponAssetRegistry.isWeaponId(mainId)
			|| WeaponAssetRegistry.isMagazineId(mainId)
			|| WeaponAssetRegistry.isAmmoBoxId(mainId);
	}

	/**
	 * Resolves every bone in a {@link GeoModel} in raw Bedrock geo-units (prior to X-mirror),
	 * preserving rigid child attachment docking without double-mirroring normals.
	 */
	public static Map<String, Matrix4f> resolveRawGeoBones(GeoModel geo, Map<String, BoneMotion> motions) {
		List<GeoBone> bones = geo.bones();
		Matrix4f[] cache = new Matrix4f[bones.size()];
		boolean[] visiting = new boolean[bones.size()];
		Map<String, BoneMotion> safeMotions = motions == null ? Map.of() : motions;
		for (int i = 0; i < bones.size(); i++) {
			resolveGeoBoneRecursive(i, geo, bones, safeMotions, visiting, cache);
		}
		Map<String, Matrix4f> out = new LinkedHashMap<>(bones.size());
		for (int i = 0; i < bones.size(); i++) {
			if (cache[i] != null) {
				out.put(bones.get(i).name(), cache[i]);
			}
		}
		return out;
	}

	private static Matrix4f resolveGeoBoneRecursive(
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
				Matrix4f resolved = resolveGeoBoneRecursive(parentIdx, geo, bones, motions, visiting, cache);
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

	public static void submitFirstPersonWeapon(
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
		String mainId = WeaponAssetRegistry.resolveHeldItemId(mainStack).orElse(null);
		if (mainId == null) {
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		int packedLight = resolveLocalPlayerLight(mc);
		AvatarRenderState avatarState = playerState.avatarRenderState;
		@SuppressWarnings("unchecked")
		AvatarRenderer<?> avatarRenderer = mc.getEntityRenderDispatcher().getRenderer(avatarState);
		Identifier skinTex = avatarState.skin.body().texturePath();
		float equipProgress = 1.0f - Mth.lerp(partialTicks, fph.oldMainHandHeight, fph.mainHandHeight);

		if (WeaponAssetRegistry.isMagazineId(mainId) || WeaponAssetRegistry.isAmmoBoxId(mainId)) {
			submitFirstPersonStandaloneProp(
				poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight, mainId, equipProgress
			);
			return;
		}
		if (!WeaponAssetRegistry.isWeaponId(mainId)) {
			return;
		}

		WeaponAssetRegistry reg = Sector0ClientMod.weaponAssetRegistry();
		WeaponModelAssets rifleAssets = reg.tryGetWeapon(mainId).orElse(null);
		if (rifleAssets == null) {
			return;
		}
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		WeaponProceduralPhysics phys = ws.physics();
		WeaponCatalog catalog = reg.catalog();
		List<String> attachments = ws.equippedAttachments();
		if (attachments.stream().allMatch(String::isEmpty)) {
			attachments = List.of(WeaponAssetRegistry.readWeaponAttachmentsFromNbt(mainStack, catalog));
		}

		boolean hasOptic = !attachments.get(AttachSlotKind.OPTIC.index()).isEmpty();
		Map<String, BoneMotion> baseMotions = buildRifleBoneMotions(rifleAssets, ws, hasOptic);
		Map<String, Matrix4f> rawBaseBones = resolveRawGeoBones(rifleAssets.geo(), baseMotions);
		float invU = 1.0f / rifleAssets.unitsPerMeter();
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);

		float adsT = smoothstep(ws.adsProgress01());
		float custT = smoothstep(ws.customizeProgress01());
		float obsT = phys.smoothedObstruction01();
		ObstructionPose obsPose = ws.obstructionPose();
		boolean crawling = ws.isLocalCrawling();
		boolean sprinting = ws.isSprintActive() && !ws.isCustomizeMode() && adsT < 0.1f;

		// Hipfire base vs ADS sight alignment in view space (-Z forward, +X right, +Y up)
		float hipX = 0.17f;
		float hipY = -0.175f - equipProgress * 0.45f;
		float hipZ = -0.35f;

		float adsEyeY = resolveAdsEyeOffsetMetersY(rifleAssets, attachments, ws.isBackupIronsActive());
		float adsX = 0.0f;
		float adsY = -adsEyeY;
		float adsZ = -0.21f;

		float posX = Mth.lerp(adsT, hipX, adsX);
		float posY = Mth.lerp(adsT, hipY, adsY);
		float posZ = Mth.lerp(adsT, hipZ, adsZ);
		float rotPitch = Mth.lerp(adsT, -0.5f, 0.0f);
		float rotYaw = Mth.lerp(adsT, 2.2f, 0.0f);
		float rotRoll = Mth.lerp(adsT, -1.8f, 0.0f);

		// Walk / crawl figure-8 bob + Lissajous breath + weight inertia lag
		float bobScale = (1.0f - adsT * 0.78f) * (1.0f - custT) * (ws.isLocalMounted() ? 0.15f : 1.0f);
		float bobPhase = phys.walkBobPhaseRad();
		float bobAmp = phys.walkBobStrength01() * bobScale;
		posX += (float) Math.sin(bobPhase) * 0.011f * bobAmp;
		posY += (float) Math.abs(Math.cos(bobPhase)) * 0.009f * bobAmp;
		rotRoll += (float) Math.sin(bobPhase) * 1.4f * bobAmp;

		float swayScale = 1.0f - custT;
		rotYaw += (phys.lagYawDeg() * (1.0f - adsT * 0.55f) + phys.breathSwayXDeg() * 1.8f) * swayScale;
		rotPitch += (phys.lagPitchDeg() * (1.0f - adsT * 0.55f) + phys.breathSwayYDeg() * 1.8f) * swayScale;

		// Layer 2 physical recoil spring kick (attenuated slightly in ADS for clear sight picture)
		float recoilPosScale = 1.0f - adsT * 0.35f;
		posZ += phys.springZM() * recoilPosScale;
		rotPitch += phys.springPitchDeg() * (1.0f - adsT * 0.45f);
		rotRoll += phys.springRollDeg();

		// Sprint Low-Ready
		if (sprinting) {
			posX -= 0.06f;
			posY -= 0.08f;
			rotYaw += 35.0f;
			rotPitch -= 15.0f;
			rotRoll += 12.0f;
		}

		// Active prone crawling: cradle rifle across chest with alternating elbow rhythm
		if (crawling && custT < 0.2f) {
			float crawlSway = (float) Math.sin(bobPhase);
			posX -= 0.07f;
			posY -= 0.06f + Math.abs(crawlSway) * 0.025f;
			rotYaw += 42.0f + crawlSway * 7.0f;
			rotPitch -= 12.0f;
			rotRoll += 24.0f + crawlSway * 10.0f;
		}

		// Two-stage Wall Obstruction (zero barrel wall clipping!)
		if (obsT > 0.005f && custT < 0.2f) {
			float stage1 = Math.clamp(obsT / 0.55f, 0.0f, 1.0f);
			posZ += 0.14f * stage1;
			if (obsT > 0.40f) {
				float stage2 = Math.clamp((obsT - 0.40f) / 0.45f, 0.0f, 1.0f);
				float s2 = smoothstep(stage2);
				if (obsPose == ObstructionPose.SIDE_TUCK) {
					posX -= 0.09f * s2;
					posY -= 0.06f * s2;
					rotPitch -= 38.0f * s2;
					rotYaw += 40.0f * s2;
					rotRoll += 22.0f * s2;
				} else {
					posX -= 0.03f * s2;
					posY += 0.02f * s2;
					rotPitch += 36.0f * s2;
					rotYaw += 14.0f * s2;
					rotRoll += 12.0f * s2;
				}
			}
		}

		// Diegetic H-customize sideways inspection pose (turns smoothly toward targeted slot!)
		if (custT > 0.001f) {
			float slotTurnYaw = switch (ws.selectedSlotKind()) {
				case TACTICAL_SIDE -> 76.0f;
				case MUZZLE -> 46.0f;
				case UNDERBARREL -> 64.0f;
				case MAG -> 60.0f;
				case OPTIC -> 54.0f;
			};
			float slotShiftX = switch (ws.selectedSlotKind()) {
				case MUZZLE -> -0.14f;
				case TACTICAL_SIDE, UNDERBARREL -> -0.06f;
				default -> 0.02f;
			};
			float slotShiftY = ws.selectedSlotKind() == AttachSlotKind.MAG ? -0.02f : -0.11f;
			posX = Mth.lerp(custT, posX, slotShiftX);
			posY = Mth.lerp(custT, posY, slotShiftY);
			posZ = Mth.lerp(custT, posZ, -0.46f);
			rotYaw = Mth.lerp(custT, rotYaw, slotTurnYaw);
			rotPitch = Mth.lerp(custT, rotPitch, 6.0f);
			rotRoll = Mth.lerp(custT, rotRoll, -8.0f);
		}

		// Subtle micro-kick on freshly swapped attachment
		float swapAnim = ws.attachSwapAnimS();
		if (swapAnim > 0.0f) {
			float pulse = (float) Math.sin((swapAnim / 0.42f) * Math.PI);
			posY -= 0.015f * pulse;
			rotRoll += 4.5f * pulse;
		}

		poseStack.pushPose();
		poseStack.rotateDegrees(Axis.XP, (fph.viewXRot - fph.xBob) * 0.08f * (1.0f - adsT * 0.7f));
		poseStack.rotateDegrees(Axis.YP, (fph.viewYRot - fph.yBob) * 0.08f * (1.0f - adsT * 0.7f));

		poseStack.translate(posX, posY, posZ);
		poseStack.rotateDegrees(Axis.YP, rotYaw);
		poseStack.rotateDegrees(Axis.XP, rotPitch);
		poseStack.rotateDegrees(Axis.ZP, rotRoll);

		// Render base rifle geometry (with thermal cherry / FLIR hot glow on barrel_assembly when heat01 > 0.72)
		boolean flirActive = Sector0ClientMod.opticsState().isFlirActive();
		float barrelHeat = ws.heat01();
		submitGeoModelWithHeat(poseStack, collector, rifleAssets, rawBaseBones, mirrorScale, packedLight, 0xFFFFFFFF, 0, barrelHeat, flirActive, false);

		// Render docked child attachments on canonical slot_* anchor frames + outline on selected slot in H mode
		boolean showOutline = ws.isCustomizeMode() && custT > 0.25f;
		AttachSlotKind targetSlot = ws.selectedSlotKind();
		Vector3f dynamicMuzzleLocalM = null;
		Vector3f gripLeftHandLocalM = null;

		for (AttachSlotKind slot : AttachSlotKind.ALL) {
			String attId = attachments.get(slot.index());
			Matrix4f slotFrameGeo = resolveAnchorFrameGeo(rifleAssets.geo(), rawBaseBones, slot.anchorBoneName());
			if (slotFrameGeo == null) {
				continue;
			}

			// Project slot screen coordinates for H customize card & crosshair targeting
			if (mc != null && mc.gameRenderer != null && mc.gameRenderer.mainCamera() != null) {
				projectViewPointToSlotAnchor(mc, poseStack.last().pose(), mirrorScale, slotFrameGeo, slot, ws);
			}

			boolean highlightThis = showOutline && slot == targetSlot;
			if (attId == null || attId.isEmpty()) {
				if (highlightThis) {
					submitEmptySlotWhiteMarker(poseStack, collector, mirrorScale, slotFrameGeo);
				}
				continue;
			}
			WeaponModelAssets attAssets = reg.tryGetAttachment(attId).orElse(null);
			if (attAssets == null) {
				continue;
			}
			Map<String, BoneMotion> attMotions = buildAttachmentBoneMotions(slot, attAssets, ws);
			Map<String, Matrix4f> rawAttBones = resolveRawGeoBones(attAssets.geo(), attMotions);
			Matrix4f attRootMeterMat = new Matrix4f(mirrorScale).mul(slotFrameGeo);

			// Slight vertical detach/snap offset during swap animation
			if (swapAnim > 0.0f && slot == ws.lastSwappedSlot()) {
				float drop = (swapAnim / 0.42f);
				attRootMeterMat.translate(0.0f, (slot == AttachSlotKind.OPTIC ? 0.9f : -0.9f) * drop * drop, 0.0f);
			}

			int skipMagRoundMask = (slot == AttachSlotKind.MAG) ? computeHiddenMagRoundMask(ws.magCountFor3DVisuals()) : 0;
			boolean isHotMuzzle = slot == AttachSlotKind.MUZZLE && barrelHeat > 0.72f;
			submitGeoModelWithHeat(poseStack, collector, attAssets, rawAttBones, attRootMeterMat, packedLight, 0xFFFFFFFF, skipMagRoundMask, isHotMuzzle ? barrelHeat : 0.0f, flirActive, isHotMuzzle);

			if (highlightThis) {
				submitWhiteInvertedHullOutline(poseStack, collector, attAssets.geo(), rawAttBones, attRootMeterMat, skipMagRoundMask);
			}

			if (slot == AttachSlotKind.OPTIC && !ws.isCustomizeMode() && WeaponOpticReticleRenderer.isCollimatorOptic(attId)) {
				Matrix4f reticleGeo = resolveAnchorFrameGeo(attAssets.geo(), rawAttBones, "reticle_plane");
				if (reticleGeo == null) {
					reticleGeo = resolveAnchorFrameGeo(attAssets.geo(), rawAttBones, "glass");
				}
				if (reticleGeo == null) {
					// Fallback slightly above rail anchor if model doesn't define a dedicated reticle bone
					reticleGeo = new Matrix4f().translation(0.0f, 1.05f, 0.0f);
				}
				WeaponOpticReticleRenderer.submitFirstPersonCollimatorReticle(
					poseStack, collector, attId, attRootMeterMat, reticleGeo, ws.isInfantryNvgActive(), ws.adsProgress01()
				);
			} else if (slot == AttachSlotKind.MUZZLE) {
				Matrix4f tipGeo = resolveAnchorFrameGeo(attAssets.geo(), rawAttBones, "muzzle_tip");
				if (tipGeo != null) {
					Vector3f p = new Vector3f();
					new Matrix4f(attRootMeterMat).mul(tipGeo).transformPosition(p);
					dynamicMuzzleLocalM = p;
				}
			} else if (slot == AttachSlotKind.UNDERBARREL) {
				Matrix4f handGeo = resolveAnchorFrameGeo(attAssets.geo(), rawAttBones, "hand_left_ik");
				if (handGeo != null) {
					Vector3f p = new Vector3f();
					new Matrix4f(attRootMeterMat).mul(handGeo).transformPosition(p);
					gripLeftHandLocalM = p;
				}
			}
		}

		// Record world-space muzzle tip & ejection port for server WeaponFireRequest & Phase 6 VFX
		if (dynamicMuzzleLocalM == null) {
			Matrix4f baseMuzzleGeo = resolveAnchorFrameGeo(rifleAssets.geo(), rawBaseBones, "muzzle_point");
			if (baseMuzzleGeo != null) {
				dynamicMuzzleLocalM = new Vector3f();
				new Matrix4f(mirrorScale).mul(baseMuzzleGeo).transformPosition(dynamicMuzzleLocalM);
			}
		}
		if (mc != null && mc.gameRenderer != null && mc.gameRenderer.mainCamera() != null) {
			Camera cam = mc.gameRenderer.mainCamera();
			if (dynamicMuzzleLocalM != null) {
				updateWorldMuzzleFromViewPose(cam, poseStack.last().pose(), dynamicMuzzleLocalM, ws);
			}
			Matrix4f ejectGeo = resolveAnchorFrameGeo(rifleAssets.geo(), rawBaseBones, "eject_port");
			if (ejectGeo != null) {
				Vector3f ejectLocalM = new Vector3f();
				new Matrix4f(mirrorScale).mul(ejectGeo).transformPosition(ejectLocalM);
				Vector3f ejectView = new Vector3f(ejectLocalM);
				poseStack.last().pose().transformPosition(ejectView);
				Vector3f worldOff = new Vector3f(ejectView).rotate(new Quaternionf(cam.rotation()));
				Vec3 cp = cam.position();
				ws.setLastEjectPortWorldPos(cp.x + worldOff.x, cp.y + worldOff.y, cp.z + worldOff.z);
			}
		}

		// Render 1P player arms anchored to pistol grip (hand_right_ik) and handguard/foregrip (hand_left_ik)
		if (!avatarState.isInvisible && avatarRenderer != null) {
			Vector3f rightIkM = resolveAnchorLocalMeters(rifleAssets.geo(), rawBaseBones, mirrorScale, "hand_right_ik", 0.0f, -0.04f, 0.01f);
			Vector3f leftIkM = gripLeftHandLocalM != null
				? gripLeftHandLocalM
				: resolveAnchorLocalMeters(rifleAssets.geo(), rawBaseBones, mirrorScale, "hand_left_ik", 0.0f, 0.02f, -0.28f);
			submitFirstPersonWeaponHands(
				poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight, rightIkM, leftIkM
			);
		}

		poseStack.popPose();
	}

	/**
	 * Submits 3rd-person firearm + all 5 docked child attachments on a player avatar, respecting
	 * wall-obstruction ({@code HighReady}/{@code SideTuck}) and prone crawl poses.
	 * Returns {@code true} if a Sector-0 firearm/mag/ammo-box was rendered.
	 */
	public static boolean submitThirdPersonWeapon(
		PlayerModel model,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		AvatarRenderState state,
		long nowMs
	) {
		if (model == null || state == null || state.isInvisible) {
			return false;
		}
		Minecraft mc = Minecraft.getInstance();
		int localId = mc != null && mc.player != null ? mc.player.getId() : Integer.MIN_VALUE;
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		WeaponAssetRegistry reg = Sector0ClientMod.weaponAssetRegistry();
		WeaponCatalog catalog = reg.catalog();

		PlayerWeaponVisualSync visual = state.id == localId
			? ws.getLocalWeaponVisual(localId).orElse(null)
			: ws.getRemoteWeaponVisual(state.id).orElse(null);

		String rightId = WeaponAssetRegistry.resolveHeldItemId(state.rightHandItemStack).orElse(null);
		String leftId = WeaponAssetRegistry.resolveHeldItemId(state.leftHandItemStack).orElse(null);
		String weaponId = visual != null && WeaponAssetRegistry.isWeaponId(visual.weaponId())
			? visual.weaponId()
			: (WeaponAssetRegistry.isWeaponId(rightId) ? rightId : (WeaponAssetRegistry.isWeaponId(leftId) ? leftId : null));

		if (weaponId == null) {
			String propId = (WeaponAssetRegistry.isMagazineId(rightId) || WeaponAssetRegistry.isAmmoBoxId(rightId))
				? rightId
				: ((WeaponAssetRegistry.isMagazineId(leftId) || WeaponAssetRegistry.isAmmoBoxId(leftId)) ? leftId : null);
			if (propId == null) {
				return false;
			}
			HumanoidArm arm = propId.equals(leftId) ? HumanoidArm.LEFT : HumanoidArm.RIGHT;
			submitThirdPersonStandaloneProp(model, poseStack, collector, packedLight, state, arm, propId);
			return true;
		}

		WeaponModelAssets rifleAssets = reg.tryGetWeapon(weaponId).orElse(null);
		if (rifleAssets == null) {
			return false;
		}
		List<String> attachments = visual != null
			? visual.equippedAttachments()
			: List.of(WeaponAssetRegistry.readWeaponAttachmentsFromNbt(
				weaponId.equals(leftId) ? state.leftHandItemStack : state.rightHandItemStack, catalog
			));
		boolean hasOptic = attachments.size() > AttachSlotKind.OPTIC.index()
			&& !attachments.get(AttachSlotKind.OPTIC.index()).isEmpty();

		Map<String, BoneMotion> motions = new HashMap<>();
		if (hasOptic && WeaponAssetRegistry.ID_M4A1_BLOCK2.equals(weaponId)) {
			float fold = (float) Math.toRadians(-90.0f);
			motions.put("irons_front", new BoneMotion(0, 0, 0, fold, 0, 0));
			motions.put("irons_rear", new BoneMotion(0, 0, 0, fold, 0, 0));
		}
		if (visual != null && visual.boltLockedOpen()) {
			motions.put("bolt_carrier", new BoneMotion(0, 0, 2.6f, 0, 0, 0));
		}

		Map<String, Matrix4f> rawBaseBones = resolveRawGeoBones(rifleAssets.geo(), motions);
		float invU = 1.0f / rifleAssets.unitsPerMeter();
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);

		float obs01 = visual != null ? visual.obstructionQ() / 255.0f : 0.0f;
		boolean crawling = ws.isEntityCrawling(state.id, localId);
		PlayerStance stance = ws.getEffectiveStance(state.id, localId);
		HumanoidArm holdArm = weaponId.equals(leftId) && !weaponId.equals(rightId)
			? HumanoidArm.LEFT
			: HumanoidArm.RIGHT;

		poseStack.pushPose();
		model.translateToHand(state, holdArm, poseStack);
		poseStack.rotateDegrees(Axis.XP, -90.0f);
		poseStack.rotateDegrees(Axis.YP, 180.0f);
		poseStack.translate(holdArm == HumanoidArm.LEFT ? -0.05f : 0.05f, -0.02f, -0.58f);

		// Reflect 3P wall obstruction so rifle lifts along wall instead of clipping into concrete!
		if (obs01 > 0.40f) {
			float s2 = Math.clamp((obs01 - 0.40f) / 0.45f, 0.0f, 1.0f);
			if (stance == PlayerStance.PRONE) {
				poseStack.rotateDegrees(Axis.XP, -36.0f * s2);
				poseStack.rotateDegrees(Axis.YP, 38.0f * s2);
			} else {
				poseStack.translate(0.0f, 0.04f * s2, 0.14f * s2);
				poseStack.rotateDegrees(Axis.XP, 52.0f * s2);
				poseStack.rotateDegrees(Axis.YP, 14.0f * s2);
			}
		} else if (crawling) {
			float t = (nowMs & 0xFFFFFL) * 0.001f;
			poseStack.rotateDegrees(Axis.YP, 45.0f + (float) Math.sin(t * 11.3f) * 8.0f);
			poseStack.rotateDegrees(Axis.XP, -14.0f);
		}

		boolean flir3p = Sector0ClientMod.opticsState().isFlirActive() || UavCameraState.shared().isFlirActive();
		float heat3p = visual != null ? visual.heatQ() / 255.0f : 0.0f;
		submitGeoModelWithHeat(poseStack, collector, rifleAssets, rawBaseBones, mirrorScale, packedLight, 0xFFFFFFFF, 0, heat3p, flir3p, false);
		for (AttachSlotKind slot : AttachSlotKind.ALL) {
			if (slot.index() >= attachments.size()) {
				continue;
			}
			String attId = attachments.get(slot.index());
			if (attId == null || attId.isEmpty()) {
				continue;
			}
			WeaponModelAssets attAssets = reg.tryGetAttachment(attId).orElse(null);
			Matrix4f slotFrameGeo = resolveAnchorFrameGeo(rifleAssets.geo(), rawBaseBones, slot.anchorBoneName());
			if (attAssets == null || slotFrameGeo == null) {
				continue;
			}
			Map<String, Matrix4f> rawAttBones = resolveRawGeoBones(attAssets.geo(), Map.of());
			Matrix4f attRootMeterMat = new Matrix4f(mirrorScale).mul(slotFrameGeo);
			boolean hotMuz = slot == AttachSlotKind.MUZZLE && heat3p > 0.72f;
			submitGeoModelWithHeat(poseStack, collector, attAssets, rawAttBones, attRootMeterMat, packedLight, 0xFFFFFFFF, 0, hotMuz ? heat3p : 0.0f, flir3p, hotMuz);
		}
		poseStack.popPose();
		return true;
	}

	private static void submitFirstPersonStandaloneProp(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderer<?> avatarRenderer,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		String itemId,
		float equipProgress
	) {
		WeaponAssetRegistry reg = Sector0ClientMod.weaponAssetRegistry();
		WeaponModelAssets assets = WeaponAssetRegistry.isAmmoBoxId(itemId)
			? reg.tryGetAmmo(itemId).orElse(null)
			: reg.tryGetAttachment(itemId).orElse(null);
		if (assets == null) {
			return;
		}
		Map<String, Matrix4f> rawBones = resolveRawGeoBones(assets.geo(), Map.of());
		float invU = 1.0f / assets.unitsPerMeter();
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);

		poseStack.pushPose();
		poseStack.translate(0.28f, -0.34f - equipProgress * 0.50f, -0.52f);
		poseStack.rotateDegrees(Axis.YP, -22.0f);
		poseStack.rotateDegrees(Axis.XP, 16.0f);
		poseStack.scale(1.45f, 1.45f, 1.45f);
		submitGeoModelRaw(poseStack, collector, assets, rawBones, mirrorScale, packedLight, 0xFFFFFFFF, null, false);
		poseStack.popPose();

		if (!avatarState.isInvisible && avatarRenderer != null) {
			poseStack.pushPose();
			poseStack.translate(0.48f, -0.58f - equipProgress * 0.50f, -0.52f);
			poseStack.rotateDegrees(Axis.YP, 42.0f);
			poseStack.rotateDegrees(Axis.XP, -22.0f);
			avatarRenderer.renderRightHand(poseStack, collector, packedLight, skinTex, avatarState.showRightSleeve);
			poseStack.popPose();
		}
	}

	private static void submitThirdPersonStandaloneProp(
		PlayerModel model,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		AvatarRenderState state,
		HumanoidArm arm,
		String itemId
	) {
		WeaponAssetRegistry reg = Sector0ClientMod.weaponAssetRegistry();
		WeaponModelAssets assets = WeaponAssetRegistry.isAmmoBoxId(itemId)
			? reg.tryGetAmmo(itemId).orElse(null)
			: reg.tryGetAttachment(itemId).orElse(null);
		if (assets == null) {
			return;
		}
		Map<String, Matrix4f> rawBones = resolveRawGeoBones(assets.geo(), Map.of());
		float invU = 1.0f / assets.unitsPerMeter();
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);
		poseStack.pushPose();
		model.translateToHand(state, arm, poseStack);
		poseStack.rotateDegrees(Axis.XP, -90.0f);
		poseStack.rotateDegrees(Axis.YP, 180.0f);
		poseStack.translate(arm == HumanoidArm.LEFT ? -0.05f : 0.05f, -0.04f, -0.56f);
		poseStack.scale(1.25f, 1.25f, 1.25f);
		submitGeoModelRaw(poseStack, collector, assets, rawBones, mirrorScale, packedLight, 0xFFFFFFFF, null, false);
		poseStack.popPose();
	}

	private static Map<String, BoneMotion> buildRifleBoneMotions(
		WeaponModelAssets rifleAssets,
		WeaponClientState ws,
		boolean hasOptic
	) {
		Map<String, BoneMotion> motions = new HashMap<>();
		String clip = switch (ws.actionAnim()) {
			case EQUIP -> "equip";
			case FIRE -> ws.isBoltLockedOpen() ? "fire_last_round" : "fire";
			case RELOAD_TACTICAL -> "reload_tactical";
			case RELOAD_DRY -> "reload_dry";
			case MAG_CHECK -> "mag_check";
			case FIRE_MODE_SWITCH -> "fire_mode_switch";
			case TACTICAL_TOGGLE -> "tactical_toggle";
			default -> ws.isCustomizeMode() ? "inspect_customize" : "idle";
		};
		float animT = ws.actionAnim() == WeaponActionAnim.IDLE
			? ((System.currentTimeMillis() & 0xFFFFFL) * 0.001f)
			: ws.actionAnimTimeS();
		motions.putAll(rifleAssets.animations().sampleAll(clip, animT));

		// Fold M4A1 flip-up irons -90 deg whenever an optic is mounted
		if (hasOptic && WeaponAssetRegistry.ID_M4A1_BLOCK2.equals(rifleAssets.id())) {
			float foldRad = (float) Math.toRadians(-90.0f);
			motions.put("irons_front", new BoneMotion(0, 0, 0, foldRad, 0, 0));
			motions.put("irons_rear", new BoneMotion(0, 0, 0, foldRad, 0, 0));
		}

		// Procedural bolt carrier kick / M4 bolt-hold-open lock
		float boltZ = ws.isBoltLockedOpen() ? 2.6f : ws.boltKickU();
		if (boltZ > 1e-3f) {
			BoneMotion prev = motions.getOrDefault("bolt_carrier", BoneMotion.ZERO);
			motions.put("bolt_carrier", new BoneMotion(prev.dx(), prev.dy(), prev.dz() + boltZ, prev.rotXRad(), prev.rotYRad(), prev.rotZRad()));
			if (WeaponAssetRegistry.ID_AK12_2023.equals(rifleAssets.id())) {
				BoneMotion ch = motions.getOrDefault("charging_handle", BoneMotion.ZERO);
				motions.put("charging_handle", new BoneMotion(ch.dx(), ch.dy(), ch.dz() + boltZ, ch.rotXRad(), ch.rotYRad(), ch.rotZRad()));
			}
		}

		// Procedural trigger pull
		if (ws.triggerPull01() > 1e-3f) {
			float trigRad = (float) Math.toRadians(22.0f * ws.triggerPull01());
			motions.put("trigger", new BoneMotion(0, 0, 0, trigRad, 0, 0));
		}

		// Fire selector angle by Semi/Auto
		float selRad = ws.fireMode() == FireMode.AUTO
			? (float) Math.toRadians(22.0f)
			: (float) Math.toRadians(-14.0f);
		motions.put("fire_selector", new BoneMotion(0, 0, 0, selRad, 0, 0));

		// M4 ejection port dust cover opens on first shot
		if (WeaponAssetRegistry.ID_M4A1_BLOCK2.equals(rifleAssets.id()) && ws.isEjectPortFlapOpen()) {
			motions.put("eject_port_flap", new BoneMotion(0, 0, 0, 0, 0, (float) Math.toRadians(-110.0f)));
		}

		return motions;
	}

	private static Map<String, BoneMotion> buildAttachmentBoneMotions(
		AttachSlotKind slot,
		WeaponModelAssets attAssets,
		WeaponClientState ws
	) {
		if (slot != AttachSlotKind.MAG) {
			return Map.of();
		}
		float fill01 = Math.clamp(
			ws.magCapFor3DVisuals() > 0 ? (float) ws.magCountFor3DVisuals() / (float) ws.magCapFor3DVisuals() : 0.0f,
			0.0f, 1.0f
		);
		Map<String, BoneMotion> out = new HashMap<>();
		out.put("follower", new BoneMotion(0.0f, -2.2f * fill01, 0.0f, 0.0f, 0.0f, 0.0f));
		out.put("spring_marker", new BoneMotion(0.0f, -2.2f * fill01, 0.0f, 0.0f, 0.0f, 0.0f));
		return out;
	}

	private static int computeHiddenMagRoundMask(int magCount) {
		int mask = 0;
		if (magCount < 1) {
			mask |= 1;
		}
		if (magCount < 2) {
			mask |= 2;
		}
		return mask;
	}

	private static Matrix4f resolveAnchorFrameGeo(GeoModel geo, Map<String, Matrix4f> rawGeoBones, String boneName) {
		GeoBone bone = geo.findBone(boneName).orElse(null);
		if (bone == null) {
			return null;
		}
		Matrix4f m = rawGeoBones.get(boneName);
		if (m == null) {
			return null;
		}
		float[] p = bone.pivot();
		return new Matrix4f(m).translate(p[0], p[1], p[2]);
	}

	private static Vector3f resolveAnchorLocalMeters(
		GeoModel geo,
		Map<String, Matrix4f> rawGeoBones,
		Matrix4f mirrorScale,
		String boneName,
		float fx,
		float fy,
		float fz
	) {
		Matrix4f frameGeo = resolveAnchorFrameGeo(geo, rawGeoBones, boneName);
		if (frameGeo == null) {
			return new Vector3f(fx, fy, fz);
		}
		Vector3f out = new Vector3f();
		new Matrix4f(mirrorScale).mul(frameGeo).transformPosition(out);
		return out;
	}

	private static float resolveAdsEyeOffsetMetersY(
		WeaponModelAssets rifleAssets,
		List<String> attachments,
		boolean backupIrons
	) {
		WeaponModelMeta meta = rifleAssets.meta();
		float invU = 1.0f / rifleAssets.unitsPerMeter();
		float ironY = (meta != null && meta.adsIronEyeOffsetU().length >= 2)
			? meta.adsIronEyeOffsetU()[1] * invU
			: 0.115f;
		String opticId = attachments.size() > AttachSlotKind.OPTIC.index()
			? attachments.get(AttachSlotKind.OPTIC.index())
			: "";
		if (opticId == null || opticId.isEmpty()) {
			return ironY;
		}
		return switch (opticId) {
			case "optic_1p87" -> (3.10f + 1.30f) * invU;
			case "optic_eotech_exps3" -> (3.10f + 1.30f) * invU;
			case "optic_1p78_kashtan" -> (3.10f + 1.38f) * invU;
			case "optic_acog_ta31" -> backupIrons ? ((3.10f + 2.05f) * invU) : ((3.10f + 1.38f) * invU);
			default -> ironY + 0.025f;
		};
	}

	private static void submitFirstPersonWeaponHands(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderer<?> avatarRenderer,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		Vector3f rightIkM,
		Vector3f leftIkM
	) {
		// Vanilla AvatarRenderer hand extends from shoulder (0,0,0) down to wrist (0,-0.62,0).
		// Rotate +X by ~102 deg and translate +0.62 along local Y so the fist grips the IK anchor
		// while the forearm extends cleanly back/down toward the player's shoulders, never blocking sightlines.
		poseStack.pushPose();
		poseStack.translate(rightIkM.x + 0.01f, rightIkM.y - 0.055f, rightIkM.z + 0.01f);
		poseStack.rotateDegrees(Axis.YP, -8.0f);
		poseStack.rotateDegrees(Axis.XP, 114.0f);
		poseStack.rotateDegrees(Axis.ZP, 4.0f);
		poseStack.scale(0.38f, 0.38f, 0.38f);
		poseStack.translate(0.0f, 0.62f, 0.0f);
		avatarRenderer.renderRightHand(poseStack, collector, packedLight, skinTex, avatarState.showRightSleeve);
		poseStack.popPose();

		poseStack.pushPose();
		poseStack.translate(leftIkM.x - 0.025f, leftIkM.y - 0.035f, leftIkM.z + 0.01f);
		poseStack.rotateDegrees(Axis.YP, 22.0f);
		poseStack.rotateDegrees(Axis.XP, 108.0f);
		poseStack.rotateDegrees(Axis.ZP, -12.0f);
		poseStack.scale(0.38f, 0.38f, 0.38f);
		poseStack.translate(0.0f, 0.62f, 0.0f);
		avatarRenderer.renderLeftHand(poseStack, collector, packedLight, skinTex, avatarState.showLeftSleeve);
		poseStack.popPose();
	}

	private static void submitGeoModelRaw(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		WeaponModelAssets assets,
		Map<String, Matrix4f> rawGeoBones,
		Matrix4f rootMeterMat,
		int packedLight,
		int tintArgb,
		String onlyBone,
		boolean skipHidden
	) {
		submitGeoModelWithRoot(poseStack, collector, assets, rawGeoBones, rootMeterMat, packedLight, tintArgb, 0);
	}

	private static void submitGeoModelWithRoot(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		WeaponModelAssets assets,
		Map<String, Matrix4f> rawGeoBones,
		Matrix4f rootMeterMat,
		int packedLight,
		int tintArgb,
		int skipMagRoundMask
	) {
		submitGeoModelWithHeat(poseStack, collector, assets, rawGeoBones, rootMeterMat, packedLight, tintArgb, skipMagRoundMask, 0.0f, false, false);
	}

	private static void submitGeoModelWithHeat(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		WeaponModelAssets assets,
		Map<String, Matrix4f> rawGeoBones,
		Matrix4f rootMeterMat,
		int packedLight,
		int tintArgb,
		int skipMagRoundMask,
		float heat01,
		boolean flirActive,
		boolean allBonesHot
	) {
		final Matrix4f rootCopy = new Matrix4f(rootMeterMat);
		final float hotFrac = heat01 > 0.72f ? Math.clamp((heat01 - 0.72f) / 0.28f, 0.0f, 1.0f) : 0.0f;
		final Identifier texId = (flirActive && hotFrac > 0.05f && allBonesHot)
			? Sector0ClientMod.decalAtlas().solidWhiteTextureId()
			: assets.textureId();
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(texId),
			(pose, vc) -> {
				Matrix4f basePose = pose.pose();
				Matrix3f baseNorm = pose.normal();
				Matrix4f worldMat = new Matrix4f();
				Matrix3f normalMat = new Matrix3f();
				Matrix3f boneRot = new Matrix3f();
				Vector3f pos = new Vector3f();
				Vector3f norm = new Vector3f();
				for (GeoBone bone : assets.geo().bones()) {
					if (isSkippedMagRoundBone(bone.name(), skipMagRoundMask)) {
						continue;
					}
					Matrix4f bmGeo = rawGeoBones.get(bone.name());
					if (bmGeo == null || bone.quads().isEmpty()) {
						continue;
					}
					boolean heatedBone = hotFrac > 0.01f && (allBonesHot || "barrel_assembly".equals(bone.name()));
					int boneLight = heatedBone
						? (flirActive ? LightCoordsUtil.FULL_BRIGHT : LightCoordsUtil.lightCoordsWithEmission(packedLight, Math.round(4.0f + hotFrac * 11.0f)))
						: packedLight;
					int boneTint = tintArgb;
					if (heatedBone) {
						if (flirActive) {
							boneTint = 0xFFFFFFFF;
						} else {
							// Dark cherry-red thermal glow tint on overheated barrel / suppressor
							int r = Math.clamp(Math.round(255.0f), 0, 255);
							int g = Math.clamp(Math.round(255.0f - hotFrac * 140.0f), 90, 255);
							int b = Math.clamp(Math.round(255.0f - hotFrac * 185.0f), 55, 255);
							boneTint = 0xFF000000 | (r << 16) | (g << 8) | b;
						}
					}
					worldMat.set(basePose).mul(rootCopy).mul(bmGeo);
					boneRot.set(rootCopy).mul(new Matrix3f(bmGeo));
					normalMat.set(baseNorm).mul(boneRot).scale(assets.unitsPerMeter());
					Sector0WorldRenderer.emitQuads(vc, bone.quads(), worldMat, normalMat, boneLight, boneTint, pos, norm);
				}
			}
		);
	}

	/**
	 * Crisp unlit {@code #FFFFFF} inverted-hull outline pass ({@code 1.045×} scale + slight outward normal extrusion
	 * with reversed vertex winding so back-face culling draws ONLY the clean silhouette rim around the 3D attachment).
	 */
	private static void submitWhiteInvertedHullOutline(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		GeoModel geo,
		Map<String, Matrix4f> rawGeoBones,
		Matrix4f rootMeterMat,
		int skipMagRoundMask
	) {
		Sector0ClientMod.decalAtlas().ensureUploaded();
		Identifier whiteTex = Sector0ClientMod.decalAtlas().solidWhiteTextureId();

		// Compute attachment center in attachment-local geo space for uniform 1.045x expansion
		float minX = Float.POSITIVE_INFINITY, minY = Float.POSITIVE_INFINITY, minZ = Float.POSITIVE_INFINITY;
		float maxX = Float.NEGATIVE_INFINITY, maxY = Float.NEGATIVE_INFINITY, maxZ = Float.NEGATIVE_INFINITY;
		Vector3f tmp = new Vector3f();
		for (GeoBone bone : geo.bones()) {
			if (isSkippedMagRoundBone(bone.name(), skipMagRoundMask)) {
				continue;
			}
			Matrix4f bmGeo = rawGeoBones.get(bone.name());
			if (bmGeo == null || bone.quads().isEmpty()) {
				continue;
			}
			for (BakedQuad q : bone.quads()) {
				for (BakedVertex v : q.vertices()) {
					bmGeo.transformPosition(tmp.set(v.x(), v.y(), v.z()));
					minX = Math.min(minX, tmp.x);
					minY = Math.min(minY, tmp.y);
					minZ = Math.min(minZ, tmp.z);
					maxX = Math.max(maxX, tmp.x);
					maxY = Math.max(maxY, tmp.y);
					maxZ = Math.max(maxZ, tmp.z);
				}
			}
		}
		if (!Float.isFinite(minX)) {
			return;
		}
		final float cx = (minX + maxX) * 0.5f;
		final float cy = (minY + maxY) * 0.5f;
		final float cz = (minZ + maxZ) * 0.5f;
		final Matrix4f rootCopy = new Matrix4f(rootMeterMat);

		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(whiteTex),
			(pose, vc) -> {
				Matrix4f basePose = pose.pose();
				Matrix4f expandMat = new Matrix4f(basePose)
					.mul(rootCopy)
					.translate(cx, cy, cz)
					.scale(OUTLINE_SCALE, OUTLINE_SCALE, OUTLINE_SCALE)
					.translate(-cx, -cy, -cz);
				Matrix4f boneWorld = new Matrix4f();
				Vector3f pos = new Vector3f();
				for (GeoBone bone : geo.bones()) {
					if (isSkippedMagRoundBone(bone.name(), skipMagRoundMask)) {
						continue;
					}
					Matrix4f bmGeo = rawGeoBones.get(bone.name());
					if (bmGeo == null || bone.quads().isEmpty()) {
						continue;
					}
					boneWorld.set(expandMat).mul(bmGeo);
					for (BakedQuad q : bone.quads()) {
						// Reversed winding (v3, v2, v1, v0) flips culling to back-faces -> pure white silhouette rim!
						BakedVertex[] rev = new BakedVertex[] {q.v3(), q.v2(), q.v1(), q.v0()};
						for (BakedVertex v : rev) {
							float vx = v.x() + q.nx() * OUTLINE_NORMAL_PUSH_U;
							float vy = v.y() + q.ny() * OUTLINE_NORMAL_PUSH_U;
							float vz = v.z() + q.nz() * OUTLINE_NORMAL_PUSH_U;
							boneWorld.transformPosition(pos.set(vx, vy, vz));
							vc.addVertex(
								pos.x, pos.y, pos.z,
								OUTLINE_COLOR_WHITE,
								0.5f, 0.5f,
								OverlayTexture.NO_OVERLAY,
								LightCoordsUtil.FULL_BRIGHT,
								0.0f, 1.0f, 0.0f
							);
						}
					}
				}
			}
		);
	}

	private static void submitEmptySlotWhiteMarker(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Matrix4f mirrorScale,
		Matrix4f slotFrameGeo
	) {
		Sector0ClientMod.decalAtlas().ensureUploaded();
		Identifier whiteTex = Sector0ClientMod.decalAtlas().solidWhiteTextureId();
		Matrix4f frameMeter = new Matrix4f(mirrorScale).mul(slotFrameGeo);
		float r = 0.55f; // ~1.7 cm crisp corner frame in geo units
		float t = 0.08f;

		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityTranslucent(whiteTex),
			(pose, vc) -> {
				Matrix4f m = new Matrix4f(pose.pose()).mul(frameMeter);
				Vector3f p = new Vector3f();
				emitWhiteBar(vc, m, -r, -t, -r, r, t, -r, EMPTY_SLOT_MARKER_ARGB, p);
				emitWhiteBar(vc, m, -r, -t, r, r, t, r, EMPTY_SLOT_MARKER_ARGB, p);
				emitWhiteBar(vc, m, -r, -t, -r, -r, t, r, EMPTY_SLOT_MARKER_ARGB, p);
				emitWhiteBar(vc, m, r, -t, -r, r, t, r, EMPTY_SLOT_MARKER_ARGB, p);
				emitWhiteBar(vc, m, -r, r - t, -r, r, r + t, -r, EMPTY_SLOT_MARKER_ARGB, p);
				emitWhiteBar(vc, m, -r, r - t, r, r, r + t, r, EMPTY_SLOT_MARKER_ARGB, p);
			}
		);
	}

	private static void emitWhiteBar(
		VertexConsumer vc,
		Matrix4f m,
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		int argb,
		Vector3f p
	) {
		float[][] pts = {{x0, y0, z0}, {x1, y0, z1}, {x1, y1, z1}, {x0, y1, z0}};
		for (int i = 0; i < 4; i++) {
			m.transformPosition(p.set(pts[i][0], pts[i][1], pts[i][2]));
			vc.addVertex(p.x, p.y, p.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0, 1, 0);
		}
		for (int i = 3; i >= 0; i--) {
			m.transformPosition(p.set(pts[i][0], pts[i][1], pts[i][2]));
			vc.addVertex(p.x, p.y, p.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0, -1, 0);
		}
	}

	private static void projectViewPointToSlotAnchor(
		Minecraft mc,
		Matrix4f weaponViewPose,
		Matrix4f mirrorScale,
		Matrix4f slotFrameGeo,
		AttachSlotKind slot,
		WeaponClientState ws
	) {
		Vector3f viewPt = new Vector3f();
		new Matrix4f(weaponViewPose).mul(mirrorScale).mul(slotFrameGeo).transformPosition(viewPt);
		if (!viewPt.isFinite() || viewPt.z >= -0.02f) {
			ws.updateSlotAnchor(slot, 0.0f, 0.0f, false);
			return;
		}
		var win = mc.getWindow();
		int guiW = Math.max(1, win.getGuiScaledWidth());
		int guiH = Math.max(1, win.getGuiScaledHeight());
		float aspect = (float) guiW / (float) guiH;
		float fovDeg = 70.0f;
		if (mc.options != null && mc.options.fov() != null) {
			fovDeg = Math.clamp(mc.options.fov().get().floatValue(), 30.0f, 110.0f);
		}
		float tanHalf = (float) Math.tan(Math.toRadians(fovDeg * 0.5));
		float ndcX = viewPt.x / (-viewPt.z * tanHalf * aspect);
		float ndcY = viewPt.y / (-viewPt.z * tanHalf);
		float sx = (ndcX * 0.5f + 0.5f) * guiW;
		float sy = (0.5f - ndcY * 0.5f) * guiH;
		boolean visible = Float.isFinite(sx) && Float.isFinite(sy)
			&& sx >= -32.0f && sx <= guiW + 32.0f && sy >= -32.0f && sy <= guiH + 32.0f;
		ws.updateSlotAnchor(slot, sx, sy, visible);
	}

	private static void updateWorldMuzzleFromViewPose(
		Camera cam,
		Matrix4f weaponViewPose,
		Vector3f muzzleLocalM,
		WeaponClientState ws
	) {
		Vector3f muzzleView = new Vector3f(muzzleLocalM);
		weaponViewPose.transformPosition(muzzleView);
		Vector3f fwdView = new Vector3f(0.0f, 0.0f, -1.0f);
		weaponViewPose.transformDirection(fwdView);
		if (fwdView.lengthSquared() > 1e-6f) {
			fwdView.normalize();
		} else {
			fwdView.set(0.0f, 0.0f, -1.0f);
		}

		Quaternionf camRot = new Quaternionf(cam.rotation());
		Vector3f worldOffset = new Vector3f(muzzleView).rotate(camRot);
		Vector3f worldFwd = new Vector3f(fwdView).rotate(camRot);
		if (worldFwd.lengthSquared() > 1e-6f) {
			worldFwd.normalize();
		}
		Vec3 camPos = cam.position();
		ws.setLastMuzzleWorldTransform(
			camPos.x + worldOffset.x,
			camPos.y + worldOffset.y,
			camPos.z + worldOffset.z,
			worldFwd.x, worldFwd.y, worldFwd.z
		);
	}

	private static boolean isSkippedMagRoundBone(String boneName, int skipMask) {
		if (skipMask == 0 || boneName == null) {
			return false;
		}
		if ((skipMask & 1) != 0 && "round_top_1".equals(boneName)) {
			return true;
		}
		return (skipMask & 2) != 0 && "round_top_2".equals(boneName);
	}

	private static float smoothstep(float t) {
		float c = Math.clamp(t, 0.0f, 1.0f);
		return c * c * (3.0f - 2.0f * c);
	}

	private static int resolveLocalPlayerLight(Minecraft mc) {
		if (mc != null && mc.level != null && mc.player != null) {
			ClientLevel level = mc.level;
			BlockPos bp = BlockPos.containing(mc.player.getX(), mc.player.getEyeY(), mc.player.getZ());
			int block = level.getBrightness(LightLayer.BLOCK, bp);
			int sky = level.getBrightness(LightLayer.SKY, bp);
			return LightCoordsUtil.pack(block, sky);
		}
		return LightCoordsUtil.FULL_BRIGHT;
	}
}
