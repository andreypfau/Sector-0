package com.sector0.client.weapon;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.math.Axis;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.PlayerWeaponVisualSync;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import com.sector0.client.render.ArticulatedPlayerPose.PoseInput;
import com.sector0.client.render.ArticulatedPlayerRenderer.ArticulatedHandAnchors;
import com.sector0.client.render.ArticulatedPlayerRenderer.ArticulatedSkeleton11;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.ThermalGlowColor;
import com.sector0.client.uav.UavCameraState;
import com.sector0.client.weapon.WeaponAssetRegistry.WeaponModelAssets;
import com.sector0.client.weapon.WeaponClientState.WeaponActionAnim;
import com.sector0.client.weapon.WeaponSpecLoader.AttachSlotKind;
import com.sector0.client.weapon.WeaponSpecLoader.AttachmentDef;
import com.sector0.client.weapon.WeaponSpecLoader.FireMode;
import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponModelMeta;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.model.player.PlayerModel;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.player.LocalPlayer;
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
import net.minecraft.world.entity.player.PlayerModelType;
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
	private static final float WEAPON_1P_SCALE = 1.28f;
	private static final float WEAPON_1P_PISTOL_SCALE = 1.18f;
	private static final float WEAPON_3P_SCALE = 1.44f;
	private static final float WEAPON_3P_PISTOL_SCALE = 1.40f;

	public static float weapon1pScale(String weaponId) {
		return WeaponAssetRegistry.isPistolId(weaponId) ? WEAPON_1P_PISTOL_SCALE : WEAPON_1P_SCALE;
	}

	public static float weapon3pScale(String weaponId) {
		return WeaponAssetRegistry.isPistolId(weaponId) ? WEAPON_3P_PISTOL_SCALE : WEAPON_3P_SCALE;
	}
	public static final Identifier MUZZLE_FLASH_PIXEL_ATLAS =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "textures/vfx/muzzle_flash_pixel_atlas.png");
	public static final int SKIP_BONE_IRONS_REAR = 4;
	public static final int SKIP_BONE_IRONS_FRONT = 8;

	private static final Vector3f smoothed1PLeftFistM = new Vector3f();
	private static boolean hasSmoothed1PLeftFist;
	private static long last1PLeftFistNs;
	private static WeaponActionAnim last1PLeftFistAction = WeaponActionAnim.IDLE;

	private record ScopeInteriorCull(
		float lensCenterX,
		float lensCenterY,
		float lensRearZ,
		float eyeZ,
		float ocularRadiusU
	) {
	}

	/**
	 * Computes skipped base-rifle iron-sight bone bits when an optic is mounted:
	 * on {@code ak12_2023}, removes the rail-mounted diopter {@code irons_rear} whenever any optic is mounted
	 * (preventing collision with {@code 1P78} {@code ocular_rim}) and optically defocuses {@code irons_front}
	 * during 1st-person magnified ADS so the front sight hood never blocks the lower prism reticle.
	 */
	public static int computeSkippedRifleSightMask(
		String rifleId,
		String opticId,
		float adsProgress01,
		boolean backupIronsActive,
		boolean firstPerson
	) {
		if (opticId == null || opticId.isEmpty()) {
			return 0;
		}
		boolean hideWithOptic = WeaponAssetRegistry.ID_AK12_2023.equals(rifleId)
			|| WeaponAssetRegistry.ID_AWM_338.equals(rifleId)
			|| WeaponAssetRegistry.ID_SVDS.equals(rifleId);
		if (!hideWithOptic) {
			return 0;
		}
		int mask = SKIP_BONE_IRONS_REAR;
		if (WeaponAssetRegistry.ID_AWM_338.equals(rifleId)) {
			// AWM low-profile backup front post hides whenever a long sniper scope is mounted
			mask |= SKIP_BONE_IRONS_FRONT;
		} else if (firstPerson
			&& WeaponOpticReticleRenderer.isMagnifiedOcular3DActive(opticId, backupIronsActive, adsProgress01, false)
			&& adsProgress01 > 0.35f) {
			mask |= SKIP_BONE_IRONS_FRONT;
		}
		return mask;
	}

	private static float boltHoldOpenTravelU(String weaponId) {
		if (WeaponAssetRegistry.ID_GLOCK17.equals(weaponId)) {
			return 2.05f;
		}
		if (WeaponAssetRegistry.ID_DEAGLE_50.equals(weaponId)) {
			return 2.35f;
		}
		return 2.60f;
	}

	/**
	 * True when a forward {@code scope_body} quad projects strictly inside the rear ocular glass aperture cone
	 * in 1st-person magnified ADS (preventing a dark narrow straw tunnel from occluding the ~37% lens window),
	 * while keeping {@code ocular_rim}, {@code mount}, {@code fiber_tube_red}, and exterior parts 100% solid.
	 */
	public static final float SCOPE_INTERIOR_CULL_MIN_ADS = 0.88f;
	public static final float MIN_ADS_OCULAR_NEAR_CLEARANCE_M = 0.084f;

	public static boolean isScopeCullableBone(String boneName) {
		if (boneName == null || boneName.isEmpty()) {
			return false;
		}
		return switch (boneName) {
			case "scope_body", "handguard", "barrel_assembly",
				"muzzle_body", "mount_clamp", "mount", "irons_front", "irons_rear",
				"brake_body", "side_baffles", "crown_teeth",
				"qd_collar", "can_body", "endcap_bore",
				"collar", "prongs", "locking_collar", "can_body_fde",
				"housing_fde", "housing_black", "vis_emitter", "ir_illuminator",
				"ir_emitter", "mode_dial", "mode_knob", "mount_offset", "bezel_head" -> true;
			default -> false;
		};
	}

	/**
	 * Returns a non-positive view-space Z delta that pushes the 1st-person weapon forward whenever any rear
	 * receiver/scope point approaches closer than {@code minClearanceM} to Minecraft's {@code 0.05 m} near plane.
	 */
	public static float computeNearPlaneSafePosZDelta(float maxRearViewZ, float minClearanceM) {
		if (!Float.isFinite(maxRearViewZ) || !Float.isFinite(minClearanceM) || minClearanceM <= 0.0f) {
			return 0.0f;
		}
		float limitZ = -minClearanceM;
		return maxRearViewZ > limitZ ? (limitZ - maxRearViewZ) : 0.0f;
	}

	/**
	 * Clamps 1st-person view-space {@code posZ} during ADS so the rear-most optic ocular rim never crosses
	 * Minecraft's {@code 0.05 m} near-clip plane under heavy recoil, crouch, or mid-ADS arc motion.
	 */
	public static float clampAdsViewPosZForNearPlane(float posZ, float adsEyeAnchorLocalZM, float adsT) {
		if (adsT <= 0.05f || !Float.isFinite(posZ) || !Float.isFinite(adsEyeAnchorLocalZM)) {
			return posZ;
		}
		float maxSafePosZ = -MIN_ADS_OCULAR_NEAR_CLEARANCE_M - adsEyeAnchorLocalZM;
		return Math.min(posZ, maxSafePosZ);
	}

	private static boolean pointInsideScopeCone(
		float px, float py, float pz,
		float lensCenterX, float lensCenterY, float lensRearZ, float eyeZ, float lensTan
	) {
		if (pz >= lensRearZ - 0.12f) {
			return false;
		}
		float dz = eyeZ - pz;
		if (dz <= 0.10f) {
			return false;
		}
		float r = (float) Math.hypot(px - lensCenterX, py - lensCenterY);
		return (r / dz) < lensTan;
	}

	public static boolean shouldCullScopeInteriorQuadInAds(
		String boneName,
		BakedQuad q,
		float lensCenterX,
		float lensCenterY,
		float lensRearZ,
		float eyeZ,
		float ocularRadiusU
	) {
		if (!isScopeCullableBone(boneName) || q == null || eyeZ <= lensRearZ + 0.10f || ocularRadiusU <= 0.05f) {
			return false;
		}
		float lensTan = (ocularRadiusU * 1.18f) / (eyeZ - lensRearZ);
		float qx = (q.v0().x() + q.v1().x() + q.v2().x() + q.v3().x()) * 0.25f;
		float qy = (q.v0().y() + q.v1().y() + q.v2().y() + q.v3().y()) * 0.25f;
		float qz = (q.v0().z() + q.v1().z() + q.v2().z() + q.v3().z()) * 0.25f;
		if (pointInsideScopeCone(qx, qy, qz, lensCenterX, lensCenterY, lensRearZ, eyeZ, lensTan)) {
			return true;
		}
		// For long forward rifle/rail/muzzle quads whose centroid sits outside the cone while a forward corner
		// pierces the lower lens aperture, test all 4 corners as well!
		if (!"scope_body".equals(boneName)) {
			return pointInsideScopeCone(q.v0().x(), q.v0().y(), q.v0().z(), lensCenterX, lensCenterY, lensRearZ, eyeZ, lensTan)
				|| pointInsideScopeCone(q.v1().x(), q.v1().y(), q.v1().z(), lensCenterX, lensCenterY, lensRearZ, eyeZ, lensTan)
				|| pointInsideScopeCone(q.v2().x(), q.v2().y(), q.v2().z(), lensCenterX, lensCenterY, lensRearZ, eyeZ, lensTan)
				|| pointInsideScopeCone(q.v3().x(), q.v3().y(), q.v3().z(), lensCenterX, lensCenterY, lensRearZ, eyeZ, lensTan);
		}
		return false;
	}

	/** Pure pose descriptor used by 1P customize mode and 3P prone alignment (exposed for unit verification). */
	public record RiflePoseTransform(
		float tx, float ty, float tz,
		float pitchDeg, float yawDeg, float rollDeg
	) {
	}

	public static RiflePoseTransform computeFirstPersonCustomizePose(float gazeX, float gazeY) {
		// Muzzle points forward-left (~32 deg) and slightly up (+13 deg), canted gently (-14 deg roll) so the
		// entire left profile, top rail, handguard, magazine, and muzzle stay inside the viewport with both hands gripping.
		return new RiflePoseTransform(
			0.115f - gazeX * 0.036f,
			-0.105f + gazeY * 0.026f,
			-0.340f,
			13.0f - gazeY * 9.0f,
			32.0f - gazeX * 12.0f,
			-14.0f - gazeX * 4.0f
		);
	}

	public static RiflePoseTransform computeThirdPersonProneRiflePose(
		float proneT,
		float crawlAmp,
		float crawlPhase,
		float armSign
	) {
		float pt = Math.clamp(proneT, 0.0f, 1.0f);
		float ca = Math.clamp(crawlAmp, 0.0f, 1.0f) * pt;
		float sway = Mth.sin(crawlPhase);
		// Stationary prone: lift rifle cleanly above forearm, level forward downrange;
		// Crawling prone: cradle inward (-X, -YP) across BOTH forearms above the grass instead of sticking sideways/buried.
		return new RiflePoseTransform(
			armSign * (-0.045f * pt - 0.095f * ca),
			0.075f * pt + 0.015f * ca,
			-0.025f * pt - 0.045f * ca,
			6.0f * pt + (4.0f + Math.abs(sway) * 2.0f) * ca,
			armSign * (-4.0f * pt - (26.0f - sway * 5.0f) * ca),
			armSign * (-18.0f + sway * 4.0f) * ca
		);
	}

	private record PropBoundsGeo(
		float cx, float cy, float cz,
		float sizeX, float sizeY, float sizeZ,
		float maxExtent
	) {
	}

	private record ReloadPoseState(
		float weaponDxM, float weaponDyM, float weaponDzM,
		float weaponPitchDeg, float weaponYawDeg, float weaponRollDeg,
		float magOffsetYM, float magOffsetZM, float magPitchDeg, boolean hideMag,
		float boltPullU, boolean overrideBoltZ, float boltCatchPressU,
		float leftHandBlend, Vector3f leftHandOverrideM
	) {
		static final ReloadPoseState NONE = new ReloadPoseState(
			0, 0, 0, 0, 0, 0, 0, 0, 0, false, 0, false, 0, 0, null
		);
	}

	private static final ConcurrentHashMap<String, PropBoundsGeo> PROP_BOUNDS_CACHE = new ConcurrentHashMap<>();

	/**
	 * Shared travel-driven prone/crawl state so {@code AvatarRendererMixin}, {@code PlayerModelMixin},
	 * and 3rd-person firearm rendering stay 100% phase-locked with zero limb skating.
	 */
	public record ProneAnimParams(
		float proneT,
		boolean downed,
		boolean holdingWeapon,
		boolean leftHandWeapon,
		float crawlAmp,
		float crawlPhase
	) {
		public static final ProneAnimParams NONE = new ProneAnimParams(0.0f, false, false, false, 0.0f, 0.0f);
	}

	public static ProneAnimParams resolveProneAnimParams(AvatarRenderState state) {
		if (state == null) {
			return ProneAnimParams.NONE;
		}
		Minecraft mc = Minecraft.getInstance();
		int localId = mc != null && mc.player != null ? mc.player.getId() : Integer.MIN_VALUE;
		boolean isLocal = state.id == localId;
		var worldState = Sector0ClientMod.worldState();
		boolean downed = (isLocal && worldState.localDetailedMedical()
				.map(d -> d.lifeState() == LifeStateKind.DOWNED)
				.orElse(false))
			|| worldState.localMedical(state.id)
				.map(m -> m.lifeState() == LifeStateKind.DOWNED)
				.orElse(false);

		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		float proneT = downed
			? 1.0f
			: (isLocal
				? ws.physics().proneProgress01()
				: (ws.getEffectiveStance(state.id, localId) == PlayerStance.PRONE ? 1.0f : 0.0f));
		if (proneT <= 0.001f) {
			return ProneAnimParams.NONE;
		}

		PlayerWeaponVisualSync visual = isLocal
			? ws.getLocalWeaponVisual(localId).orElse(null)
			: ws.getRemoteWeaponVisual(state.id).orElse(null);
		String rightId = WeaponAssetRegistry.resolveHeldItemId(state.rightHandItemStack).orElse(null);
		String leftId = WeaponAssetRegistry.resolveHeldItemId(state.leftHandItemStack).orElse(null);
		String weaponId = visual != null && WeaponAssetRegistry.isWeaponId(visual.weaponId())
			? visual.weaponId()
			: (WeaponAssetRegistry.isWeaponId(rightId) ? rightId : (WeaponAssetRegistry.isWeaponId(leftId) ? leftId : null));
		boolean holdingWeapon = weaponId != null;
		boolean leftHandWeapon = holdingWeapon && weaponId.equals(leftId) && !weaponId.equals(rightId);

		float walkAmp = Math.clamp(state.walkAnimationSpeed / 0.14f, 0.0f, 1.0f);
		float rawAmp;
		if (downed) {
			rawAmp = walkAmp;
		} else if (isLocal) {
			rawAmp = Math.max(walkAmp, ws.physics().crawlBlend01());
		} else {
			rawAmp = ws.isEntityCrawling(state.id, localId) ? Math.max(walkAmp, 0.75f) : walkAmp;
		}
		float crawlAmp = smoothstep(rawAmp);
		float crawlPhase = state.walkAnimationPos * 1.45f;
		return new ProneAnimParams(proneT, downed, holdingWeapon, leftHandWeapon, crawlAmp, crawlPhase);
	}

	private WeaponWorldRenderer() {
	}

	public static boolean shouldHandleFirstPerson(ItemStack mainStack, ItemStack offStack) {
		String mainId = WeaponAssetRegistry.resolveHeldItemId(mainStack).orElse(null);
		if (WeaponAssetRegistry.isWeaponId(mainId)) {
			return true;
		}
		if (WeaponAssetRegistry.isFirearmRelatedItem(mainId)) {
			// If off-hand holds a non-weapon Sector-0 equipment/medical item, let EquipmentWorldRenderer render both hands!
			String offId = WeaponAssetRegistry.resolveHeldItemId(offStack).orElse(null);
			return !EquipmentAssetRegistry.isSector0ItemId(offId) && !MedicalAssetRegistry.isMedicalOrProvision(offId);
		}
		if (mainStack == null || mainStack.isEmpty()) {
			String offId = WeaponAssetRegistry.resolveHeldItemId(offStack).orElse(null);
			return WeaponAssetRegistry.isFirearmRelatedItem(offId) && !WeaponAssetRegistry.isWeaponId(offId);
		}
		return false;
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
		float sx = Float.isFinite(motion.scaleX()) ? motion.scaleX() : 1.0f;
		float sy = Float.isFinite(motion.scaleY()) ? motion.scaleY() : 1.0f;
		float sz = Float.isFinite(motion.scaleZ()) ? motion.scaleZ() : 1.0f;
		// s0_art_v3 convention: hide temporary pixel_round unless the clip provides an explicit visible scale.
		if ("pixel_round".equals(bone.name()) && isArtV3Rig(geo)) {
			if (!motions.containsKey("pixel_round")) {
				sx = sy = sz = 0.0001f;
			} else {
				sx = Math.clamp(sx, 0.0001f, 1.0f);
				sy = Math.clamp(sy, 0.0001f, 1.0f);
				sz = Math.clamp(sz, 0.0001f, 1.0f);
			}
		}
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
		ItemStack offStack = fph.offHandItem == null ? ItemStack.EMPTY : fph.offHandItem;
		String mainId = WeaponAssetRegistry.resolveHeldItemId(mainStack).orElse(null);
		String offId = WeaponAssetRegistry.resolveHeldItemId(offStack).orElse(null);
		boolean mainFirearmRelated = WeaponAssetRegistry.isFirearmRelatedItem(mainId);
		boolean offStandaloneProp = WeaponAssetRegistry.isFirearmRelatedItem(offId) && !WeaponAssetRegistry.isWeaponId(offId);
		if (!mainFirearmRelated && !offStandaloneProp) {
			Sector0ClientMod.weaponClientState().clearProjectedOcularLens();
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		int packedLight = resolveLocalPlayerLight(mc);
		AvatarRenderState avatarState = playerState.avatarRenderState;
		@SuppressWarnings("unchecked")
		AvatarRenderer<?> avatarRenderer = mc.getEntityRenderDispatcher().getRenderer(avatarState);
		Identifier skinTex = avatarState.skin.body().texturePath();
		float equipProgress = 1.0f - Mth.lerp(partialTicks, fph.oldMainHandHeight, fph.mainHandHeight);
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		WeaponAssetRegistry reg = Sector0ClientMod.weaponAssetRegistry();
		stepFirstPersonRenderKinematics(mc, ws, reg, mainId != null ? mainId : offId, mainFirearmRelated ? mainStack : offStack);

		if (!WeaponAssetRegistry.isWeaponId(mainId)) {
			ws.clearProjectedOcularLens();
			if (mainFirearmRelated) {
				submitFirstPersonStandalonePropHand(
					poseStack, collector, avatarState, skinTex, packedLight,
					avatarState.mainArm, mainId, mainStack, equipProgress, ws
				);
			}
			if (offStandaloneProp) {
				float offEquip = 1.0f - Mth.lerp(partialTicks, fph.oldOffHandHeight, fph.offHandHeight);
				submitFirstPersonStandalonePropHand(
					poseStack, collector, avatarState, skinTex, packedLight,
					avatarState.mainArm.getOpposite(), offId, offStack, offEquip, ws
				);
			}
			return;
		}

		WeaponModelAssets rifleAssets = reg.tryGetWeapon(mainId).orElse(null);
		if (rifleAssets == null) {
			return;
		}
		WeaponProceduralPhysics phys = ws.physics();
		WeaponCatalog catalog = reg.catalog();
		if (!mainId.equals(ws.heldWeaponId())) {
			// Hotbar switched to this firearm before END_CLIENT_TICK ran syncHeldItemFromPlayer:
			// sync immediately so frame 0 starts cleanly in stowed EQUIP (zero 1-tick hip-ready flash!).
			String[] nbtAtt = WeaponAssetRegistry.readWeaponAttachmentsFromNbt(mainStack, catalog);
			int nbtChamber = WeaponAssetRegistry.readWeaponChamberAmmoId(mainStack);
			int nbtMagCnt = WeaponAssetRegistry.readMagRounds(mainStack).length;
			String magIdNbt = nbtAtt[AttachSlotKind.MAG.index()];
			int nbtMagCap = catalog.attachment(magIdNbt).map(a -> a.capacity()).orElse(30);
			boolean nbtBoltOpen = WeaponAssetRegistry.readWeaponBoltOpen(mainStack);
			int nbtFireMode = WeaponAssetRegistry.readWeaponFireModeTag(mainStack);
			int heldSlot = mc.player != null ? mc.player.getInventory().getSelectedSlot() : -1;
			long itemNonce = WeaponAssetRegistry.readItemNonce(mainStack);
			ws.syncHeldItemFromPlayer(
				mainId, nbtAtt, nbtChamber, nbtMagCnt, nbtMagCap, nbtBoltOpen, nbtFireMode, heldSlot, itemNonce
			);
			lastGraphPose = null;
		}
		List<String> attachments = ws.equippedAttachments();
		if (attachments.stream().allMatch(String::isEmpty)) {
			attachments = List.of(WeaponAssetRegistry.readWeaponAttachmentsFromNbt(mainStack, catalog));
		}

		boolean hasOptic = !attachments.get(AttachSlotKind.OPTIC.index()).isEmpty();
		float invU = weapon1pScale(rifleAssets.id()) / rifleAssets.unitsPerMeter();
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);

		// Step 3-layer WeaponAnimationGraph at monitor FPS (reusing frame pose if already stepped unconditionally)
		long nowNs = Sector0WorldRenderer.frameTimeNs();
		WeaponAnimationGraph.EvaluatedPose graphPose;
		if (lastGraphPose != null && mainId.equals(lastGraphWeaponId)
			&& lastGraphStepNs != 0L && Math.abs(nowNs - lastGraphStepNs) < 500_000L) {
			graphPose = lastGraphPose;
		} else {
			float graphDtS = (lastGraphStepNs == 0L || (nowNs - lastGraphStepNs) > 150_000_000L)
				? (1.0f / 60.0f)
				: Math.clamp((nowNs - lastGraphStepNs) * 1e-9f, 0.0005f, 0.05f);
			lastGraphStepNs = nowNs;
			String baseLocomotionClip = selectBaseLocomotionClip(ws, phys);
			applyBaseLocomotionWithTransitions(ws.animationGraph(), baseLocomotionClip);
			graphPose = ws.animationGraph().stepAndEvaluate(
				rifleAssets.animations(), graphDtS, ws.adsProgress01()
			);
			ws.updateCameraBoneFromGraph(graphPose);
			lastGraphPose = graphPose;
			lastGraphWeaponId = mainId;
		}
		boolean graphDrivesAction = ws.animationGraph().isActionActive();
		boolean rifleHasAuthoredActionClips = rifleAssets.animations() != null
			&& rifleAssets.animations().findClip("reload_tactical").isPresent();

		// Compute legacy fallback choreography ONLY if clip set lacks authored clips (NEVER fall back on the
		// 1-2 frames between clip completion and server reload-end packet — that caused end-of-reload hand teleport!).
		Map<String, Matrix4f> restBones = resolveRawGeoBones(rifleAssets.geo(), Map.of());
		Vector3f restLeftIkM = resolveAnchorLocalMeters(rifleAssets.geo(), restBones, mirrorScale, "hand_left_ik", 0.0f, 0.017f, -0.285f);
		Vector3f restMagSlotM = resolveAnchorLocalMeters(rifleAssets.geo(), restBones, mirrorScale, "slot_mag", 0.0f, 0.02f, -0.125f);
		Vector3f restChargeM = resolveAnchorLocalMeters(rifleAssets.geo(), restBones, mirrorScale, "charging_handle", 0.022f, 0.062f, -0.10f);
		Vector3f restBoltCatchM = resolveAnchorLocalMeters(rifleAssets.geo(), restBones, mirrorScale, "bolt_catch", -0.022f, 0.044f, -0.083f);
		ReloadPoseState reloadPose = (graphDrivesAction || rifleHasAuthoredActionClips)
			? ReloadPoseState.NONE
			: computeActionChoreography(rifleAssets.id(), ws, restLeftIkM, restMagSlotM, restChargeM, restBoltCatchM);

		float adsT = smoothstep(ws.adsProgress01());
		float custT = smoothstep(ws.customizeProgress01());
		boolean graphDrivesWeaponBody = graphPose != null
			&& (graphPose.boneMotions().containsKey("weapon_body") || graphPose.boneMotions().containsKey("weapon_root"));

		Map<String, BoneMotion> baseMotions = buildRifleBoneMotions(rifleAssets, ws, hasOptic, reloadPose, graphPose, adsT, custT);
		Map<String, Matrix4f> rawBaseBones = resolveRawGeoBones(rifleAssets.geo(), baseMotions);

		float obsT = phys.smoothedObstruction01();
		float sprintT = smoothstep(phys.sprintBlend01()) * (1.0f - custT) * (1.0f - adsT);
		float crouchT = smoothstep(phys.crouchBlend01()) * (1.0f - custT) * (1.0f - adsT);
		float proneT = smoothstep(phys.proneProgress01()) * (1.0f - custT);
		float crawlT = smoothstep(phys.crawlBlend01()) * (1.0f - custT) * (1.0f - adsT);
		float rollT = phys.isRolling()
			? (Mth.sin(phys.rollProgress01() * Mth.PI) * (phys.isRollProne() ? (1.0f - adsT * 0.85f) : 1.0f))
			: 0.0f;

		// MCSP-grade visible-arms 1P framing: sits comfortably LOW in lower-right quadrant (clear center/horizon!)
		// at natural arm reach so forearms stay compact & proportional (ZERO stretched noodle arms!).
		boolean isPistol1P = WeaponAssetRegistry.isPistolId(rifleAssets.id());
		boolean isSniper1P = WeaponAssetRegistry.ID_AWM_338.equals(rifleAssets.id())
			|| WeaponAssetRegistry.ID_SVDS.equals(rifleAssets.id());
		float hipX = isPistol1P ? 0.145f : (isSniper1P ? 0.205f : 0.195f);
		float hipY = isPistol1P ? -0.158f : (isSniper1P ? -0.204f : -0.196f);
		float hipZ = isPistol1P ? -0.465f : (isSniper1P ? -0.390f : -0.365f);

		String equippedOpticId = attachments.get(AttachSlotKind.OPTIC.index());
		WeaponModelAssets opticAssets = (equippedOpticId != null && !equippedOpticId.isEmpty())
			? reg.tryGetAttachment(equippedOpticId).orElse(null)
			: null;
		AttachmentDef opticDef = (equippedOpticId != null && !equippedOpticId.isEmpty())
			? catalog.attachment(equippedOpticId).orElse(null)
			: null;
		Vector3f adsEyeM = resolveAdsEyeTransformMeters(rifleAssets, opticAssets, opticDef, ws.isBackupIronsActive());
		float adsX = adsEyeM.x;
		float adsY = adsEyeM.y;
		float adsZ = adsEyeM.z;

		float adsArc = Mth.sin(adsT * Mth.PI) * (1.0f - custT);
		float posX = Mth.lerp(adsT, hipX, adsX) - 0.009f * adsArc;
		float posY = Mth.lerp(adsT, hipY, adsY) - 0.014f * adsArc;
		float posZ = Mth.lerp(adsT, hipZ, adsZ) + 0.012f * adsArc;
		float rotPitch = Mth.lerp(adsT, isPistol1P ? 1.0f : 1.2f, 0.0f) - 1.4f * adsArc;
		float rotYaw = Mth.lerp(adsT, isSniper1P ? 1.8f : 2.1f, 0.0f) + 1.8f * adsArc;
		float rotRoll = Mth.lerp(adsT, isPistol1P ? -1.5f : -2.0f, 0.0f) - 5.5f * adsArc;

		// Subtle tactical crouch cant (only when clip graph is NOT already driving weapon_body)
		if (!graphDrivesWeaponBody && crouchT > 0.001f) {
			posX += -0.012f * crouchT;
			posY += -0.010f * crouchT;
			posZ += 0.008f * crouchT;
			rotRoll += -5.2f * crouchT;
			rotYaw += 1.8f * crouchT;
		}

		// Living figure-8 stride cadence across hipfire walk, ADS walk, dynamic sprint, AND reloading while moving!
		float mountScale = ws.isLocalMounted() ? 0.12f : 1.0f;
		float bobPhase = phys.walkBobPhaseRad();
		float graphBobAtten = graphDrivesWeaponBody
			? (ws.isReloading()
				? 0.82f
				: Mth.lerp(sprintT, Mth.lerp(adsT, 0.85f, 0.96f), 0.72f))
			: 1.0f;
		float bobAmp = phys.walkBobStrength01() * (1.0f - custT) * mountScale * (1.0f - crawlT) * (1.0f - rollT * 0.85f) * graphBobAtten;
		float sprintWeight = sprintT * (1.0f - custT) * (graphDrivesWeaponBody ? 0.58f : 1.0f);
		float sinBob = (float) Math.sin(bobPhase);
		float cos2Bob = (float) Math.cos(bobPhase * 2.0f);
		float sin2Bob = (float) Math.sin(bobPhase * 2.0f);

		float walkAmpX = Mth.lerp(adsT, 0.0165f, 0.0086f) + 0.028f * sprintWeight;
		float walkAmpY = Mth.lerp(adsT, 0.0140f, 0.0076f) + 0.018f * sprintWeight;
		float walkAmpZ = Mth.lerp(adsT, 0.0068f, 0.0030f) + 0.010f * sprintWeight;
		float walkRollDeg = Mth.lerp(adsT, 2.85f, 1.25f) + 6.2f * sprintWeight;
		float walkPitchDeg = Mth.lerp(adsT, 1.65f, 0.72f) + 3.2f * sprintWeight;
		float walkYawDeg = Mth.lerp(adsT, 1.45f, 0.52f) + 5.2f * sprintWeight;

		posX += sinBob * walkAmpX * bobAmp;
		posY += (cos2Bob - 1.0f) * walkAmpY * bobAmp;
		posZ += sin2Bob * walkAmpZ * bobAmp;
		rotRoll += sinBob * walkRollDeg * bobAmp;
		rotPitch += cos2Bob * walkPitchDeg * bobAmp;
		rotYaw += sinBob * walkYawDeg * bobAmp;

		// Strafe sight-picture lean, forward/back weight inertia & weighty jump/landing dip
		float strafe = phys.strafeSmooth();
		float fwd = phys.forwardSmooth();
		float kinMask = (1.0f - custT) * mountScale * (1.0f - crawlT) * (1.0f - proneT * 0.45f);
		posX -= strafe * Mth.lerp(adsT, 0.023f, 0.0082f) * kinMask;
		posZ += fwd * Mth.lerp(adsT, 0.012f, 0.0038f) * kinMask;
		posY += phys.verticalLagYM() * (1.0f - adsT * 0.56f) * (1.0f - custT) * (1.0f - crawlT * 0.90f);
		rotRoll -= strafe * Mth.lerp(adsT, 4.4f, 2.85f) * kinMask;
		rotYaw -= strafe * Mth.lerp(adsT, 1.8f, 0.85f) * kinMask;
		rotPitch += phys.verticalLagPitchDeg() * (1.0f - adsT * 0.62f) * (1.0f - custT) * (1.0f - crawlT * 0.90f);

		// Spring-damped mouse-turn inertia + organic living idle breathing micro-motion
		float swayScale = 1.0f - custT;
		float lagAdsAtten = 1.0f - adsT * 0.68f;
		float breathPosScale = (1.0f - adsT * 0.58f) * swayScale * mountScale;
		float breathX = phys.breathSwayXDeg();
		float breathY = phys.breathSwayYDeg();
		float idleT = phys.breathPhaseS();
		float idleMicroX = ((float) Math.sin(idleT * 1.45) * 0.0022f + (float) Math.sin(idleT * 3.10) * 0.0007f) * breathPosScale;
		float idleMicroY = ((float) Math.cos(idleT * 1.15) * 0.0026f + (float) Math.cos(idleT * 2.55) * 0.0008f) * breathPosScale;
		float idleMicroRoll = ((float) Math.sin(idleT * 1.35) * 0.55f) * breathPosScale;
		posX += phys.lagShiftXM() * lagAdsAtten * swayScale + breathX * 0.0052f * breathPosScale + idleMicroX;
		posY += phys.lagShiftYM() * lagAdsAtten * swayScale + breathY * 0.0062f * breathPosScale + idleMicroY;
		rotYaw += (phys.lagYawDeg() * lagAdsAtten + breathX * 1.45f) * swayScale;
		rotPitch += (phys.lagPitchDeg() * lagAdsAtten + breathY * 1.45f) * swayScale;
		rotRoll += (phys.lagRollDeg() * lagAdsAtten + breathX * 0.78f * (1.0f - adsT * 0.50f)) * swayScale + idleMicroRoll;

		// Layer 2 Tarkov-style rearward recoil drive straight into shoulder & elbow (strong +Z punch, controlled pitch!)
		float recoilPosScale = Mth.lerp(adsT, 1.08f, 0.94f);
		float recoilPitchScale = computeVisualRecoilPitchScale(adsT);
		posZ += (phys.springZM() + phys.boltVibeOffsetZM()) * recoilPosScale;
		posY += phys.springYM() * Mth.lerp(adsT, 0.38f, 0.44f);
		rotPitch += (phys.springPitchDeg() + phys.boltVibePitchDeg()) * recoilPitchScale;
		rotYaw += phys.springYawDeg() * recoilPitchScale;
		rotRoll += phys.springRollDeg() * Mth.lerp(adsT, 0.62f, 0.78f);

		// Keep sprinting comfortably low-ready while angled left across chest (sprintT decays smoothly on reload/stop).
		if (sprintT > 0.001f) {
			posY -= 0.036f * sprintT;
			rotPitch -= 9.0f * sprintT;
		}

		// 5-channel physiological hand/aim response (pain tremor/spasms, arm fracture cant/sag, exertion heave, flyby flinch, drugs)
		float physMask = 1.0f - custT;
		posX += phys.physioWeaponShiftXM() * physMask;
		posY += phys.physioWeaponShiftYM() * physMask;
		rotPitch += phys.physioWeaponPitchDeg() * physMask;
		rotYaw += phys.physioWeaponYawDeg() * physMask;
		rotRoll += phys.physioWeaponRollDeg() * physMask;

		// Grounded military 1P prone bracing: extend rifle calmly forward in hipfire without any Z-pumping when crawling
		float proneBraced1P = proneT * (1.0f - adsT) * (1.0f - crawlT) * (1.0f - rollT);
		if (proneBraced1P > 0.001f) {
			posY -= 0.020f * proneBraced1P;
			posZ -= 0.014f * proneBraced1P;
			rotRoll -= 1.8f * proneBraced1P;
		}
		if (crawlT > 0.001f && custT < 0.1f) {
			float crawlPhase = phys.crawlPhaseRad();
			float crawlSin = Mth.sin(crawlPhase);
			float crawlScale = graphDrivesWeaponBody ? 0.35f : 1.0f;
			// Pure steady forward hold with subtle lateral elbow sway — zero forward/back Z-pumping while crawling.
			posX += (-0.018f + crawlSin * 0.005f) * crawlT * crawlScale;
			posY += (-0.032f + (Mth.cos(crawlPhase * 2.0f) - 1.0f) * 0.0020f) * crawlT * crawlScale;
			posZ += 0.004f * crawlT * crawlScale;
			rotYaw += (8.0f + crawlSin * 1.2f) * crawlT * crawlScale;
			rotPitch += -3.0f * crawlT * crawlScale;
			rotRoll += (9.0f + crawlSin * 1.4f) * crawlT * crawlScale;
		}
		if (rollT > 0.001f && custT < 0.1f) {
			float rollScale = graphDrivesWeaponBody ? 0.55f : 1.0f;
			posX += -0.085f * rollT * rollScale;
			posY += -0.135f * rollT * rollScale;
			posZ += 0.065f * rollT * rollScale;
			rotYaw += 34.0f * rollT * rollScale;
			rotPitch += -18.0f * rollT * rollScale;
			rotRoll += 26.0f * rollT * rollScale;
		}

		// Legacy procedural Sprint offsets ONLY when WeaponAnimationGraph is NOT driving weapon_body.
		if (!graphDrivesWeaponBody) {
			if (sprintT > 0.001f) {
				posX += -0.074f * sprintT;
				posY += -0.072f * sprintT;
				posZ += 0.036f * sprintT;
				rotYaw += 34.0f * sprintT;
				rotPitch += -15.5f * sprintT;
				rotRoll += 14.5f * sprintT;
			}
		}

		// Reload / mag-check / equip tactical cant & handling motion
		float actionWeight = (1.0f - custT) * (1.0f - adsT * 0.6f);
		posX += reloadPose.weaponDxM() * actionWeight;
		posY += reloadPose.weaponDyM() * actionWeight;
		posZ += reloadPose.weaponDzM() * actionWeight;
		rotPitch += reloadPose.weaponPitchDeg() * actionWeight;
		rotYaw += reloadPose.weaponYawDeg() * actionWeight;
		rotRoll += reloadPose.weaponRollDeg() * actionWeight;

		// Smooth straight-back bore-axis wall retraction (scaled so it complements wall_retract clip without double-stacking)
		if (obsT > 0.005f && custT < 0.2f) {
			float obsEase = smoothstep(obsT);
			float wallZScale = graphDrivesWeaponBody ? Mth.lerp(adsT, 0.11f, 0.08f) : Mth.lerp(adsT, 0.22f, 0.14f);
			posZ += wallZScale * obsEase;
			posY -= 0.006f * obsEase * (1.0f - adsT * 0.70f);
			rotRoll += 3.0f * obsEase * (1.0f - adsT * 0.65f);
		}

		// Diegetic C-key customization: muzzle points forward-left & slightly up with BOTH hands gripping cleanly,
		// keeping barrel tip through pistol grip inside the frame while subtly counter-tilting as you look around!
		if (custT > 0.001f) {
			RiflePoseTransform cust = computeFirstPersonCustomizePose(ws.customizeGazeX(), ws.customizeGazeY());
			posX = Mth.lerp(custT, posX, cust.tx());
			posY = Mth.lerp(custT, posY, cust.ty());
			posZ = Mth.lerp(custT, posZ, cust.tz());
			rotYaw = Mth.lerp(custT, rotYaw, cust.yawDeg());
			rotPitch = Mth.lerp(custT, rotPitch, cust.pitchDeg());
			rotRoll = Mth.lerp(custT, rotRoll, cust.rollDeg());
		}

		// Subtle micro-kick on freshly swapped attachment
		float swapAnim = ws.attachSwapAnimS();
		if (swapAnim > 0.0f) {
			float pulse = (float) Math.sin((swapAnim / 0.42f) * Math.PI);
			posY -= 0.014f * pulse;
			rotRoll += 4.0f * pulse;
		}

		// Prevent rear ocular housing & receiver from ever slicing through Minecraft's 0.05 m near-clip plane
		// across ADS, recoil, bolt-cycle, reload, and hipfire animations (including animated weapon_body shifts).
		if (adsT > 0.05f && opticAssets != null && opticDef != null) {
			GeoBone optSlot = rifleAssets.geo().findBone(AttachSlotKind.OPTIC.anchorBoneName()).orElse(null);
			GeoBone eyeAnchor = opticAssets.geo().findBone("eye_anchor")
				.or(() -> opticAssets.geo().findBone("lens_rear")).orElse(null);
			if (optSlot != null && eyeAnchor != null) {
				float eyeLocalZM = (optSlot.pivot()[2] + eyeAnchor.pivot()[2]) * invU;
				posZ = clampAdsViewPosZForNearPlane(posZ, eyeLocalZM, adsT);
			}
		}

		Matrix4f weaponViewPose = new Matrix4f()
			.translation(posX, posY, posZ)
			.rotate(Axis.YP.rotationDegrees(rotYaw))
			.rotate(Axis.XP.rotationDegrees(rotPitch))
			.rotate(Axis.ZP.rotationDegrees(rotRoll));
		float maxRearViewZ = Float.NEGATIVE_INFINITY;
		Vector3f probeV = new Vector3f();
		Matrix4f bodyBoneM = rawBaseBones.getOrDefault("weapon_body", rawBaseBones.get("weapon_root"));
		Matrix4f bodyViewM = bodyBoneM != null
			? new Matrix4f(weaponViewPose).mul(mirrorScale).mul(bodyBoneM)
			: new Matrix4f(weaponViewPose).mul(mirrorScale);
		// Check animated optic rear ocular rim & receiver rear points in view space.
		if (opticAssets != null) {
			GeoBone optSlot = rifleAssets.geo().findBone(AttachSlotKind.OPTIC.anchorBoneName()).orElse(null);
			GeoBone eyeAnchor = opticAssets.geo().findBone("eye_anchor")
				.or(() -> opticAssets.geo().findBone("lens_rear")).orElse(null);
			if (optSlot != null) {
				Matrix4f optSlotM = rawBaseBones.get(optSlot.name());
				Matrix4f optViewM = optSlotM != null
					? new Matrix4f(weaponViewPose).mul(mirrorScale).mul(optSlotM)
					: bodyViewM;
				float oz = optSlot.pivot()[2] + (eyeAnchor != null ? eyeAnchor.pivot()[2] : 1.5f) + 0.55f;
				float oy = optSlot.pivot()[1] + (eyeAnchor != null ? eyeAnchor.pivot()[1] : 1.0f);
				float ox = optSlot.pivot()[0] + (eyeAnchor != null ? eyeAnchor.pivot()[0] : 0.0f);
				for (float sy : new float[] {-0.85f, 0.85f}) {
					for (float sx : new float[] {-0.85f, 0.85f}) {
						optViewM.transformPosition(probeV.set(ox + sx, oy + sy, oz));
						if (probeV.z > maxRearViewZ) maxRearViewZ = probeV.z;
					}
				}
			}
		}
		for (String rearBoneName : new String[] {"top_cover", "receiver", "optic_mount", "bolt_carrier"}) {
			GeoBone rb = rifleAssets.geo().findBone(rearBoneName).orElse(null);
			if (rb == null) continue;
			Matrix4f rbm = rawBaseBones.get(rb.name());
			Matrix4f rv = rbm != null ? new Matrix4f(weaponViewPose).mul(mirrorScale).mul(rbm) : bodyViewM;
			rv.transformPosition(probeV.set(rb.pivot()[0], rb.pivot()[1] + 0.6f, rb.pivot()[2] + 0.8f));
			if (probeV.z > maxRearViewZ) maxRearViewZ = probeV.z;
		}
		float minNearClearM = Mth.lerp(adsT, 0.115f, MIN_ADS_OCULAR_NEAR_CLEARANCE_M);
		float safeDz = computeNearPlaneSafePosZDelta(maxRearViewZ, minNearClearM);
		if (safeDz < -1e-4f) {
			posZ += safeDz;
			weaponViewPose = new Matrix4f()
				.translation(posX, posY, posZ)
				.rotate(Axis.YP.rotationDegrees(rotYaw))
				.rotate(Axis.XP.rotationDegrees(rotPitch))
				.rotate(Axis.ZP.rotationDegrees(rotRoll));
		}

		poseStack.pushPose();
		poseStack.translate(posX, posY, posZ);
		poseStack.rotateDegrees(Axis.YP, rotYaw);
		poseStack.rotateDegrees(Axis.XP, rotPitch);
		poseStack.rotateDegrees(Axis.ZP, rotRoll);

		// Non-fullscreen 3D optics (Approach A): base rifle, hollow scope housing & hands ALWAYS render in ADS.
		boolean flirActive = Sector0ClientMod.opticsState().isFlirActive();
		float barrelHeat = ws.heat01();
		int rifleSightSkipMask = computeSkippedRifleSightMask(
			rifleAssets.id(), equippedOpticId, ws.adsProgress01(), ws.isBackupIronsActive(), true
		);
		ScopeInteriorCull rifleScopeCull = null;
		if (opticAssets != null && opticDef != null && ws.adsProgress01() >= SCOPE_INTERIOR_CULL_MIN_ADS
			&& WeaponOpticReticleRenderer.isMagnifiedOcular3DActive(
				equippedOpticId, ws.isBackupIronsActive(), ws.adsProgress01(), ws.isCustomizeMode()
			)) {
			GeoBone slotBone = rifleAssets.geo().findBone(AttachSlotKind.OPTIC.anchorBoneName()).orElse(null);
			GeoBone lrBone = opticAssets.geo().findBone("lens_rear").orElse(null);
			GeoBone eyeBone = opticAssets.geo().findBone("eye_anchor").orElse(lrBone);
			if (slotBone != null && lrBone != null && eyeBone != null) {
				float reliefU = opticDef.adsEyeReliefZM() / Math.max(invU, 1e-4f);
				float lensRadU = opticDef.ocularLensRadiusU() > 0.01f ? opticDef.ocularLensRadiusU() : 0.70f;
				rifleScopeCull = new ScopeInteriorCull(
					slotBone.pivot()[0] + lrBone.pivot()[0],
					slotBone.pivot()[1] + lrBone.pivot()[1],
					slotBone.pivot()[2] + lrBone.pivot()[2],
					slotBone.pivot()[2] + eyeBone.pivot()[2] + reliefU,
					lensRadU
				);
			}
		}
		submitGeoModelWithHeat(poseStack, collector, rifleAssets, rawBaseBones, mirrorScale, packedLight, 0xFFFFFFFF, rifleSightSkipMask, barrelHeat, flirActive, false, rifleScopeCull);

		// Render docked child attachments on canonical slot_* anchor frames + outline on selected slot in C mode
		boolean showOutline = ws.isCustomizeMode() && custT > 0.25f;
		AttachSlotKind targetSlot = ws.selectedSlotKind();
		Vector3f dynamicMuzzleLocalM = null;
		Vector3f gripLeftHandLocalM = null;
		boolean projectedMagnifiedLens = false;

		boolean isArtV3 = isArtV3Rig(rifleAssets.geo());
		for (AttachSlotKind slot : AttachSlotKind.ALL) {
			if (slot == AttachSlotKind.MAG && isArtV3) {
				continue;
			}
			String attId = attachments.get(slot.index());
			Matrix4f slotFrameGeo = resolveAnchorFrameGeo(rifleAssets.geo(), rawBaseBones, slot.anchorBoneName());
			if (slotFrameGeo == null) {
				continue;
			}

			// Project slot screen coordinates for H customize card & crosshair targeting using clean view-space pose
			if (mc != null && mc.gameRenderer != null && mc.gameRenderer.mainCamera() != null) {
				projectViewPointToSlotAnchor(mc, weaponViewPose, mirrorScale, slotFrameGeo, slot, ws);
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

			// Animate magazine pulling out, rocking, and inserting during reload & mag-check
			if (slot == AttachSlotKind.MAG) {
				if (reloadPose.hideMag() || isBoneScaleHidden(baseMotions.get("slot_mag"))) {
					continue;
				}
				if (Math.abs(reloadPose.magOffsetYM()) > 1e-4f || Math.abs(reloadPose.magOffsetZM()) > 1e-4f) {
					attRootMeterMat = new Matrix4f()
						.translation(0.0f, reloadPose.magOffsetYM(), reloadPose.magOffsetZM())
						.mul(attRootMeterMat);
				}
				if (Math.abs(reloadPose.magPitchDeg()) > 1e-3f) {
					attRootMeterMat.rotateX((float) Math.toRadians(reloadPose.magPitchDeg()));
				}
			}

			// Slight vertical detach/snap offset during swap animation
			if (swapAnim > 0.0f && slot == ws.lastSwappedSlot()) {
				float drop = (swapAnim / 0.42f);
				attRootMeterMat.translate(0.0f, (slot == AttachSlotKind.OPTIC ? 0.9f : -0.9f) * drop * drop, 0.0f);
			}

			int skipMagRoundMask = (slot == AttachSlotKind.MAG) ? computeHiddenMagRoundMask(ws.magCountFor3DVisuals()) : 0;
			boolean isHotMuzzle = slot == AttachSlotKind.MUZZLE && barrelHeat > 0.22f;
			ScopeInteriorCull scopeCull = null;
			if (slot == AttachSlotKind.OPTIC
				&& ws.adsProgress01() >= SCOPE_INTERIOR_CULL_MIN_ADS
				&& WeaponOpticReticleRenderer.isMagnifiedOcular3DActive(
					attId, ws.isBackupIronsActive(), ws.adsProgress01(), ws.isCustomizeMode()
				)) {
				GeoBone lrBone = attAssets.geo().findBone("lens_rear").orElse(null);
				GeoBone eyeBone = attAssets.geo().findBone("eye_anchor").orElse(lrBone);
				if (lrBone != null && eyeBone != null) {
					float reliefU = (opticDef != null ? opticDef.adsEyeReliefZM() : 0.092f) / Math.max(invU, 1e-4f);
					float lensRadU = (opticDef != null && opticDef.ocularLensRadiusU() > 0.01f) ? opticDef.ocularLensRadiusU() : 0.70f;
					scopeCull = new ScopeInteriorCull(
						lrBone.pivot()[0], lrBone.pivot()[1], lrBone.pivot()[2],
						eyeBone.pivot()[2] + reliefU, lensRadU
					);
				}
			} else if ((slot == AttachSlotKind.MUZZLE || slot == AttachSlotKind.TACTICAL_SIDE) && rifleScopeCull != null) {
				GeoBone slotAnchorBone = rifleAssets.geo().findBone(slot.anchorBoneName()).orElse(null);
				if (slotAnchorBone != null) {
					scopeCull = new ScopeInteriorCull(
						rifleScopeCull.lensCenterX() - slotAnchorBone.pivot()[0],
						rifleScopeCull.lensCenterY() - slotAnchorBone.pivot()[1],
						rifleScopeCull.lensRearZ() - slotAnchorBone.pivot()[2],
						rifleScopeCull.eyeZ() - slotAnchorBone.pivot()[2],
						rifleScopeCull.ocularRadiusU()
					);
				}
			}
			boolean skipMuzzleInScope = slot == AttachSlotKind.MUZZLE && rifleScopeCull != null;
			if (!skipMuzzleInScope) {
				submitGeoModelWithHeat(poseStack, collector, attAssets, rawAttBones, attRootMeterMat, packedLight, 0xFFFFFFFF, skipMagRoundMask, isHotMuzzle ? barrelHeat : 0.0f, flirActive, isHotMuzzle, scopeCull);

				if (highlightThis) {
					submitWhiteInvertedHullOutline(poseStack, collector, attAssets.geo(), rawAttBones, attRootMeterMat, skipMagRoundMask);
				}
			}

			if (slot == AttachSlotKind.OPTIC && !ws.isCustomizeMode()) {
				if (WeaponOpticReticleRenderer.isCollimatorOptic(attId)) {
					Matrix4f reticleGeo = resolveAnchorFrameGeo(attAssets.geo(), rawAttBones, "reticle_plane");
					if (reticleGeo == null) {
						reticleGeo = resolveAnchorFrameGeo(attAssets.geo(), rawAttBones, "glass");
					}
					if (reticleGeo == null) {
						reticleGeo = new Matrix4f().translation(0.0f, 1.05f, 0.0f);
					}
					WeaponOpticReticleRenderer.submitFirstPersonCollimatorReticle(
						poseStack, collector, attId, attRootMeterMat, reticleGeo, ws.isInfantryNvgActive(), ws.adsProgress01()
					);
				} else if (WeaponOpticReticleRenderer.isMagnifiedOcular3DActive(
					attId, ws.isBackupIronsActive(), ws.adsProgress01(), ws.isCustomizeMode()
				)) {
					Matrix4f lensRearGeo = resolveAnchorFrameGeo(attAssets.geo(), rawAttBones, "lens_rear");
					if (lensRearGeo == null) {
						lensRearGeo = resolveAnchorFrameGeo(attAssets.geo(), rawAttBones, "eye_anchor");
					}
					if (lensRearGeo == null) {
						lensRearGeo = resolveAnchorFrameGeo(attAssets.geo(), rawAttBones, "reticle_plane");
					}
					if (lensRearGeo == null) {
						lensRearGeo = new Matrix4f().translation(0.0f, 1.40f, 1.20f);
					}
					Matrix4f reticleGeo = resolveAnchorFrameGeo(attAssets.geo(), rawAttBones, "reticle_plane");
					if (reticleGeo == null) {
						reticleGeo = new Matrix4f(lensRearGeo).translate(0.0f, 0.0f, -0.60f);
					}
					float lensRadiusU = opticDef != null && opticDef.ocularLensRadiusU() > 0.01f
						? opticDef.ocularLensRadiusU()
						: 0.70f;
					float lensRadiusM = lensRadiusU * invU;
					WeaponOpticReticleRenderer.EyeReliefShadowParams shadow =
						WeaponOpticReticleRenderer.computeEyeReliefShadowOffset(
							phys.lagYawDeg(), phys.lagPitchDeg(),
							phys.springYawDeg(), phys.springPitchDeg(),
							ws.adsProgress01(), lensRadiusM
						);
					WeaponOpticReticleRenderer.submitFirstPersonMagnifiedOcularScope(
						poseStack, collector, attId, attRootMeterMat, lensRearGeo, reticleGeo,
						lensRadiusM, shadow, ws.isInfantryNvgActive(), ws.adsProgress01()
					);
					if (mc != null && projectViewOcularLensCircle(mc, weaponViewPose, attRootMeterMat, lensRearGeo, lensRadiusM, ws)) {
						projectedMagnifiedLens = true;
					}
				}
			}
			if (slot == AttachSlotKind.MUZZLE) {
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

		// Record world-space muzzle tip, live animated barrel forward axis (tracking run/reload/recoil/retract bone tilts!),
		// and ejection port for server WeaponFireRequest & tactical flashlight/laser alignment.
		Matrix4f baseMuzzleGeo = resolveAnchorFrameGeo(rifleAssets.geo(), rawBaseBones, "muzzle_point");
		if (dynamicMuzzleLocalM == null && baseMuzzleGeo != null) {
			dynamicMuzzleLocalM = new Vector3f();
			new Matrix4f(mirrorScale).mul(baseMuzzleGeo).transformPosition(dynamicMuzzleLocalM);
		}
		Vector3f muzzleFwdLocal = new Vector3f(0.0f, 0.0f, -1.0f);
		if (baseMuzzleGeo != null) {
			new Matrix4f(mirrorScale).mul(baseMuzzleGeo).transformDirection(muzzleFwdLocal);
			if (muzzleFwdLocal.lengthSquared() > 1e-6f) {
				muzzleFwdLocal.normalize();
			} else {
				muzzleFwdLocal.set(0.0f, 0.0f, -1.0f);
			}
		}
		if (mc != null && mc.gameRenderer != null && mc.gameRenderer.mainCamera() != null) {
			Camera cam = mc.gameRenderer.mainCamera();
			float fovRatio = resolveHandToWorldFovRatio(mc);
			if (dynamicMuzzleLocalM != null) {
				updateWorldMuzzleFromViewPose(cam, fovRatio, weaponViewPose, dynamicMuzzleLocalM, muzzleFwdLocal, ws);
			}
			Matrix4f ejectGeo = resolveAnchorFrameGeo(rifleAssets.geo(), rawBaseBones, "eject_port");
			if (ejectGeo != null) {
				Vector3f ejectLocalM = new Vector3f();
				new Matrix4f(mirrorScale).mul(ejectGeo).transformPosition(ejectLocalM);
				Vector3f ejectView = new Vector3f(ejectLocalM);
				weaponViewPose.transformPosition(ejectView);
				double[] ejectWorld = viewPointToWorld(cam, fovRatio, ejectView);
				ws.setLastEjectPortWorldPos(ejectWorld[0], ejectWorld[1], ejectWorld[2]);
			}
		}

		// Render spare magazine on slot_mag_extra during keyframed tactical/empty reload dual-mag swap!
		if (graphPose.showExtraMag() && !isArtV3) {
			String magId = attachments.get(AttachSlotKind.MAG.index());
			if (magId != null && !magId.isEmpty()) {
				WeaponModelAssets magAssets = reg.tryGetAttachment(magId).orElse(null);
				Matrix4f extraSlotGeo = resolveAnchorFrameGeo(rifleAssets.geo(), rawBaseBones, "slot_mag_extra");
				if (magAssets != null && extraSlotGeo != null) {
					Map<String, Matrix4f> rawExtraMag = resolveRawGeoBones(magAssets.geo(), Map.of());
					Matrix4f extraRootMat = new Matrix4f(mirrorScale).mul(extraSlotGeo);
					submitGeoModelWithHeat(poseStack, collector, magAssets, rawExtraMag, extraRootMat, packedLight, 0xFFFFFFFF, 0, 0.0f, flirActive, false, null);
				}
			}
		}

		if (!projectedMagnifiedLens) {
			ws.clearProjectedOcularLens();
		}

		// Render multi-shape fading pixel-art 1P muzzle flash directly at dynamicMuzzleLocalM (zero FOV/strafe drift!)
		if (dynamicMuzzleLocalM != null && !ws.isCustomizeMode()) {
			var fpFlash = ws.sampleFirstPersonMuzzleFlash(nowNs);
			if (fpFlash != null) {
				submitFirstPersonPixelMuzzleFlash(poseStack, collector, dynamicMuzzleLocalM, fpFlash);
			}
		}

		// Render 2-segment 1P player arms (upper_arm + forearm + sleeves + 2-bone IK) cleanly locked onto pistol grip, handguard & active mag/bolt!
		if (!avatarState.isInvisible && skinTex != null) {
			String underbarrelId = attachments.get(AttachSlotKind.UNDERBARREL.index());
			boolean hasVertGrip = "grip_rk1_vert".equals(underbarrelId);
			boolean hasAngledGrip = "grip_afg2_angled".equals(underbarrelId);
			String activeWeaponId = rifleAssets.id();
			boolean isM4 = WeaponAssetRegistry.ID_M4A1_BLOCK2.equals(activeWeaponId);
			FirstPersonArmTargets armTargets = computeFirstPersonArmTargets(
				activeWeaponId, rifleAssets.geo(), rawBaseBones, mirrorScale, invU,
				gripLeftHandLocalM, hasVertGrip, isM4,
				adsT, custT, graphDrivesAction, ws.actionAnim(), ws.animationGraph().lastActionProgress01(),
				graphPose, baseMotions, reloadPose
			);
			WeaponActionAnim curAct = ws.actionAnim();
			boolean smoothLeftAction = curAct == WeaponActionAnim.RELOAD_TACTICAL
				|| curAct == WeaponActionAnim.RELOAD_DRY
				|| curAct == WeaponActionAnim.MAG_CHECK
				|| curAct == WeaponActionAnim.DRAW_FIRST
				|| curAct == WeaponActionAnim.BOLT_CYCLE;
			long nowLeftNs = System.nanoTime();
			// Keep smoothing left fist continuously even AFTER reload finishes until it settles onto handguard (ZERO reload-end teleport!).
			if (smoothLeftAction) {
				if (!hasSmoothed1PLeftFist || last1PLeftFistNs == 0L) {
					smoothed1PLeftFistM.set(armTargets.leftFistM());
					hasSmoothed1PLeftFist = true;
				} else {
					float dtLeft = Math.clamp((nowLeftNs - last1PLeftFistNs) * 1.0e-9f, 0.0005f, 0.05f);
					float alpha = 1.0f - (float) Math.exp(-dtLeft * 26.0f);
					smoothed1PLeftFistM.lerp(armTargets.leftFistM(), alpha);
					armTargets.leftFistM().set(smoothed1PLeftFistM);
				}
				last1PLeftFistNs = nowLeftNs;
				last1PLeftFistAction = curAct;
			} else if (hasSmoothed1PLeftFist && last1PLeftFistNs != 0L) {
				float dtLeft = Math.clamp((nowLeftNs - last1PLeftFistNs) * 1.0e-9f, 0.0005f, 0.05f);
				float alpha = 1.0f - (float) Math.exp(-dtLeft * 18.0f);
				smoothed1PLeftFistM.lerp(armTargets.leftFistM(), alpha);
				if (smoothed1PLeftFistM.distance(armTargets.leftFistM()) < 0.004f) {
					hasSmoothed1PLeftFist = false;
					last1PLeftFistNs = 0L;
				} else {
					armTargets.leftFistM().set(smoothed1PLeftFistM);
					last1PLeftFistNs = nowLeftNs;
				}
				last1PLeftFistAction = curAct;
			} else {
				hasSmoothed1PLeftFist = false;
				last1PLeftFistNs = 0L;
				last1PLeftFistAction = curAct;
			}
			float gripWristOffsetDeg = ws.isReloading()
				? 0.0f
				: (hasVertGrip ? 10.0f : (hasAngledGrip ? -14.0f : 0.0f));
			float baseWorldFovDeg = (mc != null && mc.options != null && mc.options.fov() != null)
				? Math.clamp(mc.options.fov().get().floatValue(), 30.0f, 110.0f)
				: 70.0f;
			float invBaseFovRatio = computeHandInvFovRatioFromBaseFov(baseWorldFovDeg);
			float pitchDeg1P = (mc != null && mc.player != null) ? mc.player.getXRot() : 0.0f;
			float lookDown01 = smoothstep(Math.clamp((pitchDeg1P - 20.0f) / 50.0f, 0.0f, 1.0f));
			float hipArmScale = Mth.lerp(lookDown01, 0.62f, Math.clamp(0.86f * invBaseFovRatio, 0.62f, 0.90f));
			float armThicknessScale = Mth.lerp(adsT, hipArmScale, 0.52f);
			boolean invValid = weaponViewPose.isFinite() && Math.abs(weaponViewPose.determinant()) > 1e-6f;
			Matrix4f invWeapon = invValid ? new Matrix4f(weaponViewPose).invert() : new Matrix4f();
			// Fallback compact viewmodel shoulders (wide enough to enter from the viewport sides in ADS/prone).
			Vector3f defaultRCam = new Vector3f(
				Mth.lerp(adsT, isPistol1P ? 0.24f : 0.28f, isPistol1P ? 0.20f : 0.21f),
				Mth.lerp(adsT, isPistol1P ? -0.30f : -0.34f, -0.31f),
				Mth.lerp(adsT, isPistol1P ? -0.06f : -0.06f, isPistol1P ? -0.14f : -0.12f)
			);
			Vector3f defaultLCam = new Vector3f(
				Mth.lerp(adsT, isPistol1P ? -0.23f : -0.26f, isPistol1P ? -0.18f : -0.18f),
				Mth.lerp(adsT, isPistol1P ? -0.30f : -0.35f, -0.32f),
				Mth.lerp(adsT, isPistol1P ? -0.08f : -0.18f, isPistol1P ? -0.15f : -0.36f)
			);
			if (proneT > 0.01f) {
				// Keep prone 1P shoulders camera-anchored (wide & grounded) so prone reloads/bolt racks never drag shoulders!
				defaultRCam.lerp(new Vector3f(0.26f, -0.28f, -0.04f), proneT * 0.72f);
				defaultLCam.lerp(new Vector3f(-0.24f, -0.28f, -0.24f), proneT * 0.72f);
			}
			// Weld 1P firearm shoulders directly onto Pass A's visible torso shoulder sockets (converted via unzoomed
			// baseWorldFov -> hand 70 deg FOV) so arms visibly attach to BOTH sides of the torso when looking down!
			Vector3f realRCam = new Vector3f();
			Vector3f realLCam = new Vector3f();
			boolean hasBodyShoulders = com.sector0.client.render.ArticulatedPlayerRenderer.copyLastFirstPersonShoulderSocketsCam(realRCam, realLCam);
			Vector3f rShoulderCam = new Vector3f();
			Vector3f lShoulderCam = new Vector3f();
			resolveFirstPersonBodyAnchoredShoulders(
				defaultRCam, defaultLCam, realRCam, realLCam, baseWorldFovDeg,
				adsT, proneT, custT, hasBodyShoulders && rollT <= 0.001f, rShoulderCam, lShoulderCam
			);
			Vector3f rShoulder = invValid ? invWeapon.transformPosition(rShoulderCam, new Vector3f()) : new Vector3f(armTargets.rightShoulderM());
			Vector3f lShoulder = invValid ? invWeapon.transformPosition(lShoulderCam, new Vector3f()) : new Vector3f(armTargets.leftShoulderM());
			if (!rShoulder.isFinite()) rShoulder.set(armTargets.rightShoulderM());
			if (!lShoulder.isFinite()) lShoulder.set(armTargets.leftShoulderM());
			float weaponShoulderBlend = Math.max(custT, rollT);
			if (weaponShoulderBlend > 0.01f) {
				rShoulder.lerp(armTargets.rightShoulderM(), weaponShoulderBlend);
				lShoulder.lerp(armTargets.leftShoulderM(), weaponShoulderBlend);
			}
			// Drive recoil punch visibly back into the elbows/shoulders (right elbow compresses rearward & outward on each shot!)
			float recoilBackM = Math.clamp(phys.springZM(), 0.0f, 0.11f) * (1.0f - custT);
			if (recoilBackM > 1e-4f) {
				rShoulder.add(recoilBackM * 0.22f, -recoilBackM * 0.28f, recoilBackM * 0.55f);
				lShoulder.add(-recoilBackM * 0.12f, -recoilBackM * 0.16f, recoilBackM * 0.34f);
			}
			// Keep elbow poles locked stably in weapon-grip space during normal aiming/head turns so the right forearm
			// NEVER pivots in and out of the pistol grip; blend gravity-aligned poles only during strong cant (sprint/roll/cust).
			Vector3f rPoleLocal = isPistol1P
				? new Vector3f(0.56f + recoilBackM * 1.1f, -0.68f, 0.22f + recoilBackM * 0.9f).normalize()
				: new Vector3f(0.50f + recoilBackM * 1.4f, -0.84f, 0.24f + recoilBackM * 1.2f).normalize();
			boolean usesRightHandBolt = WeaponAssetRegistry.ID_AK12_2023.equals(activeWeaponId)
				|| WeaponAssetRegistry.ID_SVDS.equals(activeWeaponId)
				|| WeaponAssetRegistry.ID_AWM_338.equals(activeWeaponId);
			if (usesRightHandBolt && (curAct == WeaponActionAnim.BOLT_CYCLE
				|| curAct == WeaponActionAnim.RELOAD_DRY || curAct == WeaponActionAnim.DRAW_FIRST)) {
				float pAct = ws.animationGraph().lastActionProgress01();
				float rackPoleW = curAct == WeaponActionAnim.BOLT_CYCLE
					? windowEnvelope(pAct, 0.05f, 0.92f)
					: (curAct == WeaponActionAnim.RELOAD_DRY
						? windowEnvelope(pAct, 0.56f, 0.92f)
						: windowEnvelope(pAct, 0.16f, 0.78f));
				if (rackPoleW > 1e-3f) {
					rPoleLocal.lerp(new Vector3f(0.88f, -0.40f, 0.24f).normalize(), rackPoleW);
					if (rPoleLocal.lengthSquared() > 1e-6f) rPoleLocal.normalize();
				}
			}
			Vector3f lPoleLocal = isPistol1P
				? new Vector3f(-0.70f, -0.56f, 0.20f + recoilBackM * 0.6f).normalize()
				: new Vector3f(hasVertGrip ? -0.28f : -0.54f, -0.84f, 0.22f + recoilBackM * 0.7f).normalize();
			float cantPoleBlend = Math.clamp(Math.max(sprintT, Math.max(rollT, custT)), 0.0f, 1.0f);
			Vector3f rPoleWeapon = new Vector3f(rPoleLocal);
			Vector3f lPoleWeapon = new Vector3f(lPoleLocal);
			if (cantPoleBlend > 0.01f && invValid) {
				Vector3f rPoleCam = invWeapon.transformDirection(new Vector3f(0.54f, -0.84f, 0.28f));
				Vector3f lPoleCam = invWeapon.transformDirection(new Vector3f(hasVertGrip ? -0.30f : -0.54f, -0.86f, 0.26f));
				rPoleWeapon.lerp(rPoleCam, cantPoleBlend);
				lPoleWeapon.lerp(lPoleCam, cantPoleBlend);
				if (rPoleWeapon.lengthSquared() > 1e-6f) rPoleWeapon.normalize(); else rPoleWeapon.set(rPoleLocal);
				if (lPoleWeapon.lengthSquared() > 1e-6f) lPoleWeapon.normalize(); else lPoleWeapon.set(lPoleLocal);
			}
			float lookDownPoleW = lookDown01 * (1.0f - adsT * 0.85f) * (1.0f - proneT) * (1.0f - custT);
			if (lookDownPoleW > 0.01f && invValid) {
				float pRad = (float) Math.toRadians(Math.clamp(pitchDeg1P, 0.0f, 88.0f));
				float cosP = Mth.cos(pRad);
				float sinP = Mth.sin(pRad);
				Vector3f rGravPole = invWeapon.transformDirection(new Vector3f(0.62f, -0.76f * cosP, -0.76f * sinP + 0.20f * cosP));
				Vector3f lGravPole = invWeapon.transformDirection(new Vector3f(-0.68f, -0.72f * cosP, -0.72f * sinP + 0.18f * cosP));
				rPoleWeapon.lerp(rGravPole, lookDownPoleW);
				lPoleWeapon.lerp(lGravPole, lookDownPoleW);
				if (rPoleWeapon.lengthSquared() > 1e-6f) rPoleWeapon.normalize(); else rPoleWeapon.set(rPoleLocal);
				if (lPoleWeapon.lengthSquared() > 1e-6f) lPoleWeapon.normalize(); else lPoleWeapon.set(lPoleLocal);
			}
			if (proneT > 0.01f) {
				Vector3f proneRPole = new Vector3f(0.76f, -0.62f, 0.18f);
				Vector3f proneLPole = new Vector3f(hasVertGrip ? -0.34f : -0.52f, -0.82f, 0.16f);
				rPoleWeapon.lerp(proneRPole, proneT);
				lPoleWeapon.lerp(proneLPole, proneT);
				if (rPoleWeapon.lengthSquared() > 1e-6f) rPoleWeapon.normalize(); else rPoleWeapon.set(rPoleLocal);
				if (lPoleWeapon.lengthSquared() > 1e-6f) lPoleWeapon.normalize(); else lPoleWeapon.set(lPoleLocal);
			}
			FirstPersonArmRenderer.submitFirstPersonTwoSegmentArms(
				poseStack, collector, avatarState, skinTex, packedLight,
				rShoulder, armTargets.rightFistM(),
				lShoulder, armTargets.leftFistM(),
				adsT, hasVertGrip,
				armTargets.rightTwistDeltaDeg(), armTargets.leftTwistDeltaDeg() + gripWristOffsetDeg,
				armThicknessScale, rPoleWeapon, lPoleWeapon
			);
		}

		poseStack.popPose();
	}

	/** Live 3rd-person world-space muzzle pose recorded every render frame per player entity. */
	public record LiveMuzzlePose(double x, double y, double z, float dirX, float dirY, float dirZ, long timestampNs) {
	}

	private static final ConcurrentHashMap<Integer, LiveMuzzlePose> LAST_3P_MUZZLE_BY_ENTITY = new ConcurrentHashMap<>();

	public static void clearThirdPersonMuzzle(int entityId) {
		LAST_3P_MUZZLE_BY_ENTITY.remove(entityId);
	}

	public static void clearAllThirdPersonMuzzles() {
		LAST_3P_MUZZLE_BY_ENTITY.clear();
	}

	public static boolean copyLastThirdPersonMuzzle(int entityId, double[] outPos, float[] outDir) {
		LiveMuzzlePose p = LAST_3P_MUZZLE_BY_ENTITY.get(entityId);
		if (p == null || (System.nanoTime() - p.timestampNs()) > 160_000_000L) {
			return false;
		}
		if (outPos != null && outPos.length >= 3) {
			outPos[0] = p.x();
			outPos[1] = p.y();
			outPos[2] = p.z();
		}
		if (outDir != null && outDir.length >= 3) {
			outDir[0] = p.dirX();
			outDir[1] = p.dirY();
			outDir[2] = p.dirZ();
		}
		return true;
	}

	/** Pure biomechanical 3P rifle transform + anatomical elbow poles (exposed for unit verification). */
	public record ThirdPersonRiflePlacement(
		Vector3f weaponOrigin,
		Quaternionf weaponRot,
		Vector3f boreDir,
		boolean twoHanded,
		Vector3f rightElbowPole,
		Vector3f leftElbowPole
	) {
	}

	/** Prepared 3P rifle render bundle computed BEFORE body rendering so 2-bone 3P arm IK welds onto real rifle grips. */
	public record PreparedThirdPersonWeapon(
		WeaponModelAssets rifleAssets,
		List<String> attachments,
		Map<String, Matrix4f> rawBaseBones,
		Matrix4f mirrorScale,
		ThirdPersonRiflePlacement placement,
		Vector3f rightWristTarget,
		Vector3f leftWristTarget,
		float heat3p,
		boolean leftHandWeapon,
		Vector3f magReloadOffsetLocalM,
		boolean magReloadHidden
	) {
		public PreparedThirdPersonWeapon(
			WeaponModelAssets rifleAssets,
			List<String> attachments,
			Map<String, Matrix4f> rawBaseBones,
			Matrix4f mirrorScale,
			ThirdPersonRiflePlacement placement,
			Vector3f rightWristTarget,
			Vector3f leftWristTarget,
			float heat3p,
			boolean leftHandWeapon
		) {
			this(rifleAssets, attachments, rawBaseBones, mirrorScale, placement,
				rightWristTarget, leftWristTarget, heat3p, leftHandWeapon, null, false);
		}
	}

	/**
	 * Pure 3rd-person reload choreography result: support wrist IK target in entity space,
	 * optional magazine offset in weapon-local meters, and magazine visibility flag during pouch swap.
	 */
	public record ThirdPersonReloadHandPose(
		Vector3f supportWristTargetEnt,
		Vector3f magOffsetLocalM,
		boolean magHidden,
		float boltTravel01
	) {
	}

	/**
	 * Computes exact 3P IK support-hand, magazine, and bolt targets across {@code [0..1]} reload progress
	 * so onlookers see the soldier pull the magazine out to the left hip pouch, draw a fresh magazine,
	 * seat it straight into the magwell, rack the charging handle on dry reload, and return to the handguard
	 * without ever clipping the arm through the torso or rifle receiver.
	 */
	public static ThirdPersonReloadHandPose computeThirdPersonReloadPose(
		float progress01,
		boolean dry,
		Vector3f handguardEnt,
		Vector3f magGripEnt,
		Vector3f pouchEnt,
		Vector3f boltRackEnt,
		Vector3f rifleDownDirEnt,
		Vector3f rifleBackDirEnt
	) {
		float p = Math.clamp(Float.isFinite(progress01) ? progress01 : 0.0f, 0.0f, 1.0f);
		Vector3f magBelowEnt = new Vector3f(magGripEnt).fma(0.14f, rifleDownDirEnt);
		Vector3f wrist = new Vector3f(handguardEnt);
		Vector3f magOffLocal = new Vector3f();
		boolean magHidden = false;
		float boltTravel01 = 0.0f;

		float magInEnd = dry ? 0.70f : 0.78f;
		if (p < 0.14f) {
			float s = smoothstep(p / 0.14f);
			wrist.set(handguardEnt).lerp(magGripEnt, s);
		} else if (p < 0.24f) {
			// Pull magazine straight down clear of the magwell
			float s = smoothstep((p - 0.14f) / 0.10f);
			wrist.set(magGripEnt).lerp(magBelowEnt, s);
			magOffLocal.set(0.0f, -0.14f * s, 0.0f);
		} else if (p < 0.38f) {
			// Sweep spent magazine cleanly out and down to the left hip pouch (outside torso!)
			float s = smoothstep((p - 0.24f) / 0.14f);
			wrist.set(magBelowEnt).lerp(pouchEnt, s);
			magOffLocal.set(-0.06f * s, -0.14f - 0.14f * s, 0.05f * s);
			if (s > 0.72f) {
				magHidden = true;
			}
		} else if (p < 0.46f) {
			// Grab fresh magazine at left waist pouch
			wrist.set(pouchEnt);
			magHidden = true;
		} else if (p < 0.60f) {
			// Bring fresh magazine up below magwell
			float s = smoothstep((p - 0.46f) / 0.14f);
			wrist.set(pouchEnt).lerp(magBelowEnt, s);
			magOffLocal.set(-0.06f * (1.0f - s), -0.14f - 0.14f * (1.0f - s), 0.05f * (1.0f - s));
			if (s < 0.22f) {
				magHidden = true;
			}
		} else if (p < magInEnd) {
			// Seat fresh magazine straight UP into magwell
			float s = smoothstep((p - 0.60f) / (magInEnd - 0.60f));
			wrist.set(magBelowEnt).lerp(magGripEnt, s);
			magOffLocal.set(0.0f, -0.14f * (1.0f - s), 0.0f);
		} else if (dry && p < 0.90f) {
			// Dry reload: reach cleanly outside receiver to charging handle, rack back & release
			float u = (p - magInEnd) / (0.90f - magInEnd);
			if (u < 0.30f) {
				float s = smoothstep(u / 0.30f);
				wrist.set(magGripEnt).lerp(boltRackEnt, s);
			} else if (u < 0.75f) {
				float r = (float) Math.sin(((u - 0.30f) / 0.45f) * Math.PI);
				wrist.set(boltRackEnt).fma(0.075f * r, rifleBackDirEnt);
				boltTravel01 = r;
			} else {
				float s = smoothstep((u - 0.75f) / 0.25f);
				wrist.set(boltRackEnt).lerp(handguardEnt, s);
			}
		} else {
			// Return smoothly to forward handguard
			float startP = dry ? 0.90f : magInEnd;
			float s = smoothstep((p - startP) / Math.max(0.05f, 1.0f - startP));
			wrist.set(dry ? boltRackEnt : magGripEnt).lerp(handguardEnt, s);
		}
		return new ThirdPersonReloadHandPose(wrist, magOffLocal, magHidden, boltTravel01);
	}

	/**
	 * Solves the anatomical Rifle-First 3rd-person placement in entity-local space ({@code -Z = forward, +Y = up, +X = right})
	 * matching real military rifleman stances: shouldered ADS aligned straight along look vector, forward hipfire,
	 * low-ready sprint, grounded-elbow forward prone aiming, and forward low-crawl (NEVER sideways across belly!).
	 */
	public static ThirdPersonRiflePlacement solveThirdPersonRiflePlacement(
		Vector3f rightShoulderPos,
		Vector3f headOriginPos,
		PoseInput in,
		Vector3f gripLocalM,
		float obsRetractZ,
		boolean leftHandWeapon
	) {
		return solveThirdPersonRiflePlacement(rightShoulderPos, headOriginPos, in, gripLocalM, obsRetractZ, leftHandWeapon, null);
	}

	public static ThirdPersonRiflePlacement solveThirdPersonRiflePlacement(
		Vector3f rightShoulderPos,
		Vector3f headOriginPos,
		PoseInput in,
		Vector3f gripLocalM,
		float obsRetractZ,
		boolean leftHandWeapon,
		Matrix4f torsoM
	) {
		return solveThirdPersonRiflePlacement(rightShoulderPos, headOriginPos, in, gripLocalM, obsRetractZ, leftHandWeapon, torsoM, false);
	}

	public static ThirdPersonRiflePlacement solveThirdPersonRiflePlacement(
		Vector3f rightShoulderPos,
		Vector3f headOriginPos,
		PoseInput in,
		Vector3f gripLocalM,
		float obsRetractZ,
		boolean leftHandWeapon,
		Matrix4f torsoM,
		boolean isPistol
	) {
		float sideSign = leftHandWeapon ? -1.0f : 1.0f;
		float aimYawDeg = Math.clamp(in.headYawRelDeg(), -48.0f, 48.0f);
		float aimPitchDeg = Math.clamp(in.headPitchDeg(), -44.0f, 38.0f);
		float kick = Math.clamp(in.fireKick01(), 0.0f, 1.0f);
		float obsZ = Math.max(0.0f, obsRetractZ);
		int act = in.actionKind();

		boolean oneHandedAction = act == Sector0Messages.BODY_ACTION_HOLSTER
			|| act == Sector0Messages.BODY_ACTION_DRAW
			|| act == Sector0Messages.BODY_ACTION_DRAW_FIRST
			|| act == Sector0Messages.BODY_ACTION_MAG_CHECK
			|| act == Sector0Messages.BODY_ACTION_INSPECT;
		boolean twoHanded = !oneHandedAction && !in.downed();

		// 0) Combat Roll / Prone Barrel Roll: rigidly parent rifle inside torsoM() so it spins 360 deg tucked tight
		// against the soldier's chest and BOTH hands stay locked onto grip & handguard (NEVER floating frozen in mid-air!)
		// Note: in prone torsoM (R_x(-91 deg)), torso +Y points entity-forward (-Z) and torso +Z points entity-UP (+Y)!
		if (in.rolling() && torsoM != null) {
			Vector3f torsoLocalAnchor = in.rollProne()
				? new Vector3f(0.06f * sideSign, 0.54f, 0.18f)
				: new Vector3f(0.08f * sideSign, 0.44f, -0.24f);
			Vector3f anchorWorld = torsoM.transformPosition(torsoLocalAnchor, new Vector3f());
			Quaternionf torsoQ = torsoM.getNormalizedRotation(new Quaternionf());
			Quaternionf localRifleQ = in.rollProne()
				? new Quaternionf()
					.rotateY((float) Math.toRadians(14.0f * sideSign))
					.rotateX((float) Math.toRadians(82.0f))
					.rotateZ((float) Math.toRadians(-16.0f * sideSign))
				: new Quaternionf()
					.rotateY((float) Math.toRadians(32.0f * sideSign))
					.rotateX((float) Math.toRadians(-18.0f))
					.rotateZ((float) Math.toRadians(18.0f * sideSign));
			Quaternionf weaponRot = new Quaternionf(torsoQ).mul(localRifleQ).normalize();
			Vector3f boreDir = weaponRot.transform(new Vector3f(0.0f, 0.0f, -1.0f)).normalize();
			Vector3f rotatedGrip = weaponRot.transform(new Vector3f(gripLocalM));
			Vector3f weaponOrigin = new Vector3f(anchorWorld).sub(rotatedGrip);
			Vector3f rPole = torsoQ.transform(new Vector3f(0.75f, -0.45f, in.rollProne() ? 0.35f : -0.35f)).normalize();
			Vector3f lPole = torsoQ.transform(new Vector3f(-0.75f, -0.45f, in.rollProne() ? 0.35f : -0.35f)).normalize();
			return new ThirdPersonRiflePlacement(weaponOrigin, weaponRot, boreDir, true, rPole, lPole);
		}

		// Base orientation aligned strictly along 3D look vector (-Z = bore downrange)
		float finalYawDeg = aimYawDeg;
		float finalPitchDeg = aimPitchDeg;
		float finalRollDeg = -2.5f * sideSign;
		Vector3f anchorPos = new Vector3f();
		Vector3f rPole = new Vector3f(0.56f, -0.78f, 0.28f);
		Vector3f lPole = new Vector3f(-0.44f, -0.88f, 0.18f);

		if (in.prone()) {
			float pronePitch = Math.clamp(aimPitchDeg, -20.0f, 12.0f);
			float proneYaw = aimYawDeg * 0.60f;
			if (in.crawling()) {
				// Authentic military armed low-crawl: cradle rifle forward-diagonal (-22 deg) cleanly ABOVE the grass
				// and IN FRONT OF head/chin (zero chin clipping, zero arm-on-arm overlap, zero Z-pumping!).
				float phase = in.walkPos() * 0.6662f * 1.25f + in.timeSec() * 4.8f;
				float cSin = (float) Math.sin(phase);
				float cCos = (float) Math.cos(phase);
				finalYawDeg = proneYaw - 21.0f * sideSign + cSin * 3.2f;
				finalPitchDeg = -4.5f + cCos * 2.0f;
				finalRollDeg = -18.0f * sideSign + cSin * 4.5f;
				anchorPos.set(
					Math.max(rightShoulderPos.x - 0.030f, headOriginPos.x + 0.285f) * sideSign + cSin * 0.024f,
					Math.max(rightShoulderPos.y + 0.072f, 0.278f) + Math.abs(cSin) * 0.014f,
					headOriginPos.z - 0.13f
				);
				// Wide grounded commando elbows clear of chest & separated cleanly from each other
				rPole.set(0.88f + cSin * 0.10f, -0.42f + cCos * 0.08f, 0.22f - cSin * 0.18f).normalize();
				lPole.set(-0.84f + cSin * 0.10f, -0.48f - cCos * 0.08f, 0.22f + cSin * 0.18f).normalize();
			} else if (in.adsActive()) {
				// Grounded prone ADS: cleanly beside right shoulder/cheek with wide elbows planted on ground
				// so right and left forearms never fold onto each other under the chin!
				finalYawDeg = proneYaw;
				finalPitchDeg = pronePitch - kick * 3.0f;
				finalRollDeg = -4.0f * sideSign;
				float adsGripY = Math.clamp(headOriginPos.y - 0.125f, rightShoulderPos.y + 0.070f, rightShoulderPos.y + 0.150f);
				anchorPos.set(
					Math.max(rightShoulderPos.x - 0.015f, headOriginPos.x + 0.295f) * sideSign,
					adsGripY,
					rightShoulderPos.z - 0.390f + obsZ * 0.35f + kick * 0.026f
				);
				rPole.set(0.88f, -0.44f, 0.18f).normalize();
				lPole.set(-0.74f, -0.64f, 0.16f).normalize();
			} else {
				// Grounded prone hipfire/rest: rifle extended level forward outside right shoulder, elbows braced wide!
				finalYawDeg = proneYaw - 4.0f * sideSign;
				finalPitchDeg = pronePitch + 1.0f - kick * 3.2f;
				finalRollDeg = -2.0f * sideSign;
				anchorPos.set(
					Math.max(rightShoulderPos.x - 0.010f, headOriginPos.x + 0.295f) * sideSign,
					Math.max(rightShoulderPos.y + 0.055f, 0.265f),
					rightShoulderPos.z - 0.380f + obsZ * 0.35f + kick * 0.028f
				);
				rPole.set(0.90f, -0.40f, 0.18f).normalize();
				lPole.set(-0.78f, -0.60f, 0.16f).normalize();
			}
		} else if (in.sprinting() || in.tacSprinting()) {
			// Athletic cross-chest sprint carry: low pitch (+10.5 deg) & forward hold keep the full MCSP buttstock
			// strictly outside & below the head/torso across all stride sway (ZERO head/body clipping!).
			float sway = (float) Math.sin(in.walkPos() * 0.6662f) * Math.min(1.1f, in.walkSpeed01());
			finalYawDeg = aimYawDeg * 0.45f - (isPistol ? 18.0f : 36.0f) * sideSign + sway * (isPistol ? 2.8f : 3.2f);
			finalPitchDeg = (isPistol ? 22.0f : 10.5f) + sway * 2.0f;
			finalRollDeg = (isPistol ? 12.0f : 18.0f) * sideSign;
			float drawDropY = 0.0f;
			if (act == Sector0Messages.BODY_ACTION_HOLSTER || act == Sector0Messages.BODY_ACTION_DRAW
				|| act == Sector0Messages.BODY_ACTION_DRAW_FIRST) {
				float p = Math.clamp(in.actionProgress01(), 0.0f, 1.0f);
				float u = act == Sector0Messages.BODY_ACTION_HOLSTER ? smoothstep(p) : (1.0f - smoothstep(p));
				finalPitchDeg += 38.0f * u;
				drawDropY = -0.14f * u;
			}
			anchorPos.set(
				rightShoulderPos.x - (isPistol ? 0.15f : 0.09f) * sideSign,
				rightShoulderPos.y - (isPistol ? 0.19f : 0.27f) + drawDropY + Math.abs(sway) * 0.012f,
				rightShoulderPos.z - (isPistol ? 0.43f : 0.50f) + obsZ * 0.35f
			);
			rPole.set(0.66f, -0.70f, 0.26f).normalize();
			lPole.set(-0.56f, -0.78f, 0.24f).normalize();
		} else if (in.adsActive() && !oneHandedAction && !in.rolling()) {
			// Unmistakable shouldered 3P ADS: pivot directly on the front shoulder pocket so the buttstock seats
			// firmly AGAINST the shoulder (below shoulder top — NEVER hoisted on top like a bazooka!) across all pitches.
			finalYawDeg = aimYawDeg;
			finalPitchDeg = aimPitchDeg - kick * (isPistol ? 7.0f : 4.2f);
			finalRollDeg = isPistol ? 0.0f : (-3.8f * sideSign);
			Quaternionf adsQ = new Quaternionf()
				.rotateY((float) Math.toRadians(-finalYawDeg))
				.rotateX((float) Math.toRadians(-finalPitchDeg));
			Vector3f pocket = isPistol
				? new Vector3f(
					rightShoulderPos.x - 0.165f * sideSign,
					rightShoulderPos.y + 0.038f,
					rightShoulderPos.z - 0.045f
				)
				: new Vector3f(
					rightShoulderPos.x - 0.036f * sideSign,
					rightShoulderPos.y - 0.018f,
					rightShoulderPos.z - 0.095f
				);
			float reachFwd = isPistol ? (0.565f - obsZ * 0.32f - kick * 0.025f) : (0.495f - obsZ * 0.38f - kick * 0.022f);
			Vector3f gripForward = adsQ.transform(new Vector3f(0.0f, isPistol ? -0.015f : -0.118f, -reachFwd));
			anchorPos.set(pocket).add(gripForward);
			rPole.set(isPistol ? 0.34f : 0.58f, -0.90f, 0.22f).normalize();
			lPole.set(isPistol ? -0.34f : -0.38f, -0.90f, 0.18f).normalize();
		} else {
			// Combat-ready hipfire (or discrete reload / inspect / customize / holster / melee):
			// bladed torso (+22 deg) seats rifle low-ready at chest/rib pocket so ADS visibly raises into the shoulder!
			float downPitch01 = Math.clamp(aimPitchDeg / 38.0f, 0.0f, 1.0f);
			finalYawDeg = aimYawDeg - (isPistol ? 1.5f : 4.5f) * sideSign;
			finalPitchDeg = aimPitchDeg * 0.84f + (isPistol ? 2.5f : 2.5f) - kick * (isPistol ? 7.5f : 5.0f);
			finalRollDeg = (isPistol ? 1.0f : 3.2f) * sideSign;
			float fwdDist = (isPistol ? 0.525f : 0.435f) + 0.050f * downPitch01 - obsZ * 0.38f - kick * 0.028f;
			float dropY = (isPistol ? -0.052f : -0.210f) + 0.035f * downPitch01;
			float inwardX = ((isPistol ? -0.155f : -0.048f) + 0.035f * downPitch01) * sideSign;
			rPole.set(isPistol ? 0.38f : 0.74f, isPistol ? -0.88f : -0.62f, 0.24f).normalize();
			lPole.set(isPistol ? -0.38f : -0.62f, isPistol ? -0.88f : -0.76f, 0.20f).normalize();
			if (act == Sector0Messages.BODY_ACTION_RELOAD_TAC
				|| act == Sector0Messages.BODY_ACTION_RELOAD_DRY
				|| (act >= Sector0Messages.BODY_ACTION_RELOAD_START && act <= Sector0Messages.BODY_ACTION_RELOAD_CANCEL)) {
				finalYawDeg = aimYawDeg - 20.0f * sideSign;
				finalPitchDeg = -8.0f;
				finalRollDeg = -24.0f * sideSign;
				dropY = -0.17f;
				inwardX = -0.075f * sideSign;
				fwdDist += 0.08f;
				rPole.set(0.68f * sideSign, -0.68f, 0.24f).normalize();
				lPole.set(-0.72f * sideSign, -0.66f, 0.18f).normalize();
			} else if (act == Sector0Messages.BODY_ACTION_INSPECT || act == Sector0Messages.BODY_ACTION_MAG_CHECK) {
				finalYawDeg = aimYawDeg - 34.0f * sideSign;
				finalPitchDeg = -12.0f;
				finalRollDeg = -30.0f * sideSign;
				dropY = -0.14f;
				inwardX = -0.105f * sideSign;
				fwdDist += 0.06f;
			} else if (act == Sector0Messages.BODY_ACTION_CUSTOMIZE) {
				finalYawDeg = aimYawDeg - 30.0f * sideSign;
				finalPitchDeg = -8.0f;
				finalRollDeg = -22.0f * sideSign;
				dropY = -0.16f;
				inwardX = -0.095f * sideSign;
				fwdDist += 0.06f;
			} else if (act == Sector0Messages.BODY_ACTION_HOLSTER || act == Sector0Messages.BODY_ACTION_DRAW) {
				float u = act == Sector0Messages.BODY_ACTION_HOLSTER ? in.actionProgress01() : (1.0f - in.actionProgress01());
				finalPitchDeg += 46.0f * u;
				dropY -= 0.14f * u;
			} else if (act == Sector0Messages.BODY_ACTION_MELEE_BASH) {
				float p = Math.clamp(in.actionProgress01(), 0.0f, 1.0f);
				float thrust = (p >= 0.25f && p <= 0.62f) ? (float) Math.sin(((p - 0.25f) / 0.37f) * Math.PI) : 0.0f;
				finalYawDeg -= 24.0f * thrust * sideSign;
				finalRollDeg -= 18.0f * thrust * sideSign;
				fwdDist += 0.15f * thrust;
			} else if (in.rolling()) {
				finalYawDeg -= 34.0f * sideSign;
				finalPitchDeg += 18.0f;
				finalRollDeg += 24.0f * sideSign;
				dropY = -0.14f;
				inwardX = -0.16f * sideSign;
			}
			Quaternionf readyQ = new Quaternionf()
				.rotateY((float) Math.toRadians(-finalYawDeg))
				.rotateX((float) Math.toRadians(-finalPitchDeg));
			Vector3f pocket = new Vector3f(
				rightShoulderPos.x + inwardX,
				rightShoulderPos.y + dropY,
				rightShoulderPos.z - 0.085f
			);
			anchorPos.set(pocket).add(readyQ.transform(new Vector3f(0.0f, 0.0f, -fwdDist)));
		}

		Quaternionf weaponRot = new Quaternionf()
			.rotateY((float) Math.toRadians(-finalYawDeg))
			.rotateX((float) Math.toRadians(-finalPitchDeg))
			.rotateZ((float) Math.toRadians(finalRollDeg));
		// Track rifle aim yaw on 3P elbow poles so turning the head never twists forearms across the pistol grip.
		if (!in.prone() && Math.abs(aimYawDeg) > 0.5f) {
			Quaternionf poleYawQ = new Quaternionf().rotateY((float) Math.toRadians(-aimYawDeg * 0.78f));
			poleYawQ.transform(rPole).normalize();
			poleYawQ.transform(lPole).normalize();
		}
		Vector3f boreDir = weaponRot.transform(new Vector3f(0.0f, 0.0f, -1.0f)).normalize();
		Vector3f rotatedGrip = weaponRot.transform(new Vector3f(gripLocalM));
		Vector3f weaponOrigin = new Vector3f(anchorPos).sub(rotatedGrip);

		return new ThirdPersonRiflePlacement(weaponOrigin, weaponRot, boreDir, twoHanded, rPole, lPole);
	}

	/**
	 * Computes the anatomical Rifle-First 3rd-person weapon pose &amp; exact pistol-grip / handguard IK targets
	 * BEFORE articulated arm rendering so 3P arms lock cleanly onto the rifle across ADS, hipfire, sprint, and prone.
	 */
	public static PreparedThirdPersonWeapon prepareThirdPersonWeaponArticulated(
		AvatarRenderState state,
		ArticulatedSkeleton11 skel,
		PoseInput in,
		boolean slim
	) {
		return prepareThirdPersonWeaponArticulated(state, skel, in, slim, false);
	}

	public static PreparedThirdPersonWeapon prepareThirdPersonWeaponArticulated(
		AvatarRenderState state,
		ArticulatedSkeleton11 skel,
		PoseInput in,
		boolean slim,
		boolean isGuiPreview
	) {
		if (state == null || skel == null || in == null || state.isInvisible) {
			return null;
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
			return null;
		}

		WeaponModelAssets rifleAssets = reg.tryGetWeapon(weaponId).orElse(null);
		if (rifleAssets == null) {
			return null;
		}
		List<String> attachments = visual != null
			? visual.equippedAttachments()
			: List.of(WeaponAssetRegistry.readWeaponAttachmentsFromNbt(
				weaponId.equals(leftId) ? state.leftHandItemStack : state.rightHandItemStack, catalog
			));
		float obs01 = visual != null ? visual.obstructionQ() / 255.0f : 0.0f;
		float heat3p = visual != null ? visual.heatQ() / 255.0f : 0.0f;
		boolean boltLockedOpen = visual != null && visual.boltLockedOpen();
		boolean leftHandWeapon = weaponId.equals(leftId) && !weaponId.equals(rightId);
		return prepareThirdPersonWeaponCore(
			state.id, weaponId, rifleAssets, attachments, skel, in, slim,
			leftHandWeapon, obs01, heat3p, boltLockedOpen, isGuiPreview
		);
	}

	/**
	 * Prepares the EXACT same 1-to-1 Rifle-First 3P weapon pose &amp; 2-bone arm IK targets for a living
	 * tactical NPC so bots use identical animations, weapon seating, and reload choreography as players.
	 */
	public static PreparedThirdPersonWeapon prepareThirdPersonWeaponForNpc(
		int npcId,
		String weaponId,
		ArticulatedSkeleton11 skel,
		PoseInput in,
		boolean slim
	) {
		if (weaponId == null || weaponId.isEmpty() || skel == null || in == null) {
			return null;
		}
		WeaponAssetRegistry reg = Sector0ClientMod.weaponAssetRegistry();
		if (reg == null) {
			return null;
		}
		WeaponModelAssets rifleAssets = reg.tryGetWeapon(weaponId).orElse(null);
		if (rifleAssets == null) {
			return null;
		}
		WeaponCatalog catalog = reg.catalog();
		List<String> attachments = new java.util.ArrayList<>(AttachSlotKind.ALL.length);
		var defOpt = catalog != null ? catalog.weapon(weaponId) : java.util.Optional.<WeaponSpecLoader.WeaponDef>empty();
		for (AttachSlotKind slot : AttachSlotKind.ALL) {
			String defAtt = defOpt.map(d -> d.defaultAttachment(slot)).orElse("");
			attachments.add(defAtt != null ? defAtt : "");
		}
		// Use negative entity key namespace for NPC placement smoothers so IDs never collide with player IDs.
		int smootherKey = -(npcId + 10_000);
		return prepareThirdPersonWeaponCore(
			smootherKey, weaponId, rifleAssets, attachments, skel, in, slim,
			false, 0.0f, 0.0f, false, false
		);
	}

	private static PreparedThirdPersonWeapon prepareThirdPersonWeaponCore(
		int smootherEntityId,
		String weaponId,
		WeaponModelAssets rifleAssets,
		List<String> attachments,
		ArticulatedSkeleton11 skel,
		PoseInput in,
		boolean slim,
		boolean leftHandWeapon,
		float obs01,
		float heat3p,
		boolean boltLockedOpen,
		boolean isGuiPreview
	) {
		boolean hasOptic = attachments.size() > AttachSlotKind.OPTIC.index()
			&& !attachments.get(AttachSlotKind.OPTIC.index()).isEmpty();
		int act = in.actionKind();
		boolean reloading = act == Sector0Messages.BODY_ACTION_RELOAD_TAC
			|| act == Sector0Messages.BODY_ACTION_RELOAD_DRY
			|| (act >= Sector0Messages.BODY_ACTION_RELOAD_START && act <= Sector0Messages.BODY_ACTION_RELOAD_CANCEL);
		boolean dryReload = act == Sector0Messages.BODY_ACTION_RELOAD_DRY
			|| act == Sector0Messages.BODY_ACTION_RELOAD_EMPTY_START;

		Map<String, BoneMotion> motions = new HashMap<>();
		if (hasOptic && WeaponAssetRegistry.ID_M4A1_BLOCK2.equals(weaponId)) {
			float fold = (float) Math.toRadians(-90.0f);
			motions.put("irons_front", new BoneMotion(0, 0, 0, fold, 0, 0));
			motions.put("irons_rear", new BoneMotion(0, 0, 0, fold, 0, 0));
		}
		float dryBoltU = 0.0f;
		if (reloading && dryReload) {
			float ap = Math.clamp(in.actionProgress01(), 0.0f, 1.0f);
			if (ap >= 0.70f && ap < 0.90f) {
				float u = (ap - 0.70f) / 0.20f;
				if (u >= 0.30f && u < 0.75f) {
					dryBoltU = (float) Math.sin(((u - 0.30f) / 0.45f) * Math.PI);
				}
			}
		}
		if (boltLockedOpen || dryBoltU > 1e-3f) {
			float travel = boltLockedOpen
				? boltHoldOpenTravelU(weaponId)
				: (boltHoldOpenTravelU(weaponId) * dryBoltU);
			motions.put("bolt_carrier", new BoneMotion(0, 0, travel, 0, 0, 0));
		}

		Map<String, Matrix4f> rawBaseBones = resolveRawGeoBones(rifleAssets.geo(), motions);
		float invU = weapon3pScale(weaponId) / rifleAssets.unitsPerMeter();
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);

		int armW = slim ? 3 : 4;
		float shoulderX = (4.0f + armW * 0.5f) * (1.0f / 16.0f);
		float torsoH = 12.0f / 16.0f;
		Vector3f primaryShoulder = skel.torsoM().transformPosition(
			leftHandWeapon ? -shoulderX : shoulderX, torsoH - 2.0f / 16.0f, 0.0f, new Vector3f()
		);
		Vector3f headOrigin = skel.headM().transformPosition(0.0f, 0.28f, 0.0f, new Vector3f());

		Vector3f gripLocalM = resolveAnchorLocalMeters(rifleAssets.geo(), rawBaseBones, mirrorScale, "hand_right_ik", 0.0f, -0.04f, 0.01f);
		Vector3f supportLocalM = resolveAnchorLocalMeters(rifleAssets.geo(), rawBaseBones, mirrorScale, "hand_left_ik", 0.0f, 0.01f, -0.34f);
		String ubId = attachments.size() > AttachSlotKind.UNDERBARREL.index() ? attachments.get(AttachSlotKind.UNDERBARREL.index()) : "";
		if (ubId != null && !ubId.isEmpty()) {
			Matrix4f ubFrame = resolveAnchorFrameGeo(rifleAssets.geo(), rawBaseBones, AttachSlotKind.UNDERBARREL.anchorBoneName());
			if (ubFrame != null) {
				Vector3f ubGrip = new Vector3f(0.0f, "grip_rk1_vert".equals(ubId) ? -2.2f : -0.6f, 0.0f);
				new Matrix4f(mirrorScale).mul(ubFrame).transformPosition(ubGrip);
				supportLocalM.set(ubGrip);
			}
		}

		float obsRetractZ = obs01 > 0.02f ? (0.18f * smoothstep(obs01)) : 0.0f;
		boolean isPistol3P = WeaponAssetRegistry.isPistolId(weaponId);
		if (isPistol3P) {
			float supportSideSign = leftHandWeapon ? 1.0f : -1.0f;
			supportLocalM.add(0.088f * supportSideSign, -0.024f, -0.015f);
		} else if (ubId == null || ubId.isEmpty()) {
			supportLocalM.add(0.0f, -0.068f, 0.0f);
		}
		ThirdPersonRiflePlacement rawPlacement = solveThirdPersonRiflePlacement(
			primaryShoulder, headOrigin, in, gripLocalM, obsRetractZ, leftHandWeapon, skel.torsoM(), isPistol3P
		);
		ThirdPersonRiflePlacement placement = isGuiPreview
			? rawPlacement
			: smoothThirdPersonPlacement(smootherEntityId, rawPlacement, in.rolling());

		Vector3f primaryWristTarget = placement.weaponRot().transform(new Vector3f(gripLocalM)).add(placement.weaponOrigin());
		Vector3f supportWristTarget = placement.weaponRot().transform(new Vector3f(supportLocalM)).add(placement.weaponOrigin());
		Vector3f supportShoulder = skel.torsoM().transformPosition(
			leftHandWeapon ? shoulderX : -shoulderX, torsoH - 2.0f / 16.0f, 0.0f, new Vector3f()
		);
		Vector3f magReloadOffsetLocalM = null;
		boolean magReloadHidden = false;
		if (reloading && !in.rolling() && !in.downed()) {
			float sideSign = leftHandWeapon ? -1.0f : 1.0f;
			Vector3f magSlotLocalM = resolveAnchorLocalMeters(rifleAssets.geo(), rawBaseBones, mirrorScale, "slot_mag", 0.0f, -0.04f, -0.10f);
			Vector3f magGripLocalM = new Vector3f(magSlotLocalM.x - 0.028f * sideSign, magSlotLocalM.y - 0.085f, magSlotLocalM.z);
			Vector3f boltLocalM = resolveAnchorLocalMeters(rifleAssets.geo(), rawBaseBones, mirrorScale, "charging_handle", -0.02f, 0.05f, -0.06f);
			boltLocalM.add(-0.040f * sideSign, 0.010f, 0.0f);

			Vector3f magGripEnt = placement.weaponRot().transform(new Vector3f(magGripLocalM)).add(placement.weaponOrigin());
			Vector3f boltRackEnt = placement.weaponRot().transform(new Vector3f(boltLocalM)).add(placement.weaponOrigin());
			Vector3f rifleDownEnt = placement.weaponRot().transform(new Vector3f(0.0f, -1.0f, 0.0f)).normalize();
			Vector3f rifleBackEnt = placement.weaponRot().transform(new Vector3f(0.0f, 0.0f, 1.0f)).normalize();
			// Front-left waist/hip mag pouch strictly outside torso so support arm NEVER clips chest!
			Vector3f pouchEnt = in.prone()
				? skel.torsoM().transformPosition(-0.28f * sideSign, 0.14f, 0.12f, new Vector3f())
				: skel.torsoM().transformPosition(-0.24f * sideSign, 0.18f, -0.22f, new Vector3f());
			ThirdPersonReloadHandPose relPose = computeThirdPersonReloadPose(
				in.actionProgress01(), dryReload, supportWristTarget, magGripEnt, pouchEnt, boltRackEnt, rifleDownEnt, rifleBackEnt
			);
			supportWristTarget.set(relPose.supportWristTargetEnt());
			magReloadOffsetLocalM = relPose.magOffsetLocalM();
			magReloadHidden = relPose.magHidden();
		} else {
			clampSupportWristToReach(supportShoulder, primaryWristTarget, supportWristTarget);
		}
		Vector3f rightWristTarget = leftHandWeapon ? supportWristTarget : primaryWristTarget;
		Vector3f leftWristTarget = leftHandWeapon ? primaryWristTarget : supportWristTarget;

		return new PreparedThirdPersonWeapon(
			rifleAssets, attachments, rawBaseBones, mirrorScale, placement,
			rightWristTarget, leftWristTarget, heat3p, leftHandWeapon,
			magReloadOffsetLocalM, magReloadHidden
		);
	}

	private static final class Smoothed3PRifleState {
		final Vector3f origin = new Vector3f();
		final Quaternionf rot = new Quaternionf();
		final Vector3f rPole = new Vector3f();
		final Vector3f lPole = new Vector3f();
		long lastNs;
		boolean initialized;
	}

	private static final Map<Integer, Smoothed3PRifleState> THIRD_PERSON_PLACEMENT_SMOOTHER = new HashMap<>();

	private static ThirdPersonRiflePlacement smoothThirdPersonPlacement(
		int entityId,
		ThirdPersonRiflePlacement target,
		boolean rolling
	) {
		long nowNs = System.nanoTime();
		if (THIRD_PERSON_PLACEMENT_SMOOTHER.size() > 64) {
			THIRD_PERSON_PLACEMENT_SMOOTHER.entrySet().removeIf(e -> (nowNs - e.getValue().lastNs) > 5_000_000_000L);
		}
		Smoothed3PRifleState st = THIRD_PERSON_PLACEMENT_SMOOTHER.computeIfAbsent(entityId, k -> new Smoothed3PRifleState());
		if (!st.initialized || rolling || (nowNs - st.lastNs) > 250_000_000L) {
			st.origin.set(target.weaponOrigin());
			st.rot.set(target.weaponRot());
			st.rPole.set(target.rightElbowPole());
			st.lPole.set(target.leftElbowPole());
			st.lastNs = nowNs;
			st.initialized = true;
			return target;
		}
		float dtS = Math.clamp((nowNs - st.lastNs) * 1.0e-9f, 0.0005f, 0.05f);
		st.lastNs = nowNs;
		float alpha = 1.0f - (float) Math.exp(-dtS * 16.0f);
		st.origin.lerp(target.weaponOrigin(), alpha);
		st.rot.slerp(target.weaponRot(), alpha).normalize();
		st.rPole.lerp(target.rightElbowPole(), alpha);
		if (st.rPole.lengthSquared() > 1e-6f) {
			st.rPole.normalize();
		} else {
			st.rPole.set(target.rightElbowPole());
		}
		st.lPole.lerp(target.leftElbowPole(), alpha);
		if (st.lPole.lengthSquared() > 1e-6f) {
			st.lPole.normalize();
		} else {
			st.lPole.set(target.leftElbowPole());
		}
		Vector3f boreDir = st.rot.transform(new Vector3f(0.0f, 0.0f, -1.0f)).normalize();
		return new ThirdPersonRiflePlacement(
			new Vector3f(st.origin), new Quaternionf(st.rot), boreDir,
			target.twoHanded(), new Vector3f(st.rPole), new Vector3f(st.lPole)
		);
	}

	/**
	 * Slides {@code supportWristTarget} smoothly back along the rifle's own handguard-to-grip rail line
	 * whenever {@code supportShoulder -> supportWristTarget} would exceed safe 2-bone arm IK reach,
	 * guaranteeing the 3P support hand stays physically welded to the rifle and never floats in mid-air.
	 */
	public static Vector3f clampSupportWristToReach(
		Vector3f supportShoulder,
		Vector3f primaryWristTarget,
		Vector3f supportWristTarget
	) {
		float maxSafeReach = 0.375f * 2.0f * 1.15f; // strictly inside 2 * SEG_H_M * 1.18f IK reach
		float curDist = supportShoulder.distance(supportWristTarget);
		if (curDist > maxSafeReach) {
			// Only slide toward primaryWristTarget if it actually reduces reach (rifles); on pistols where
			// primaryWristTarget is farther from supportShoulder, clamp radially instead of collapsing wrists!
			if (supportShoulder.distance(primaryWristTarget) < curDist - 1e-3f) {
				float lo = 0.0f;
				float hi = 0.72f;
				Vector3f probe = new Vector3f();
				for (int it = 0; it < 8; it++) {
					float mid = (lo + hi) * 0.5f;
					probe.set(supportWristTarget).lerp(primaryWristTarget, mid);
					if (supportShoulder.distance(probe) > maxSafeReach) {
						lo = mid;
					} else {
						hi = mid;
					}
				}
				supportWristTarget.lerp(primaryWristTarget, hi);
			} else {
				Vector3f dir = new Vector3f(supportWristTarget).sub(supportShoulder);
				if (dir.lengthSquared() > 1e-6f) {
					dir.normalize().mul(maxSafeReach);
					supportWristTarget.set(supportShoulder).add(dir);
				}
			}
		}
		return supportWristTarget;
	}

	/**
	 * Submits a prepared Rifle-First 3P weapon + all 5 docked child attachments (including animated 3P reload magazine!)
	 * for both players and living tactical NPCs, returning the resolved dynamic muzzle position in weapon-local meters.
	 */
	public static Vector3f submitPreparedThirdPersonWeaponMesh(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		PreparedThirdPersonWeapon prepared,
		boolean flir3p
	) {
		if (prepared == null) {
			return new Vector3f(0.0f, 0.055f, -0.72f);
		}
		WeaponAssetRegistry reg = Sector0ClientMod.weaponAssetRegistry();
		WeaponModelAssets rifleAssets = prepared.rifleAssets();
		List<String> attachments = prepared.attachments();
		Map<String, Matrix4f> rawBaseBones = prepared.rawBaseBones();
		Matrix4f mirrorScale = prepared.mirrorScale();
		ThirdPersonRiflePlacement placement = prepared.placement();

		poseStack.pushPose();
		poseStack.translate(placement.weaponOrigin().x, placement.weaponOrigin().y, placement.weaponOrigin().z);
		poseStack.mulPose(new Matrix4f().rotate(placement.weaponRot()));

		float heat3p = prepared.heat3p();
		String optic3p = attachments.size() > AttachSlotKind.OPTIC.index() ? attachments.get(AttachSlotKind.OPTIC.index()) : "";
		int sightSkip3p = computeSkippedRifleSightMask(rifleAssets.id(), optic3p, 0.0f, false, false);
		submitGeoModelWithHeat(poseStack, collector, rifleAssets, rawBaseBones, mirrorScale, packedLight, 0xFFFFFFFF, sightSkip3p, heat3p, flir3p, false, null);

		Vector3f dynamicMuzzleLocalM = resolveAnchorLocalMeters(rifleAssets.geo(), rawBaseBones, mirrorScale, "muzzle_point", 0.0f, 0.055f, -0.72f);
		for (AttachSlotKind slot : AttachSlotKind.ALL) {
			if (slot.index() >= attachments.size()) {
				continue;
			}
			if (slot == AttachSlotKind.MAG && (prepared.magReloadHidden() || isArtV3Rig(rifleAssets.geo()))) {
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
			if (slot == AttachSlotKind.MAG && prepared.magReloadOffsetLocalM() != null) {
				Vector3f mo = prepared.magReloadOffsetLocalM();
				attRootMeterMat = new Matrix4f().translation(mo.x, mo.y, mo.z).mul(attRootMeterMat);
			}
			boolean hotMuz = slot == AttachSlotKind.MUZZLE && heat3p > 0.22f;
			submitGeoModelWithHeat(poseStack, collector, attAssets, rawAttBones, attRootMeterMat, packedLight, 0xFFFFFFFF, 0, hotMuz ? heat3p : 0.0f, flir3p, hotMuz);
			if (slot == AttachSlotKind.MUZZLE) {
				Matrix4f attMuzFrame = resolveAnchorFrameGeo(attAssets.geo(), rawAttBones, "muzzle_point");
				if (attMuzFrame != null) {
					dynamicMuzzleLocalM = new Vector3f();
					new Matrix4f(attRootMeterMat).mul(attMuzFrame).transformPosition(dynamicMuzzleLocalM);
				}
			}
		}
		poseStack.popPose();
		return dynamicMuzzleLocalM;
	}

	/**
	 * Submits a prepared Rifle-First 3P weapon + all 5 docked child attachments AND publishes its exact
	 * world-space {@code muzzle_point} &amp; {@code eject_port} (fixing 3P bullets-from-thin-air in F5 and remote views!).
	 */
	public static void submitPreparedThirdPersonWeapon(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		AvatarRenderState state,
		PreparedThirdPersonWeapon prepared
	) {
		if (prepared == null || state == null || state.isInvisible) {
			return;
		}
		WeaponModelAssets rifleAssets = prepared.rifleAssets();
		Map<String, Matrix4f> rawBaseBones = prepared.rawBaseBones();
		Matrix4f mirrorScale = prepared.mirrorScale();
		ThirdPersonRiflePlacement placement = prepared.placement();
		boolean flir3p = Sector0ClientMod.opticsState().isFlirActive() || UavCameraState.shared().isFlirActive();
		Vector3f dynamicMuzzleLocalM = submitPreparedThirdPersonWeaponMesh(poseStack, collector, packedLight, prepared, flir3p);

		// Publish exact live 3P world-space muzzle_point (and eject_port for local F5!) so bullets/flashes exit the real barrel!
		// Skip UI avatar previews (e.g. InventoryScreen) so mouse-spun GUI previews never corrupt live world muzzle coords!
		Minecraft mc = Minecraft.getInstance();
		boolean guiScreenOpen = mc != null && mc.gui != null && mc.gui.screen() != null;
		if (!guiScreenOpen && mc != null && mc.level != null && mc.gameRenderer != null && mc.gameRenderer.mainCamera() != null) {
			int localId = mc.player != null ? mc.player.getId() : Integer.MIN_VALUE;
			net.minecraft.world.entity.Entity ent = state.id == localId ? mc.player : mc.level.getEntity(state.id);
			if (ent != null) {
				float pt = mc.gameRenderer.mainCamera().getCameraEntityPartialTicks(mc.getDeltaTracker());
				Vec3 entPos = ent.getPosition(pt);
				float entScale = state.scale > 0.01f ? state.scale : 1.0f;
				float effBodyYaw = com.sector0.client.render.ArticulatedPlayerRenderer.lastEffectiveBodyYaw(state.id, state.bodyRot);
				Quaternionf bodyWorldRot = Axis.YP.rotationDegrees(180.0f - effBodyYaw);

				Vector3f muzzleEnt = placement.weaponRot().transform(new Vector3f(dynamicMuzzleLocalM)).add(placement.weaponOrigin()).mul(entScale);
				bodyWorldRot.transform(muzzleEnt);
				Vector3f muzzleDirWorld = bodyWorldRot.transform(new Vector3f(placement.boreDir())).normalize();
				double mx = entPos.x + muzzleEnt.x;
				double my = entPos.y + muzzleEnt.y;
				double mz = entPos.z + muzzleEnt.z;
				LAST_3P_MUZZLE_BY_ENTITY.put(
					state.id,
					new LiveMuzzlePose(mx, my, mz, muzzleDirWorld.x, muzzleDirWorld.y, muzzleDirWorld.z, System.nanoTime())
				);
				if (state.id == localId && mc.options != null && !mc.options.getCameraType().isFirstPerson()) {
					WeaponClientState ws = Sector0ClientMod.weaponClientState();
					ws.setLastMuzzleWorldTransform(mx, my, mz, muzzleDirWorld.x, muzzleDirWorld.y, muzzleDirWorld.z);
					Matrix4f ejectGeo = resolveAnchorFrameGeo(rifleAssets.geo(), rawBaseBones, "eject_port");
					if (ejectGeo != null) {
						Vector3f ejLocal = new Vector3f();
						new Matrix4f(mirrorScale).mul(ejectGeo).transformPosition(ejLocal);
						Vector3f ejEnt = placement.weaponRot().transform(ejLocal).add(placement.weaponOrigin()).mul(entScale);
						bodyWorldRot.transform(ejEnt);
						ws.setLastEjectPortWorldPos(entPos.x + ejEnt.x, entPos.y + ejEnt.y, entPos.z + ejEnt.z);
					}
				}
			}
		}
	}

	/**
	 * Legacy fallback wrapper preserving existing callers.
	 */
	public static boolean submitThirdPersonWeaponArticulated(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		AvatarRenderState state,
		ArticulatedHandAnchors anchors,
		long nowMs
	) {
		if (state == null || anchors == null || state.isInvisible) {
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
			return false;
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
			motions.put("bolt_carrier", new BoneMotion(0, 0, boltHoldOpenTravelU(weaponId), 0, 0, 0));
		}

		Map<String, Matrix4f> rawBaseBones = resolveRawGeoBones(rifleAssets.geo(), motions);
		float invU = weapon3pScale(weaponId) / rifleAssets.unitsPerMeter();
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);

		boolean leftHandWeapon = weaponId.equals(leftId) && !weaponId.equals(rightId);
		Vector3f primaryWrist = leftHandWeapon ? anchors.leftWrist() : anchors.rightWrist();
		Vector3f boreDir = new Vector3f(anchors.fallbackForward());
		if (boreDir.lengthSquared() < 1e-6f) {
			boreDir.set(0.0f, 0.0f, -1.0f);
		} else {
			boreDir.normalize();
		}

		Vector3f zAxis = new Vector3f(boreDir).negate();
		Vector3f upHint = anchors.upRef().lengthSquared() > 1e-4f
			? new Vector3f(anchors.upRef()).normalize()
			: new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f xAxis = new Vector3f(upHint).cross(zAxis);
		if (xAxis.lengthSquared() < 1e-4f) {
			xAxis.set(1.0f, 0.0f, 0.0f);
		} else {
			xAxis.normalize();
		}
		Vector3f yAxis = new Vector3f(zAxis).cross(xAxis).normalize();
		Quaternionf weaponRot = new Quaternionf().setFromNormalized(new Matrix3f(xAxis, yAxis, zAxis));
		if (Math.abs(anchors.cantRollDeg()) > 1e-3f) {
			weaponRot.rotateZ((float) Math.toRadians(anchors.cantRollDeg()));
		}

		Vector3f gripLocalM = resolveAnchorLocalMeters(rifleAssets.geo(), rawBaseBones, mirrorScale, "hand_right_ik", 0.0f, -0.04f, 0.01f);
		float obs01 = visual != null ? visual.obstructionQ() / 255.0f : 0.0f;
		float obsRetractZ = obs01 > 0.02f ? (0.20f * smoothstep(obs01)) : 0.0f;
		Vector3f rotatedGrip = new Vector3f(gripLocalM).add(0.0f, 0.0f, -obsRetractZ);
		weaponRot.transform(rotatedGrip);
		Vector3f weaponOrigin = new Vector3f(primaryWrist).sub(rotatedGrip);

		PreparedThirdPersonWeapon prepared = new PreparedThirdPersonWeapon(
			rifleAssets, attachments, rawBaseBones, mirrorScale,
			new ThirdPersonRiflePlacement(weaponOrigin, weaponRot, boreDir, anchors.twoHanded(), new Vector3f(0.55f, -0.78f, 0.25f), new Vector3f(-0.42f, -0.88f, 0.18f)),
			anchors.rightWrist(), anchors.leftWrist(), visual != null ? visual.heatQ() / 255.0f : 0.0f, leftHandWeapon
		);
		submitPreparedThirdPersonWeapon(poseStack, collector, packedLight, state, prepared);
		return true;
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
			String propId = WeaponAssetRegistry.isFirearmRelatedItem(rightId)
				? rightId
				: (WeaponAssetRegistry.isFirearmRelatedItem(leftId) ? leftId : null);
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
			motions.put("bolt_carrier", new BoneMotion(0, 0, boltHoldOpenTravelU(weaponId), 0, 0, 0));
		}

		Map<String, Matrix4f> rawBaseBones = resolveRawGeoBones(rifleAssets.geo(), motions);
		float invU = weapon3pScale(weaponId) / rifleAssets.unitsPerMeter();
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);

		float obs01 = visual != null ? visual.obstructionQ() / 255.0f : 0.0f;
		ProneAnimParams prone = resolveProneAnimParams(state);
		HumanoidArm holdArm = weaponId.equals(leftId) && !weaponId.equals(rightId)
			? HumanoidArm.LEFT
			: HumanoidArm.RIGHT;
		float armSign = holdArm == HumanoidArm.LEFT ? -1.0f : 1.0f;

		poseStack.pushPose();
		model.translateToHand(state, holdArm, poseStack);
		poseStack.rotateDegrees(Axis.XP, -90.0f);
		poseStack.rotateDegrees(Axis.YP, 180.0f);
		poseStack.translate(holdArm == HumanoidArm.LEFT ? -0.05f : 0.05f, -0.02f, -0.58f);

		// Smooth straight-back bore-axis retraction in 3P when close to walls (no pointing at ceiling!)
		if (obs01 > 0.02f) {
			float s = smoothstep(obs01);
			poseStack.translate(0.0f, -0.01f * s, 0.24f * s);
			poseStack.rotateDegrees(Axis.ZP, 4.0f * s);
		}
		// Prone 3P rifle alignment: stationary aims level forward above elbows; crawling cradles inward across both forearms.
		if (prone.proneT() > 0.001f) {
			RiflePoseTransform pp = computeThirdPersonProneRiflePose(
				prone.proneT(), prone.crawlAmp(), prone.crawlPhase(), armSign
			);
			poseStack.translate(pp.tx(), pp.ty(), pp.tz());
			poseStack.rotateDegrees(Axis.YP, pp.yawDeg());
			poseStack.rotateDegrees(Axis.XP, pp.pitchDeg());
			poseStack.rotateDegrees(Axis.ZP, pp.rollDeg());
		}

		boolean flir3p = Sector0ClientMod.opticsState().isFlirActive() || UavCameraState.shared().isFlirActive();
		float heat3p = visual != null ? visual.heatQ() / 255.0f : 0.0f;
		String optic3p = attachments.size() > AttachSlotKind.OPTIC.index() ? attachments.get(AttachSlotKind.OPTIC.index()) : "";
		int sightSkip3p = computeSkippedRifleSightMask(rifleAssets.id(), optic3p, 0.0f, false, false);
		submitGeoModelWithHeat(poseStack, collector, rifleAssets, rawBaseBones, mirrorScale, packedLight, 0xFFFFFFFF, sightSkip3p, heat3p, flir3p, false, null);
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
			boolean hotMuz = slot == AttachSlotKind.MUZZLE && heat3p > 0.22f;
			submitGeoModelWithHeat(poseStack, collector, attAssets, rawAttBones, attRootMeterMat, packedLight, 0xFFFFFFFF, 0, hotMuz ? heat3p : 0.0f, flir3p, hotMuz);
		}
		poseStack.popPose();
		return true;
	}

	private static void stepFirstPersonRenderKinematics(
		Minecraft mc,
		WeaponClientState ws,
		WeaponAssetRegistry reg,
		String mainId,
		ItemStack mainStack
	) {
		if (mc == null || mc.player == null || ws == null) {
			return;
		}
		LocalPlayer p = mc.player;
		if (WeaponAssetRegistry.isWeaponId(mainId)) {
			ws.syncHeldSlotAndNonce(mainId, p.getInventory().getSelectedSlot(), WeaponAssetRegistry.readItemNonce(mainStack));
		}
		Vec3 dm = p.getDeltaMovement();
		float vx = (float) dm.x * 20.0f;
		float vy = (float) dm.y * 20.0f;
		float vz = (float) dm.z * 20.0f;
		float yawRad = (float) Math.toRadians(p.getYRot());
		// Minecraft look forward on XZ is (-sin(yaw), cos(yaw)), right is (-cos(yaw), -sin(yaw))
		float fwdX = -(float) Math.sin(yawRad);
		float fwdZ = (float) Math.cos(yawRad);
		float rightX = -(float) Math.cos(yawRad);
		float rightZ = -(float) Math.sin(yawRad);
		float forwardMps = vx * fwdX + vz * fwdZ;
		float strafeMps = vx * rightX + vz * rightZ;
		float ergo = 64.0f;
		if (WeaponAssetRegistry.isWeaponId(mainId)) {
			ergo = reg.catalog().effectiveStats(mainId, ws.equippedAttachments(), ws.tacticalMode()).ergo();
		}
		ws.stepRenderFrame(
			Sector0WorldRenderer.frameTimeNs(),
			p.getYRot(),
			p.getXRot(),
			ergo,
			strafeMps,
			forwardMps,
			vy,
			p.onGround()
		);
	}

	/**
	 * Renders a standalone firearm prop (magazine, ammo box, optic, muzzle, foregrip, or tactical module)
	 * in 1st person with a 2-segment bent-elbow arm cradling strictly outside the prop's geometry bounds.
	 */
	public static void submitFirstPersonStandalonePropHand(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		HumanoidArm arm,
		String itemId,
		ItemStack stack,
		float equipProgress,
		WeaponClientState ws
	) {
		if (!WeaponAssetRegistry.isFirearmRelatedItem(itemId) || WeaponAssetRegistry.isWeaponId(itemId)) {
			return;
		}
		WeaponAssetRegistry reg = Sector0ClientMod.weaponAssetRegistry();
		WeaponModelAssets assets = WeaponAssetRegistry.isAmmoBoxId(itemId)
			? reg.tryGetAmmo(itemId).orElse(null)
			: reg.tryGetAttachment(itemId).orElse(null);
		if (assets == null) {
			return;
		}
		boolean rightHand = arm == HumanoidArm.RIGHT;
		float sideSign = rightHand ? 1.0f : -1.0f;
		boolean isAmmoBox = WeaponAssetRegistry.isAmmoBoxId(itemId);
		boolean isMag = WeaponAssetRegistry.isMagazineId(itemId);

		int skipMagRoundMask = 0;
		Map<String, BoneMotion> propMotions = Map.of();
		if (isMag) {
			byte[] rounds = WeaponAssetRegistry.readMagRounds(stack);
			int cap = reg.catalog().attachment(itemId).map(a -> a.capacity()).orElse(30);
			skipMagRoundMask = computeHiddenMagRoundMask(rounds.length);
			float fill01 = cap > 0 ? Math.clamp((float) rounds.length / (float) cap, 0.0f, 1.0f) : 0.0f;
			Map<String, BoneMotion> m = new HashMap<>();
			m.put("follower", new BoneMotion(0.0f, -2.2f * fill01, 0.0f, 0.0f, 0.0f, 0.0f));
			m.put("spring_marker", new BoneMotion(0.0f, -2.2f * fill01, 0.0f, 0.0f, 0.0f, 0.0f));
			propMotions = m;
		}
		Map<String, Matrix4f> rawBones = resolveRawGeoBones(assets.geo(), propMotions);
		PropBoundsGeo bounds = resolvePropBoundsGeo(itemId, assets.geo());
		float invU = 1.0f / assets.unitsPerMeter();
		Matrix4f centeredMirror = new Matrix4f()
			.scaling(-invU, invU, invU)
			.translate(-bounds.cx(), -bounds.cy(), -bounds.cz());

		float displayScale;
		float baseX, baseY, baseZ;
		float rotYaw, rotPitch, rotRoll;
		if (isAmmoBox) {
			displayScale = 2.15f;
			baseX = sideSign * 0.235f;
			baseY = -0.140f;
			baseZ = -0.46f;
			rotYaw = sideSign * -34.0f;
			rotPitch = 16.0f;
			rotRoll = sideSign * -6.0f;
		} else if (isMag) {
			displayScale = bounds.maxExtent() > 7.6f ? 1.08f : 1.24f;
			baseX = sideSign * 0.245f;
			baseY = -0.135f;
			baseZ = -0.47f;
			rotYaw = sideSign * -50.0f;
			rotPitch = 10.0f;
			rotRoll = sideSign * -14.0f;
		} else {
			float extentM = Math.max(0.05f, bounds.maxExtent() * invU);
			displayScale = Math.clamp(0.155f / extentM, 1.15f, 2.25f);
			baseX = sideSign * 0.235f;
			baseY = -0.140f;
			baseZ = -0.46f;
			rotYaw = sideSign * -40.0f;
			rotPitch = 14.0f;
			rotRoll = sideSign * -8.0f;
		}

		WeaponProceduralPhysics phys = ws.physics();
		float bobPhase = phys.walkBobPhaseRad();
		float bobAmp = phys.walkBobStrength01();
		float sprintT = smoothstep(phys.sprintBlend01());
		float posX = baseX + (float) Math.sin(bobPhase) * 0.011f * bobAmp - phys.strafeSmooth() * 0.014f + phys.lagShiftXM() * 0.80f;
		float posY = baseY - equipProgress * 0.36f + (float) (Math.cos(bobPhase * 2.0f) - 1.0) * 0.005f * bobAmp
			+ phys.verticalLagYM() + phys.lagShiftYM() * 0.80f - sprintT * 0.050f;
		float posZ = baseZ + phys.forwardSmooth() * 0.008f + sprintT * 0.022f;
		rotYaw += phys.lagYawDeg() * 0.72f + sideSign * sprintT * 16.0f;
		rotPitch += phys.lagPitchDeg() * 0.72f + phys.verticalLagPitchDeg() * 0.65f - sprintT * 10.0f;
		rotRoll += phys.lagRollDeg() * 0.60f - phys.strafeSmooth() * 3.2f + (float) Math.sin(bobPhase) * 1.4f * bobAmp;

		// Solve 2-segment bent-elbow arm in true camera space gripping the exterior lower-side-rear corner (ZERO clipping!)
		if (!avatarState.isInvisible) {
			float halfW = bounds.sizeX() * 0.5f * invU * displayScale;
			float halfH = bounds.sizeY() * 0.5f * invU * displayScale;
			float halfD = bounds.sizeZ() * 0.5f * invU * displayScale;
			float armScale = 0.54f;
			float armHalfW = 0.125f * armScale;
			Matrix4f propCamMat = new Matrix4f()
				.translate(posX, posY, posZ)
				.rotateY((float) Math.toRadians(rotYaw))
				.rotateX((float) Math.toRadians(rotPitch))
				.rotateZ((float) Math.toRadians(rotRoll));
			Vector3f localContact = new Vector3f(
				sideSign * Math.min(halfW * 0.42f, 0.030f),
				-Math.min(halfH * 0.48f, 0.042f),
				Math.min(halfD * 0.25f, 0.020f)
			);
			Vector3f camWrist = propCamMat.transformPosition(localContact)
				.add(sideSign * armHalfW * 0.26f, -armHalfW * 0.16f, 0.006f);
			Vector3f camShoulder = new Vector3f(sideSign * 0.56f, -0.66f - equipProgress * 0.22f, -0.14f);
			FirstPersonArmRenderer.submitFirstPersonSingleTwoSegmentArm(
				poseStack, collector, avatarState, skinTex, packedLight,
				camShoulder, camWrist, sideSign * -16.0f, armScale, rightHand
			);
		}

		poseStack.pushPose();
		poseStack.translate(posX, posY, posZ);
		poseStack.rotateDegrees(Axis.YP, rotYaw);
		poseStack.rotateDegrees(Axis.XP, rotPitch);
		poseStack.rotateDegrees(Axis.ZP, rotRoll);
		poseStack.scale(displayScale, displayScale, displayScale);
		submitGeoModelWithHeat(
			poseStack, collector, assets, rawBones, centeredMirror, packedLight, 0xFFFFFFFF,
			skipMagRoundMask, 0.0f, false, false
		);
		poseStack.popPose();
	}

	/**
	 * Welds a standalone weapon prop (magazine, ammo box, optic, muzzle, foregrip, or tactical module)
	 * directly onto the articulated 11-bone forearm socket ({@code skel.rArmLM()} / {@code skel.lArmLM()})
	 * so 3P held props move 100% locked to the bending elbow with zero floating or forearm piercing.
	 */
	public static boolean submitThirdPersonStandalonePropArticulated(
		ArticulatedSkeleton11 skel,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		HumanoidArm arm,
		String itemId
	) {
		return submitThirdPersonStandalonePropArticulated(
			skel, poseStack, collector, packedLight, arm, itemId,
			com.sector0.client.protocol.Sector0Messages.BODY_ACTION_NONE, 0.0f
		);
	}

	public static boolean submitThirdPersonStandalonePropArticulated(
		ArticulatedSkeleton11 skel,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		int packedLight,
		HumanoidArm arm,
		String itemId,
		int bodyActionKind,
		float actionProgress01
	) {
		if (skel == null || !WeaponAssetRegistry.isFirearmRelatedItem(itemId) || WeaponAssetRegistry.isWeaponId(itemId)) {
			return false;
		}
		WeaponAssetRegistry reg = Sector0ClientMod.weaponAssetRegistry();
		WeaponModelAssets assets = WeaponAssetRegistry.isAmmoBoxId(itemId)
			? reg.tryGetAmmo(itemId).orElse(null)
			: reg.tryGetAttachment(itemId).orElse(null);
		if (assets == null) {
			return false;
		}
		boolean isAmmoBox = WeaponAssetRegistry.isAmmoBoxId(itemId);
		boolean isMag = WeaponAssetRegistry.isMagazineId(itemId);
		Map<String, BoneMotion> propMotions = Map.of();
		if (isAmmoBox && bodyActionKind == com.sector0.client.protocol.Sector0Messages.BODY_ACTION_MAG_PACK) {
			var openOpt = assets.animations().findClip("open_lid");
			if (openOpt.isPresent()) {
				float openT = Math.min(openOpt.get().lengthSec(), Math.max(0.0f, actionProgress01) * 2.2f);
				propMotions = openOpt.get().sampleAll(openT);
			}
		}
		Map<String, Matrix4f> rawBones = resolveRawGeoBones(assets.geo(), propMotions);
		PropBoundsGeo bounds = resolvePropBoundsGeo(itemId, assets.geo());
		float invU = 1.0f / assets.unitsPerMeter();
		Matrix4f centeredMirror = new Matrix4f()
			.scaling(-invU, invU, invU)
			.translate(-bounds.cx(), -bounds.cy(), -bounds.cz());
		float scale = isAmmoBox ? 1.55f : (isMag ? 1.08f : Math.clamp(0.16f / Math.max(0.05f, bounds.maxExtent() * invU), 0.95f, 1.55f));
		float sideSign = arm == HumanoidArm.RIGHT ? 1.0f : -1.0f;
		float pitchDeg = -86.0f;
		Vector3f sock = EquipmentWorldRenderer.computeThirdPersonWristSocketLocal(
			bounds.sizeY() * 0.5f * invU, bounds.sizeZ() * 0.5f * invU, scale, pitchDeg, sideSign
		);

		poseStack.pushPose();
		poseStack.mulPose(arm == HumanoidArm.RIGHT ? skel.rArmLM() : skel.lArmLM());
		// Seat strictly outside the distal fist/sleeve face (Y <= -0.391 - postRotHalfY) with negative XP mapping +Y UP!
		poseStack.translate(sock.x, sock.y, sock.z);
		poseStack.rotateDegrees(Axis.XP, pitchDeg);
		poseStack.rotateDegrees(Axis.YP, sideSign * (isMag ? -14.0f : 12.0f));
		poseStack.scale(scale, scale, scale);
		submitGeoModelRaw(poseStack, collector, assets, rawBones, centeredMirror, packedLight, 0xFFFFFFFF, null, false);
		poseStack.popPose();
		return true;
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
		PropBoundsGeo bounds = resolvePropBoundsGeo(itemId, assets.geo());
		float invU = 1.0f / assets.unitsPerMeter();
		Matrix4f centeredMirror = new Matrix4f()
			.scaling(-invU, invU, invU)
			.translate(-bounds.cx(), -bounds.cy(), -bounds.cz());
		float scale = WeaponAssetRegistry.isAmmoBoxId(itemId) ? 1.55f : 1.25f;
		poseStack.pushPose();
		model.translateToHand(state, arm, poseStack);
		poseStack.rotateDegrees(Axis.XP, -90.0f);
		poseStack.rotateDegrees(Axis.YP, 180.0f);
		poseStack.translate(arm == HumanoidArm.LEFT ? -0.05f : 0.05f, 0.04f, -0.58f);
		poseStack.scale(scale, scale, scale);
		submitGeoModelRaw(poseStack, collector, assets, rawBones, centeredMirror, packedLight, 0xFFFFFFFF, null, false);
		poseStack.popPose();
	}

	private static PropBoundsGeo resolvePropBoundsGeo(String itemId, GeoModel geo) {
		return PROP_BOUNDS_CACHE.computeIfAbsent(itemId, key -> {
			float minX = Float.POSITIVE_INFINITY, minY = Float.POSITIVE_INFINITY, minZ = Float.POSITIVE_INFINITY;
			float maxX = Float.NEGATIVE_INFINITY, maxY = Float.NEGATIVE_INFINITY, maxZ = Float.NEGATIVE_INFINITY;
			for (GeoBone bone : geo.bones()) {
				for (BakedQuad q : bone.quads()) {
					for (BakedVertex v : q.vertices()) {
						minX = Math.min(minX, v.x());
						minY = Math.min(minY, v.y());
						minZ = Math.min(minZ, v.z());
						maxX = Math.max(maxX, v.x());
						maxY = Math.max(maxY, v.y());
						maxZ = Math.max(maxZ, v.z());
					}
				}
			}
			if (!Float.isFinite(minX)) {
				return new PropBoundsGeo(0, 0, 0, 2, 2, 2, 2);
			}
			float sx = Math.max(0.2f, maxX - minX);
			float sy = Math.max(0.2f, maxY - minY);
			float sz = Math.max(0.2f, maxZ - minZ);
			return new PropBoundsGeo(
				(minX + maxX) * 0.5f, (minY + maxY) * 0.5f, (minZ + maxZ) * 0.5f,
				sx, sy, sz, Math.max(sx, Math.max(sy, sz))
			);
		});
	}

	private static ReloadPoseState computeActionChoreography(
		String rifleId,
		WeaponClientState ws,
		Vector3f restLeftIkM,
		Vector3f restMagSlotM,
		Vector3f restChargeM,
		Vector3f restBoltCatchM
	) {
		WeaponActionAnim anim = ws.actionAnim();
		if (anim == WeaponActionAnim.IDLE || anim == WeaponActionAnim.FIRE) {
			return ReloadPoseState.NONE;
		}
		float dur = Math.max(0.05f, ws.actionAnimDurationS());
		float t = Math.clamp(ws.actionAnimTimeS() / dur, 0.0f, 1.0f);

		if (anim == WeaponActionAnim.EQUIP) {
			float e = 1.0f - smoothstep(t);
			return new ReloadPoseState(
				-0.04f * e, -0.17f * e, 0.05f * e,
				-24.0f * e, 16.0f * e, 14.0f * e,
				0.0f, 0.0f, 0.0f, false, 0.0f, false, 0.0f, 0.0f, null
			);
		}
		if (anim == WeaponActionAnim.FIRE_MODE_SWITCH || anim == WeaponActionAnim.TACTICAL_TOGGLE) {
			float pulse = (float) Math.sin(t * Math.PI);
			return new ReloadPoseState(
				0.0f, -0.008f * pulse, 0.005f * pulse,
				4.5f * pulse, 3.0f * pulse, 9.0f * pulse,
				0.0f, 0.0f, 0.0f, false, 0.0f, false, 0.0f, 0.0f, null
			);
		}
		if (anim == WeaponActionAnim.MAG_CHECK) {
			float cant = smoothRampEnvelope(t, 0.14f, 0.84f);
			float pull = smoothRampEnvelope(t, 0.24f, 0.72f);
			float handBlend = smoothRampEnvelope(t, 0.12f, 0.86f);
			float magDrop = -0.085f * pull;
			Vector3f magGrip = new Vector3f(restMagSlotM.x - 0.015f, restMagSlotM.y - 0.11f + magDrop, restMagSlotM.z + 0.01f);
			return new ReloadPoseState(
				-0.025f * cant, 0.028f * cant, 0.015f * cant,
				14.0f * cant, 24.0f * cant, -36.0f * cant,
				magDrop, 0.0f, 0.0f, false, 0.0f, false, 0.0f, handBlend, magGrip
			);
		}

		if (anim == WeaponActionAnim.RELOAD_TACTICAL || anim == WeaponActionAnim.RELOAD_DRY) {
			boolean dry = anim == WeaponActionAnim.RELOAD_DRY;
			boolean isAk = WeaponAssetRegistry.ID_AK12_2023.equals(rifleId);
			float magEnd = dry ? WeaponClientState.RELOAD_DRY_MAG_PHASE_END : WeaponClientState.RELOAD_TAC_MAG_PHASE_END;
			float cant = smoothRampEnvelope(t, 0.11f, 0.90f);

			float magDropY = 0.0f;
			float magOffsetZ = 0.0f;
			float magPitchDeg = 0.0f;
			boolean hideMag = false;
			float boltPullU = (!isAk && dry) ? 2.45f : 0.0f;
			float boltCatchPressU = 0.0f;
			float leftBlend = 0.0f;
			Vector3f leftTarget = new Vector3f(restLeftIkM);
			Vector3f magHandBase = new Vector3f(restMagSlotM.x - 0.014f, restMagSlotM.y - 0.120f, restMagSlotM.z + 0.008f);
			Vector3f magDownHand = new Vector3f(magHandBase.x - 0.045f, magHandBase.y - 0.24f, magHandBase.z + 0.055f);

			float uMag = Math.clamp(t / magEnd, 0.0f, 1.0f);
			float magOutKick = (t <= magEnd && uMag >= 0.14f && uMag <= 0.30f)
				? (float) Math.sin(((uMag - 0.14f) / 0.16f) * Math.PI)
				: 0.0f;
			float seatKick = (t <= magEnd + 0.05f && uMag >= 0.72f && uMag <= 0.88f)
				? (float) Math.sin(((uMag - 0.72f) / 0.16f) * Math.PI)
				: 0.0f;

			float extraDx = 0.0f;
			float extraDy = 0.0f;
			float extraDz = 0.0f;
			float extraPitch = 0.0f;
			float extraYaw = 0.0f;
			float extraRoll = 0.0f;

			if (t <= magEnd) {
				if (uMag < 0.14f) {
					leftBlend = smoothstep(uMag / 0.14f);
					leftTarget.set(magHandBase);
				} else if (uMag < 0.42f) {
					float p = smoothstep((uMag - 0.14f) / 0.28f);
					magDropY = -0.28f * p;
					if (isAk) {
						magOffsetZ = -0.024f * p;
						magPitchDeg = -18.0f * p;
					}
					leftBlend = 1.0f;
					leftTarget.set(magHandBase).lerp(magDownHand, p);
				} else if (uMag < 0.56f) {
					hideMag = true;
					magDropY = -0.28f;
					leftBlend = 1.0f;
					leftTarget.set(magDownHand);
				} else if (uMag < 0.78f) {
					float p = smoothstep((uMag - 0.56f) / 0.22f);
					magDropY = -0.28f * (1.0f - p);
					if (isAk) {
						magOffsetZ = -0.022f * (1.0f - p);
						magPitchDeg = -16.0f * (1.0f - p);
					}
					leftBlend = 1.0f;
					leftTarget.set(magDownHand).lerp(magHandBase, p);
				} else {
					leftBlend = dry ? 1.0f : (1.0f - smoothstep((uMag - 0.80f) / 0.20f));
					leftTarget.set(magHandBase);
				}
			} else if (dry) {
				float uBolt = Math.clamp((t - magEnd) / (1.0f - magEnd), 0.0f, 1.0f);
				float boltEnv = smoothRampEnvelope(uBolt, 0.12f, 0.86f);
				if (isAk) {
					// AK-12: left hand reaches to right-side charging handle, racks cleanly back, and releases into battery
					Vector3f chargeGrab = new Vector3f(restChargeM.x + 0.018f, restChargeM.y + 0.006f, restChargeM.z + 0.012f);
					extraRoll = 16.0f * boltEnv;
					extraYaw = 8.0f * boltEnv;
					if (uBolt < 0.24f) {
						float p = smoothstep(uBolt / 0.24f);
						leftBlend = 1.0f;
						leftTarget.set(magHandBase).lerp(chargeGrab, p);
					} else if (uBolt < 0.56f) {
						float p = smoothstep((uBolt - 0.24f) / 0.32f);
						boltPullU = 3.1f * p;
						leftBlend = 1.0f;
						leftTarget.set(chargeGrab.x, chargeGrab.y, chargeGrab.z + (boltPullU * WEAPON_1P_SCALE / 32.0f));
						extraDz = 0.014f * p;
						extraPitch = 2.4f * p;
					} else if (uBolt < 0.72f) {
						float p = smoothstep((uBolt - 0.56f) / 0.16f);
						boltPullU = 3.1f * (1.0f - p);
						leftBlend = 1.0f;
						leftTarget.set(chargeGrab.x + 0.018f * p, chargeGrab.y + 0.010f * p, chargeGrab.z + (boltPullU * WEAPON_1P_SCALE / 32.0f));
						float snap = (float) Math.sin(p * Math.PI);
						extraDz = -0.012f * snap;
						extraDy = -0.010f * snap;
						extraPitch = -2.8f * snap;
						extraRoll += 4.5f * snap;
					} else {
						float p = smoothstep((uBolt - 0.72f) / 0.28f);
						boltPullU = 0.0f;
						leftBlend = 1.0f - p;
						leftTarget.set(chargeGrab.x + 0.018f, chargeGrab.y + 0.010f, chargeGrab.z);
					}
				} else {
					// M4A1: bolt starts visibly locked open; left palm arcs out and SLAPS left-side bolt_catch paddle!
					Vector3f slapWindup = new Vector3f(restBoltCatchM.x - 0.055f, restBoltCatchM.y + 0.010f, restBoltCatchM.z + 0.008f);
					Vector3f slapContact = new Vector3f(restBoltCatchM.x - 0.006f, restBoltCatchM.y + 0.002f, restBoltCatchM.z + 0.005f);
					Vector3f slapBounce = new Vector3f(restBoltCatchM.x - 0.032f, restBoltCatchM.y - 0.006f, restBoltCatchM.z + 0.008f);
					extraRoll = -5.0f * boltEnv;
					extraYaw = -4.0f * boltEnv;
					if (uBolt < 0.26f) {
						float p = smoothstep(uBolt / 0.26f);
						boltPullU = 2.45f;
						leftBlend = 1.0f;
						leftTarget.set(magHandBase).lerp(slapWindup, p);
					} else if (uBolt < 0.42f) {
						float p = smoothstep((uBolt - 0.26f) / 0.16f);
						leftBlend = 1.0f;
						leftTarget.set(slapWindup).lerp(slapContact, p);
						if (uBolt >= 0.34f) {
							float sp = smoothstep((uBolt - 0.34f) / 0.08f);
							boltCatchPressU = 0.14f * sp;
							boltPullU = 2.45f * (1.0f - 0.65f * sp);
						} else {
							boltPullU = 2.45f;
						}
					} else if (uBolt < 0.62f) {
						float p = smoothstep((uBolt - 0.42f) / 0.20f);
						float boltSnap = Math.clamp((uBolt - 0.42f) / 0.08f, 0.0f, 1.0f);
						boltPullU = 2.45f * 0.35f * (1.0f - smoothstep(boltSnap));
						boltCatchPressU = 0.14f * (1.0f - p);
						leftBlend = 1.0f;
						leftTarget.set(slapContact).lerp(slapBounce, p);
						float jolt = (float) Math.sin(p * Math.PI);
						extraDx = 0.015f * jolt;
						extraDy = -0.009f * jolt;
						extraRoll -= 7.5f * jolt;
						extraPitch = 2.6f * jolt;
					} else {
						float p = smoothstep((uBolt - 0.62f) / 0.38f);
						boltPullU = 0.0f;
						leftBlend = 1.0f - p;
						leftTarget.set(slapBounce);
					}
				}
			}

			return new ReloadPoseState(
				-0.032f * cant + extraDx,
				0.022f * cant - 0.010f * magOutKick + 0.018f * seatKick + extraDy,
				0.026f * cant + extraDz,
				14.0f * cant - 2.4f * magOutKick + 4.6f * seatKick + extraPitch,
				18.0f * cant + extraYaw,
				-34.0f * cant - 4.0f * magOutKick + 5.5f * seatKick + extraRoll,
				magDropY,
				magOffsetZ,
				magPitchDeg,
				hideMag,
				boltPullU,
				dry,
				boltCatchPressU,
				leftBlend,
				leftTarget
			);
		}
		return ReloadPoseState.NONE;
	}

	private static float windowEnvelope(float p, float start, float end) {
		if (p <= start || p >= end || end <= start) {
			return 0.0f;
		}
		return smoothRampEnvelope((p - start) / (end - start), 0.25f, 0.75f);
	}

	private static float smoothRampEnvelope(float t, float riseEnd, float fallStart) {
		if (t <= 0.0f || t >= 1.0f) {
			return 0.0f;
		}
		if (t < riseEnd) {
			return smoothstep(t / Math.max(0.01f, riseEnd));
		}
		if (t > fallStart) {
			return 1.0f - smoothstep((t - fallStart) / Math.max(0.01f, 1.0f - fallStart));
		}
		return 1.0f;
	}

	private static long lastGraphStepNs;
	private static WeaponAnimationGraph.EvaluatedPose lastGraphPose;
	private static String lastGraphWeaponId = "";

	/**
	 * Advances weapon kinematics and {@link WeaponAnimationGraph} unconditionally once per live render frame,
	 * even while inventory/medical/gear screens are open or 1P hands are temporarily hidden.
	 */
	public static void stepWeaponAnimationGraphUnconditional(Minecraft mc) {
		if (mc == null || mc.player == null || mc.level == null || mc.isPaused()) {
			return;
		}
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		WeaponAssetRegistry reg = Sector0ClientMod.weaponAssetRegistry();
		if (ws == null || reg == null) {
			return;
		}
		ItemStack mainStack = mc.player.getMainHandItem();
		ItemStack offStack = mc.player.getOffhandItem();
		String mainId = WeaponAssetRegistry.resolveHeldItemId(mainStack).orElse(null);
		String offId = WeaponAssetRegistry.resolveHeldItemId(offStack).orElse(null);
		boolean mainFirearmRelated = WeaponAssetRegistry.isFirearmRelatedItem(mainId);
		boolean offStandaloneProp = WeaponAssetRegistry.isFirearmRelatedItem(offId) && !WeaponAssetRegistry.isWeaponId(offId);
		stepFirstPersonRenderKinematics(
			mc, ws, reg,
			mainFirearmRelated ? mainId : (offStandaloneProp ? offId : ""),
			mainFirearmRelated ? mainStack : (offStandaloneProp ? offStack : ItemStack.EMPTY)
		);
		if (!WeaponAssetRegistry.isWeaponId(mainId)) {
			lastGraphPose = null;
			lastGraphWeaponId = "";
			return;
		}
		WeaponModelAssets rifleAssets = reg.tryGetWeapon(mainId).orElse(null);
		if (rifleAssets == null) {
			return;
		}
		long nowNs = Sector0WorldRenderer.frameTimeNs();
		if (lastGraphStepNs != 0L && Math.abs(nowNs - lastGraphStepNs) < 500_000L && mainId.equals(lastGraphWeaponId)) {
			return;
		}
		float graphDtS = (lastGraphStepNs == 0L || (nowNs - lastGraphStepNs) > 150_000_000L)
			? (1.0f / 60.0f)
			: Math.clamp((nowNs - lastGraphStepNs) * 1e-9f, 0.0005f, 0.05f);
		lastGraphStepNs = nowNs;
		String baseLocomotionClip = selectBaseLocomotionClip(ws, ws.physics());
		applyBaseLocomotionWithTransitions(ws.animationGraph(), baseLocomotionClip);
		WeaponAnimationGraph.EvaluatedPose pose = ws.animationGraph().stepAndEvaluate(
			rifleAssets.animations(), graphDtS, ws.adsProgress01()
		);
		ws.updateCameraBoneFromGraph(pose);
		lastGraphPose = pose;
		lastGraphWeaponId = mainId;
	}

	public record FirstPersonArmTargets(
		Vector3f rightShoulderM,
		Vector3f rightFistM,
		Vector3f leftShoulderM,
		Vector3f leftFistM,
		float rightTwistDeltaDeg,
		float leftTwistDeltaDeg
	) {
	}

	public static boolean isBoneScaleHidden(BoneMotion motion) {
		if (motion == null) {
			return false;
		}
		float maxScale = Math.max(
			Math.abs(Float.isFinite(motion.scaleX()) ? motion.scaleX() : 1.0f),
			Math.max(
				Math.abs(Float.isFinite(motion.scaleY()) ? motion.scaleY() : 1.0f),
				Math.abs(Float.isFinite(motion.scaleZ()) ? motion.scaleZ() : 1.0f)
			)
		);
		return maxScale < 0.05f;
	}

	/**
	 * Resolves a bone-local offset {@code (localGeoX, localGeoY, localGeoZ)} (in raw geo units)
	 * through the bone's animated transform and view-space mirror/scale so hand IK tracks both
	 * translation AND rotation of moving magazines, charging handles, and bolt catches.
	 */
	public static Vector3f resolveBoneOffsetLocalMeters(
		GeoModel geo,
		Map<String, Matrix4f> rawBones,
		Matrix4f mirrorScale,
		String boneName,
		float localGeoX,
		float localGeoY,
		float localGeoZ,
		float fallbackX,
		float fallbackY,
		float fallbackZ
	) {
		Matrix4f frameGeo = resolveAnchorFrameGeo(geo, rawBones, boneName);
		if (frameGeo == null) {
			return new Vector3f(fallbackX, fallbackY, fallbackZ);
		}
		Vector3f pt = new Vector3f(localGeoX, localGeoY, localGeoZ);
		frameGeo.transformPosition(pt);
		mirrorScale.transformPosition(pt);
		return pt;
	}

	/**
	 * Computes 1P 2-segment arm shoulder/wrist IK anchors strictly locked to {@code hand_right_ik}
	 * and {@code hand_left_ik} during all two-handed holds (preventing double-applied locomotion offsets
	 * in {@code tac_sprint_loop}/{@code run_loop}), and cleanly locking {@code leftFistM} onto the live
	 * magazine body or charging handle/bolt catch during reloads, mag-checks, and first draws.
	 */
	public static FirstPersonArmTargets computeFirstPersonArmTargets(
		GeoModel geo,
		Map<String, Matrix4f> rawBaseBones,
		Matrix4f mirrorScale,
		float invU,
		Vector3f gripLeftHandLocalM,
		boolean hasVertGrip,
		boolean isM4,
		float adsT,
		float custT,
		boolean graphDrivesAction,
		WeaponActionAnim actionAnim,
		float actionProgress01,
		WeaponAnimationGraph.EvaluatedPose graphPose,
		Map<String, BoneMotion> baseMotions,
		ReloadPoseState reloadPose
	) {
		return computeFirstPersonArmTargets(
			isM4 ? WeaponAssetRegistry.ID_M4A1_BLOCK2 : WeaponAssetRegistry.ID_AK12_2023,
			geo, rawBaseBones, mirrorScale, invU, gripLeftHandLocalM, hasVertGrip, isM4,
			adsT, custT, graphDrivesAction, actionAnim, actionProgress01, graphPose, baseMotions, reloadPose
		);
	}

	public static FirstPersonArmTargets computeFirstPersonArmTargets(
		String weaponId,
		GeoModel geo,
		Map<String, Matrix4f> rawBaseBones,
		Matrix4f mirrorScale,
		float invU,
		Vector3f gripLeftHandLocalM,
		boolean hasVertGrip,
		boolean isM4,
		float adsT,
		float custT,
		boolean graphDrivesAction,
		WeaponActionAnim actionAnim,
		float actionProgress01,
		WeaponAnimationGraph.EvaluatedPose graphPose,
		Map<String, BoneMotion> baseMotions,
		ReloadPoseState reloadPose
	) {
		boolean isPistol = WeaponAssetRegistry.isPistolId(weaponId);
		boolean isAwm = WeaponAssetRegistry.ID_AWM_338.equals(weaponId);
		boolean isSvds = WeaponAssetRegistry.ID_SVDS.equals(weaponId);
		boolean isDeagle = WeaponAssetRegistry.ID_DEAGLE_50.equals(weaponId);
		boolean isGlock = WeaponAssetRegistry.ID_GLOCK17.equals(weaponId);
		Vector3f rightIkM = resolveAnchorLocalMeters(geo, rawBaseBones, mirrorScale, "hand_right_ik", 0.0f, -0.036f, 0.012f);
		// Seat 1P hands cleanly WITHOUT swallowing the handguard or colliding wrists on pistols:
		// - Rifles/snipers: support hand sits clearly outside/under the lower handguard bevel so blocky forearm never pokes through M-LOK vents
		// - Pistols: firing hand seats behind the backstrap (+0.012, -0.012, +0.022) and support palm cups outside-left (-0.056, -0.024, -0.018)
		Vector3f baseLeftFist = gripLeftHandLocalM != null
			? new Vector3f(
				gripLeftHandLocalM.x - (hasVertGrip ? 0.022f : (isPistol ? 0.056f : 0.034f)),
				gripLeftHandLocalM.y - (hasVertGrip ? 0.030f : (isPistol ? 0.024f : 0.044f)),
				gripLeftHandLocalM.z + (hasVertGrip ? 0.010f : (isPistol ? -0.018f : 0.010f))
			)
			: resolveAnchorLocalMeters(geo, rawBaseBones, mirrorScale, "hand_left_ik", 0.0f, 0.017f, -0.285f)
				.add(isPistol ? -0.056f : -0.034f, isPistol ? -0.024f : -0.044f, isPistol ? -0.018f : 0.010f);

		Vector3f rightFistM = isPistol
			? new Vector3f(rightIkM.x + 0.012f, rightIkM.y - 0.012f, rightIkM.z + 0.022f)
			: new Vector3f(rightIkM.x + 0.004f, rightIkM.y - 0.012f, rightIkM.z + 0.008f);
		Vector3f rightShoulderM = new Vector3f(
			rightFistM.x + (isPistol ? 0.14f : 0.16f),
			rightFistM.y - (isPistol ? 0.18f : 0.21f),
			rightFistM.z + (isPistol ? 0.34f : 0.35f)
		);
		Vector3f leftFistM = new Vector3f(
			baseLeftFist.x,
			baseLeftFist.y - (isPistol ? 0.0f : 0.003f * adsT),
			baseLeftFist.z
		);
		Vector3f leftShoulderM = new Vector3f(
			leftFistM.x - Mth.lerp(adsT, isPistol ? 0.16f : 0.19f, isPistol ? 0.12f : 0.13f),
			leftFistM.y - Mth.lerp(adsT, isPistol ? 0.19f : 0.26f, isPistol ? 0.21f : 0.31f),
			leftFistM.z + Mth.lerp(adsT, isPistol ? 0.35f : 0.33f, isPistol ? 0.31f : 0.27f)
		);

		float rightTwistDeltaDeg = isPistol ? 6.0f : 0.0f;
		float leftTwistDeltaDeg = isPistol ? -14.0f : (hasVertGrip ? 0.0f : 16.0f);
		float armAnimMask = (1.0f - custT) * (graphDrivesAction ? 1.0f : (1.0f - adsT * 0.75f));
		Map<String, BoneMotion> poseMotions = graphPose != null ? graphPose.boneMotions() : Map.of();
		if (armAnimMask > 1e-3f) {
			BoneMotion rRoot = poseMotions.get("right_arm_root");
			BoneMotion rFore = poseMotions.get("right_forearm");
			BoneMotion lRoot = poseMotions.get("left_arm_root");
			BoneMotion lFore = poseMotions.get("left_forearm");
			if (rRoot != null) {
				rightShoulderM.add(
					Math.clamp(-rRoot.dx() * invU * 0.30f * armAnimMask, -0.03f, 0.03f),
					Math.clamp(rRoot.dy() * invU * 0.30f * armAnimMask, -0.03f, 0.03f),
					Math.clamp(rRoot.dz() * invU * 0.30f * armAnimMask, -0.03f, 0.03f)
				);
			}
			if (rFore != null) {
				rightTwistDeltaDeg += Math.clamp((float) Math.toDegrees(rFore.rotZRad() + rFore.rotYRad() * 0.35f) * armAnimMask, -28.0f, 28.0f);
			}
			if (lRoot != null) {
				leftShoulderM.add(
					Math.clamp(-lRoot.dx() * invU * 0.25f * armAnimMask, -0.035f, 0.035f),
					Math.clamp(lRoot.dy() * invU * 0.25f * armAnimMask, -0.035f, 0.035f),
					Math.clamp(lRoot.dz() * invU * 0.25f * armAnimMask, -0.035f, 0.035f)
				);
			}
			if (lFore != null) {
				leftTwistDeltaDeg += Math.clamp((float) Math.toDegrees(lFore.rotZRad() + lFore.rotYRad() * 0.35f) * armAnimMask, -35.0f, 35.0f);
			}
		}

		// Off-hand & charging-handle manipulation:
		// - M4A1: left hand drops mag completely off-screen, seats & bottom-slaps fresh mag, then slaps left-side bolt_catch.
		// - AK-12: left hand rocks/drops mag completely off-screen, rocks/slaps fresh mag, and returns cleanly to handguard;
		//   right hand lifts off pistol grip to grab the outer right-side steel charging_handle knob (zero receiver clipping!).
		if (graphDrivesAction && custT < 0.2f && actionAnim != null) {
			float p = Math.clamp(actionProgress01, 0.0f, 1.0f);
			if (actionAnim == WeaponActionAnim.BOLT_CYCLE && isAwm) {
				// Manual bolt-action sniper cycle: right hand lifts off thumbhole grip, wraps around the rotating outer
				// teardrop bolt knob on charging_handle, pulls straight back (ejecting .338 brass!), shoves forward,
				// slams bolt handle down, and returns smoothly to grip!
				float boltHandW = 0.0f;
				float clearX = 0.0f;
				if (p > 0.04f && p < 0.94f) {
					if (p < 0.16f) {
						float u = (p - 0.04f) / 0.12f;
						boltHandW = smoothstep(u);
						clearX = 0.036f * Mth.sin(u * Mth.PI);
					} else if (p <= 0.78f) {
						boltHandW = 1.0f;
					} else {
						float u = (p - 0.78f) / 0.16f;
						boltHandW = 1.0f - smoothstep(u);
						clearX = 0.028f * Mth.sin(u * Mth.PI);
					}
				}
				if (boltHandW > 1e-4f) {
					Vector3f knobM = resolveBoneOffsetLocalMeters(
						geo, rawBaseBones, mirrorScale, "charging_handle",
						-2.12f, -0.36f, 0.0f,
						rightFistM.x + 0.065f, rightFistM.y + 0.085f, rightFistM.z - 0.04f
					).add(0.014f, -0.008f, 0.010f);
					rightFistM.lerp(knobM, boltHandW);
					rightFistM.x += clearX;
					rightTwistDeltaDeg += 26.0f * boltHandW;
				}
			} else if (actionAnim == WeaponActionAnim.MAG_CHECK) {
				float magWeight;
				if (p < 0.14f) {
					magWeight = smoothstep(p / 0.14f);
				} else if (p <= 0.74f) {
					magWeight = 1.0f;
				} else {
					magWeight = 1.0f - smoothstep(Math.clamp((p - 0.74f) / 0.20f, 0.0f, 1.0f));
				}
				if (magWeight > 1e-4f) {
					float magGripYGeo = isPistol ? -1.85f : (isAwm ? -2.2f : (isM4 ? -2.0f : -2.6f));
					Vector3f primaryMagM = resolveBoneOffsetLocalMeters(
						geo, rawBaseBones, mirrorScale, "slot_mag",
						0.0f, magGripYGeo, 0.0f,
						leftFistM.x, leftFistM.y - 0.08f, leftFistM.z + 0.12f
					).add(-0.004f, 0.006f, 0.008f);
					leftFistM.lerp(primaryMagM, magWeight);
				}
			} else if (actionAnim == WeaponActionAnim.RELOAD_TACTICAL) {
				float magWeight;
				if (p < 0.09f) {
					magWeight = smoothstep(p / 0.09f);
				} else if (p <= 0.67f) {
					magWeight = 1.0f;
				} else {
					magWeight = 1.0f - smoothstep(Math.clamp((p - 0.67f) / 0.19f, 0.0f, 1.0f));
				}
				if (magWeight > 1e-4f) {
					boolean primaryHidden = isBoneScaleHidden(baseMotions != null ? baseMotions.get("slot_mag") : null);
					boolean hasExtra = graphPose != null && graphPose.showExtraMag();
					float magGripYGeo = isPistol ? -1.85f : (isAwm ? -2.2f : (isM4 ? -2.4f : -2.8f));
					Vector3f primaryMagM = resolveBoneOffsetLocalMeters(
						geo, rawBaseBones, mirrorScale, "slot_mag",
						0.0f, magGripYGeo, 0.0f,
						leftFistM.x, leftFistM.y - 0.08f, leftFistM.z + 0.12f
					).add(-0.004f, 0.006f, 0.008f);
					Vector3f targetMagM = primaryMagM;
					if (hasExtra) {
						Vector3f extraMagM = resolveBoneOffsetLocalMeters(
							geo, rawBaseBones, mirrorScale, "slot_mag_extra",
							0.0f, magGripYGeo, 0.0f,
							leftFistM.x, leftFistM.y - 0.08f, leftFistM.z + 0.12f
						).add(-0.004f, 0.006f, 0.008f);
						float extraBlend = primaryHidden ? 1.0f : smoothstep(Math.clamp((p - 0.24f) / 0.08f, 0.0f, 1.0f));
						targetMagM = new Vector3f(primaryMagM).lerp(extraMagM, extraBlend);
					}
					// Drive left fist cleanly below the bottom edge of 1P camera during off-screen pouch swap
					float pouchDip = windowEnvelope(p, 0.19f, 0.39f);
					if (pouchDip > 1e-4f) {
						targetMagM.add(-0.032f * pouchDip, -0.135f * pouchDip, 0.042f * pouchDip);
					}
					// Crisp Tarkov bottom palm-slap: quick drop below floorplate (p=0.55..0.59) then punch up (p=0.61..0.63)
					if (p > 0.54f && p < 0.66f) {
						float slapY = p < 0.60f
							? -0.058f * Mth.sin(((p - 0.54f) / 0.06f) * Mth.PI)
							: 0.014f * Mth.sin(((p - 0.60f) / 0.06f) * Mth.PI);
						targetMagM.add(0.0f, slapY, 0.0f);
					}
					leftFistM.lerp(targetMagM, magWeight);
				}
			} else if (actionAnim == WeaponActionAnim.RELOAD_DRY) {
				if (isM4 || isGlock) {
					float boltStart = isGlock ? 0.64f : 0.56f;
					float boltEnd = isGlock ? 0.82f : 0.74f;
					if (p < boltStart) {
						float magWeight = smoothstep(Math.clamp(p / 0.08f, 0.0f, 1.0f));
						if (magWeight > 1e-4f) {
							boolean primaryHidden = isBoneScaleHidden(baseMotions != null ? baseMotions.get("slot_mag") : null);
							boolean hasExtra = graphPose != null && graphPose.showExtraMag();
							float magGripYGeo = isGlock ? -1.8f : -2.4f;
							Vector3f primaryMagM = resolveBoneOffsetLocalMeters(
								geo, rawBaseBones, mirrorScale, "slot_mag",
								0.0f, magGripYGeo, 0.0f,
								leftFistM.x, leftFistM.y - 0.08f, leftFistM.z + 0.12f
							).add(-0.004f, 0.006f, 0.008f);
							Vector3f targetMagM = primaryMagM;
							if (hasExtra) {
								Vector3f extraMagM = resolveBoneOffsetLocalMeters(
									geo, rawBaseBones, mirrorScale, "slot_mag_extra",
									0.0f, magGripYGeo, 0.0f,
									leftFistM.x, leftFistM.y - 0.08f, leftFistM.z + 0.12f
								).add(-0.004f, 0.006f, 0.008f);
								float extraBlend = primaryHidden ? 1.0f : smoothstep(Math.clamp((p - 0.20f) / 0.07f, 0.0f, 1.0f));
								targetMagM = new Vector3f(primaryMagM).lerp(extraMagM, extraBlend);
							}
							float pouchDip = windowEnvelope(p, 0.16f, 0.34f);
							if (pouchDip > 1e-4f) {
								targetMagM.add(-0.032f * pouchDip, -0.135f * pouchDip, 0.042f * pouchDip);
							}
							if (p > 0.46f && p < 0.58f) {
								float slapY = p < 0.52f
									? -0.056f * Mth.sin(((p - 0.46f) / 0.06f) * Mth.PI)
									: 0.014f * Mth.sin(((p - 0.52f) / 0.06f) * Mth.PI);
								targetMagM.add(0.0f, slapY, 0.0f);
							}
							leftFistM.lerp(targetMagM, magWeight);
						}
					} else {
						Vector3f boltTargetM = resolveBoneOffsetLocalMeters(
							geo, rawBaseBones, mirrorScale, "bolt_catch",
							0.32f, 0.0f, 0.0f,
							leftFistM.x, leftFistM.y, leftFistM.z + 0.14f
						).add(-0.016f, -0.010f, 0.008f);
						float tapMid = isGlock ? 0.74f : 0.65f;
						if (p > tapMid && p < tapMid + 0.07f) {
							float paddleTap = Mth.sin(((p - tapMid) / 0.07f) * Mth.PI);
							boltTargetM.add(0.014f * paddleTap, isGlock ? -0.010f * paddleTap : 0.0f, 0.0f);
						}
						if (p < boltStart + 0.07f) {
							Vector3f seatedMagM = resolveBoneOffsetLocalMeters(
								geo, rawBaseBones, mirrorScale, "slot_mag",
								0.0f, isGlock ? -1.8f : -2.4f, 0.0f,
								leftFistM.x, leftFistM.y - 0.08f, leftFistM.z + 0.12f
							).add(-0.004f, 0.006f, 0.008f);
							float u = smoothstep((p - boltStart) / 0.07f);
							leftFistM.set(seatedMagM).lerp(boltTargetM, u);
						} else {
							float backToHandguard = smoothstep(Math.clamp((p - boltEnd) / 0.16f, 0.0f, 1.0f));
							leftFistM.lerp(boltTargetM, 1.0f - backToHandguard);
						}
					}
				} else if (isDeagle) {
					// Desert Eagle dry reload: left hand swaps heavy 7-rd steel mag (p=0.0..0.60), then sweeps OVER
					// the top of the brushed stainless rear slide (bolt_carrier) to rack & slam it home (p=0.60..0.90)!
					if (p < 0.60f) {
						float magWeight = smoothstep(Math.clamp(p / 0.08f, 0.0f, 1.0f));
						boolean primaryHidden = isBoneScaleHidden(baseMotions != null ? baseMotions.get("slot_mag") : null);
						boolean hasExtra = graphPose != null && graphPose.showExtraMag();
						Vector3f primaryMagM = resolveBoneOffsetLocalMeters(
							geo, rawBaseBones, mirrorScale, "slot_mag",
							0.0f, -1.9f, 0.0f,
							leftFistM.x, leftFistM.y - 0.08f, leftFistM.z + 0.10f
						).add(-0.004f, 0.006f, 0.008f);
						Vector3f targetMagM = primaryMagM;
						if (hasExtra) {
							Vector3f extraMagM = resolveBoneOffsetLocalMeters(
								geo, rawBaseBones, mirrorScale, "slot_mag_extra",
								0.0f, -1.9f, 0.0f,
								leftFistM.x, leftFistM.y - 0.08f, leftFistM.z + 0.10f
							).add(-0.004f, 0.006f, 0.008f);
							float extraBlend = primaryHidden ? 1.0f : smoothstep(Math.clamp((p - 0.21f) / 0.07f, 0.0f, 1.0f));
							targetMagM = new Vector3f(primaryMagM).lerp(extraMagM, extraBlend);
						}
						float pouchDip = windowEnvelope(p, 0.17f, 0.36f);
						if (pouchDip > 1e-4f) {
							targetMagM.add(-0.032f * pouchDip, -0.135f * pouchDip, 0.042f * pouchDip);
						}
						if (p > 0.50f && p < 0.60f) {
							float slapY = p < 0.55f
								? -0.056f * Mth.sin(((p - 0.50f) / 0.05f) * Mth.PI)
								: 0.015f * Mth.sin(((p - 0.55f) / 0.05f) * Mth.PI);
							targetMagM.add(0.0f, slapY, 0.0f);
						}
						leftFistM.lerp(targetMagM, magWeight);
					} else {
						Vector3f slideTopM = resolveBoneOffsetLocalMeters(
							geo, rawBaseBones, mirrorScale, "bolt_carrier",
							0.45f, 0.72f, 0.10f,
							leftFistM.x - 0.02f, leftFistM.y + 0.10f, leftFistM.z
						).add(-0.014f, 0.008f, 0.010f);
						if (p < 0.70f) {
							Vector3f seatedMagM = resolveBoneOffsetLocalMeters(
								geo, rawBaseBones, mirrorScale, "slot_mag",
								0.0f, -1.9f, 0.0f,
								leftFistM.x, leftFistM.y - 0.08f, leftFistM.z + 0.10f
							).add(-0.004f, 0.006f, 0.008f);
							float u = smoothstep((p - 0.60f) / 0.10f);
							leftFistM.set(seatedMagM).lerp(slideTopM, u);
						} else if (p <= 0.83f) {
							leftFistM.set(slideTopM);
						} else {
							float backU = smoothstep(Math.clamp((p - 0.83f) / 0.14f, 0.0f, 1.0f));
							leftFistM.lerp(slideTopM, 1.0f - backU);
						}
						leftTwistDeltaDeg -= 24.0f * windowEnvelope(p, 0.62f, 0.88f);
					}
				} else {
					// AK-12 / SVDS / AWM dry reload:
					// 1) Left hand handles mag swap + bottom slap, then returns cleanly to handguard.
					float magEnd = isAwm ? 0.58f : 0.53f;
					float leftMagW;
					if (p < 0.08f) {
						leftMagW = smoothstep(p / 0.08f);
					} else if (p <= magEnd) {
						leftMagW = 1.0f;
					} else {
						leftMagW = 1.0f - smoothstep(Math.clamp((p - magEnd) / 0.10f, 0.0f, 1.0f));
					}
					if (leftMagW > 1e-4f) {
						boolean primaryHidden = isBoneScaleHidden(baseMotions != null ? baseMotions.get("slot_mag") : null);
						boolean hasExtra = graphPose != null && graphPose.showExtraMag();
						float magGripYGeo = isAwm ? -2.2f : -2.8f;
						Vector3f primaryMagM = resolveBoneOffsetLocalMeters(
							geo, rawBaseBones, mirrorScale, "slot_mag",
							0.0f, magGripYGeo, 0.0f,
							leftFistM.x, leftFistM.y - 0.08f, leftFistM.z + 0.12f
						).add(-0.004f, 0.006f, 0.008f);
						Vector3f targetMagM = primaryMagM;
						if (hasExtra) {
							Vector3f extraMagM = resolveBoneOffsetLocalMeters(
								geo, rawBaseBones, mirrorScale, "slot_mag_extra",
								0.0f, magGripYGeo, 0.0f,
								leftFistM.x, leftFistM.y - 0.08f, leftFistM.z + 0.12f
							).add(-0.004f, 0.006f, 0.008f);
							float extraBlend = primaryHidden ? 1.0f : smoothstep(Math.clamp((p - 0.20f) / 0.07f, 0.0f, 1.0f));
							targetMagM = new Vector3f(primaryMagM).lerp(extraMagM, extraBlend);
						}
						float pouchDip = windowEnvelope(p, 0.16f, 0.33f);
						if (pouchDip > 1e-4f) {
							targetMagM.add(-0.032f * pouchDip, -0.135f * pouchDip, 0.042f * pouchDip);
						}
						if (p > 0.45f && p < 0.56f) {
							float slapY = p < 0.50f
								? -0.056f * Mth.sin(((p - 0.45f) / 0.05f) * Mth.PI)
								: 0.014f * Mth.sin(((p - 0.50f) / 0.06f) * Mth.PI);
							targetMagM.add(0.0f, slapY, 0.0f);
						}
						leftFistM.lerp(targetMagM, leftMagW);
					}
					// 2) Right hand lifts off pistol grip, grips outer tip of right-side steel charging_handle / AWM bolt knob,
					//    cycles cleanly back & forward, then returns to pistol grip (zero receiver clipping!).
					float rackS = isAwm ? 0.60f : 0.56f;
					float rackHoldS = isAwm ? 0.68f : 0.65f;
					float rackHoldE = isAwm ? 0.87f : 0.77f;
					float rackE = isAwm ? 0.96f : 0.90f;
					float rightRackW = 0.0f;
					float swingClearX = 0.0f;
					if (p > rackS && p < rackE) {
						if (p < rackHoldS) {
							float u = (p - rackS) / (rackHoldS - rackS);
							rightRackW = smoothstep(u);
							swingClearX = 0.032f * Mth.sin(u * Mth.PI);
						} else if (p <= rackHoldE) {
							rightRackW = 1.0f;
						} else {
							float u = (p - rackHoldE) / (rackE - rackHoldE);
							rightRackW = 1.0f - smoothstep(u);
							swingClearX = 0.026f * Mth.sin(u * Mth.PI);
						}
					}
					if (rightRackW > 1e-4f) {
						float kx = isAwm ? -2.12f : (isSvds ? -0.78f : -1.00f);
						float ky = isAwm ? -0.36f : (isSvds ? 0.08f : 0.18f);
						Vector3f handleKnobM = resolveBoneOffsetLocalMeters(
							geo, rawBaseBones, mirrorScale, "charging_handle",
							kx, ky, 0.05f,
							rightFistM.x + 0.055f, rightFistM.y + 0.075f, rightFistM.z - 0.09f
						).add(0.016f, -0.014f, 0.014f);
						rightFistM.lerp(handleKnobM, rightRackW);
						rightFistM.x += swingClearX;
						rightTwistDeltaDeg += 22.0f * rightRackW;
					}
				}
			} else if (actionAnim == WeaponActionAnim.DRAW_FIRST) {
				float rackWeight = smoothRampEnvelope(Math.clamp((p - 0.14f) / 0.64f, 0.0f, 1.0f), 0.22f, 0.75f);
				if (rackWeight > 1e-4f) {
					if (isM4) {
						Vector3f rackTargetM = resolveBoneOffsetLocalMeters(
							geo, rawBaseBones, mirrorScale, "charging_handle",
							0.0f, 0.0f, 0.0f,
							leftFistM.x, leftFistM.y, leftFistM.z + 0.16f
						).add(-0.010f, -0.012f, 0.010f);
						leftFistM.lerp(rackTargetM, rackWeight);
					} else if (isPistol) {
						// Pistol first-draw press-check / chamber slide rack by left hand over slide!
						Vector3f slideRackM = resolveBoneOffsetLocalMeters(
							geo, rawBaseBones, mirrorScale, "bolt_carrier",
							0.42f, 0.68f, 0.10f,
							leftFistM.x - 0.02f, leftFistM.y + 0.09f, leftFistM.z
						).add(-0.014f, 0.006f, 0.010f);
						leftFistM.lerp(slideRackM, rackWeight);
						leftTwistDeltaDeg -= 22.0f * rackWeight;
					} else {
						float kx = isAwm ? -2.12f : (isSvds ? -0.78f : -1.00f);
						float ky = isAwm ? -0.36f : (isSvds ? 0.08f : 0.18f);
						Vector3f handleKnobM = resolveBoneOffsetLocalMeters(
							geo, rawBaseBones, mirrorScale, "charging_handle",
							kx, ky, 0.05f,
							rightFistM.x + 0.055f, rightFistM.y + 0.075f, rightFistM.z - 0.09f
						).add(0.016f, -0.014f, 0.014f);
						rightFistM.lerp(handleKnobM, rackWeight);
						rightTwistDeltaDeg += 20.0f * rackWeight;
					}
				}
			}
		}

		if (reloadPose != null && reloadPose.leftHandBlend() > 1e-4f && reloadPose.leftHandOverrideM() != null) {
			leftFistM.lerp(reloadPose.leftHandOverrideM(), reloadPose.leftHandBlend());
		}

		return new FirstPersonArmTargets(
			rightShoulderM, rightFistM, leftShoulderM, leftFistM, rightTwistDeltaDeg, leftTwistDeltaDeg
		);
	}

	/**
	 * Routes base locomotion transitions through authored {@code run_start}, {@code tac_sprint_start},
	 * and {@code run_end} one-shot intro clips before seamlessly looping into the steady cycle.
	 */
	public static void applyBaseLocomotionWithTransitions(WeaponAnimationGraph graph, String targetClip) {
		if (graph == null) {
			return;
		}
		String target = (targetClip == null || targetClip.isBlank()) ? "idle" : targetClip;
		String cur = graph.currentBaseClip();
		String queued = graph.queuedBaseLoopClip();
		boolean wasRun = "run_loop".equals(cur) || "run_start".equals(cur) || "run_loop".equals(queued);
		boolean wasTac = "tac_sprint_loop".equals(cur) || "tac_sprint_start".equals(cur) || "tac_sprint_loop".equals(queued);

		if ("tac_sprint_loop".equals(target)) {
			if (!wasTac) {
				graph.setBaseLocomotionWithIntro("tac_sprint_start", "tac_sprint_loop", 0.08f);
			} else {
				graph.setBaseLocomotion("tac_sprint_loop", WeaponAnimationGraph.DEFAULT_CROSSFADE_S);
			}
			return;
		}
		if ("run_loop".equals(target)) {
			if (!wasRun && !wasTac) {
				graph.setBaseLocomotionWithIntro("run_start", "run_loop", 0.08f);
			} else {
				graph.setBaseLocomotion("run_loop", WeaponAnimationGraph.DEFAULT_CROSSFADE_S);
			}
			return;
		}
		if ((wasRun || wasTac)
			&& ("idle".equals(target) || "crouch_idle".equals(target) || target.startsWith("walk_"))) {
			graph.setBaseLocomotionWithIntro("run_end", target, 0.08f);
			return;
		}
		graph.setBaseLocomotion(target, WeaponAnimationGraph.DEFAULT_CROSSFADE_S);
	}

	public static float computeVisualRecoilPitchScale(float adsT) {
		return Mth.lerp(Math.clamp(adsT, 0.0f, 1.0f), 0.52f, 0.58f);
	}

	public static String selectBaseLocomotionClipForTest(WeaponClientState ws, WeaponProceduralPhysics phys) {
		return selectBaseLocomotionClip(ws, phys);
	}

	private static String selectBaseLocomotionClip(WeaponClientState ws, WeaponProceduralPhysics phys) {
		if (ws.isLocalCrawling()) {
			return "crawl_loop";
		}
		if (ws.getLocalStance() == PlayerStance.PRONE) {
			return "prone_idle";
		}
		// Always sprint low-ready (run_loop) — never erratic high-port muzzle-up tac_sprint_loop!
		if (phys.sprintBlend01() > 0.25f && !ws.isReloading() && ws.actionAnim() != WeaponActionAnim.BOLT_CYCLE) {
			return "run_loop";
		}
		if (ws.isReloading()) {
			// Keep base clip steady during reload so direction changes never yank or snap the rifle while procedural bob carries walk sway.
			return ws.getLocalStance() == PlayerStance.CROUCHING ? "crouch_idle" : "idle";
		}
		if (ws.adsProgress01() > 0.5f && phys.walkBobStrength01() > 0.15f) {
			return "walk_aiming";
		}
		if (phys.walkBobStrength01() > 0.15f) {
			float strafe = phys.strafeSmooth();
			float fwd = phys.forwardSmooth();
			if (Math.abs(strafe) > Math.abs(fwd) + 0.15f) {
				return strafe > 0.0f ? "walk_strafe_r" : "walk_strafe_l";
			}
			return fwd < -0.15f ? "walk_backward" : "walk_forward";
		}
		if (ws.getLocalStance() == PlayerStance.CROUCHING) {
			return "crouch_idle";
		}
		return "idle";
	}

	private static Map<String, BoneMotion> buildRifleBoneMotions(
		WeaponModelAssets rifleAssets,
		WeaponClientState ws,
		boolean hasOptic,
		ReloadPoseState reloadPose,
		WeaponAnimationGraph.EvaluatedPose graphPose,
		float adsT,
		float custT
	) {
		Map<String, BoneMotion> motions = new HashMap<>();
		if (graphPose != null && !graphPose.boneMotions().isEmpty()) {
			motions.putAll(graphPose.boneMotions());
		}
		// Smoothly damp locomotion weapon_body motion to zero in ADS & Customize, calm run_loop sway,
		// and smoothly interpolate prone/crawl scaling (zero 1-frame snap on sprint -> dive/prone!).
		boolean actionActive = ws.animationGraph().isActionActive();
		String curBase = ws.animationGraph().currentBaseClip();
		float proneBlend = Math.clamp(ws.physics().proneProgress01(), 0.0f, 1.0f);
		float crawlBlend = Math.clamp(ws.physics().crawlBlend01(), 0.0f, 1.0f);
		float nonProneScale = ("run_loop".equals(curBase) || "run_start".equals(curBase))
			? 0.88f
			: ((adsT < 0.35f && ws.physics().timeSinceLastShotS() < 0.16f) ? 0.52f : 1.0f);
		float proneScale = Mth.lerp(crawlBlend, 0.40f, 0.25f);
		float locoScale = Mth.lerp(proneBlend, nonProneScale, proneScale);
		float locoBodyScale = (1.0f - adsT) * (1.0f - custT) * locoScale;
		float locoZScale = 1.0f - proneBlend;
		float bodyScale = actionActive ? (1.0f - custT) : locoBodyScale;
		float zFactor = actionActive ? 1.0f : locoZScale;
		if (bodyScale < 0.999f || zFactor < 0.999f) {
			for (String rootName : new String[] {"weapon_body", "weapon_root"}) {
				BoneMotion m = motions.get(rootName);
				if (m != null) {
					if (bodyScale <= 1e-3f) {
						motions.remove(rootName);
					} else {
						motions.put(rootName, new BoneMotion(
							m.dx() * bodyScale, m.dy() * bodyScale, m.dz() * bodyScale * zFactor,
							m.rotXRad() * bodyScale, m.rotYRad() * bodyScale, m.rotZRad() * bodyScale
						));
					}
				}
			}
		}

		// Smooth monotonic draw/put_away envelope blended straight into live base locomotion (run_loop/prone_idle/idle)
		// so drawing while sprinting NEVER teleports at the end of EQUIP!
		WeaponActionAnim curAct = ws.actionAnim();
		if (actionActive && custT < 0.1f && (curAct == WeaponActionAnim.PUT_AWAY || curAct == WeaponActionAnim.EQUIP)) {
			float p = Math.clamp(ws.animationGraph().lastActionProgress01(), 0.0f, 1.0f);
			float stow01 = curAct == WeaponActionAnim.PUT_AWAY ? smoothstep(p) : (1.0f - p) * (1.0f - p);
			BoneMotion rawBase = ws.animationGraph().lastBaseWeaponBody();
			float bDx = rawBase.dx() * locoBodyScale;
			float bDy = rawBase.dy() * locoBodyScale;
			float bDz = rawBase.dz() * locoBodyScale * locoZScale;
			float bRx = rawBase.rotXRad() * locoBodyScale;
			float bRy = rawBase.rotYRad() * locoBodyScale;
			float bRz = rawBase.rotZRad() * locoBodyScale;
			float sDx = -1.4f;
			float sDy = -3.8f;
			float sDz = 1.9f;
			float sRx = (float) Math.toRadians(-18.0f);
			float sRy = (float) Math.toRadians(12.0f);
			float sRz = (float) Math.toRadians(-10.0f);
			motions.put("weapon_body", new BoneMotion(
				Mth.lerp(stow01, bDx, sDx),
				Mth.lerp(stow01, bDy, sDy),
				Mth.lerp(stow01, bDz, sDz),
				Mth.lerp(stow01, bRx, sRx),
				Mth.lerp(stow01, bRy, sRy),
				Mth.lerp(stow01, bRz, sRz)
			));
			motions.remove("weapon_root");
		}
		// Prone reload rifle cant only — NEVER add post-hoc pouch translation onto slot_mag / slot_mag_extra
		// (that shoved magazines backward straight through the receiver & trigger guard before clearing the magwell!).
		if (actionActive && custT < 0.1f && ws.getLocalStance() == PlayerStance.PRONE
			&& (curAct == WeaponActionAnim.RELOAD_TACTICAL || curAct == WeaponActionAnim.RELOAD_DRY)) {
			float p = Math.clamp(ws.animationGraph().lastActionProgress01(), 0.0f, 1.0f);
			float cantW = smoothRampEnvelope(p, 0.16f, 0.80f);
			BoneMotion wb = motions.getOrDefault("weapon_body", BoneMotion.ZERO);
			motions.put("weapon_body", new BoneMotion(
				wb.dx() - 0.45f * cantW, wb.dy(), wb.dz(),
				wb.rotXRad(), wb.rotYRad() - (float) Math.toRadians(6.0f * cantW),
				wb.rotZRad() + (float) Math.toRadians(9.0f * cantW)
			));
		}

		// Fold M4A1 flip-up irons -90 deg whenever an optic is mounted
		if (hasOptic && WeaponAssetRegistry.ID_M4A1_BLOCK2.equals(rifleAssets.id())) {
			float foldRad = (float) Math.toRadians(-90.0f);
			motions.put("irons_front", new BoneMotion(0, 0, 0, foldRad, 0, 0));
			motions.put("irons_rear", new BoneMotion(0, 0, 0, foldRad, 0, 0));
		}

		// Procedural bolt/slide kick & hold-open (respects each weapon's authored slide/bolt travel & skips bolt-action auto-kick)
		String rifleId = rifleAssets.id();
		boolean reciprocatesHandle = WeaponAssetRegistry.ID_AK12_2023.equals(rifleId)
			|| WeaponAssetRegistry.ID_SVDS.equals(rifleId);
		boolean skipBoltHoldInDryReload = curAct == WeaponActionAnim.RELOAD_DRY && graphPose != null
			&& graphPose.boneMotions().containsKey("bolt_carrier");
		float holdOpenZ = (!skipBoltHoldInDryReload && ws.isBoltLockedOpen()) ? boltHoldOpenTravelU(rifleId) : 0.0f;
		float boltZ = reloadPose.overrideBoltZ()
			? reloadPose.boltPullU()
			: Math.max(reloadPose.boltPullU(), Math.max(holdOpenZ, ws.boltKickU()));
		if (boltZ > 1e-3f) {
			BoneMotion prev = motions.getOrDefault("bolt_carrier", BoneMotion.ZERO);
			motions.put("bolt_carrier", new BoneMotion(prev.dx(), prev.dy(), Math.max(prev.dz(), boltZ), prev.rotXRad(), prev.rotYRad(), prev.rotZRad()));
			if (reciprocatesHandle) {
				BoneMotion ch = motions.getOrDefault("charging_handle", BoneMotion.ZERO);
				motions.put("charging_handle", new BoneMotion(ch.dx(), ch.dy(), Math.max(ch.dz(), boltZ), ch.rotXRad(), ch.rotYRad(), ch.rotZRad()));
			}
		}
		if (!reciprocatesHandle && reloadPose.boltCatchPressU() > 1e-4f) {
			motions.put("bolt_catch", new BoneMotion(-reloadPose.boltCatchPressU(), 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));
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

		// M4 ejection port dust cover is modeled open downward at rest so the brass bolt stays visible;
		// fire/draw_first clips apply subtle flutter without swinging it back across the port.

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

	/**
	 * Resolves the 1st-person ADS rifle translation {@code (adsX, adsY, adsZ)} in view-space meters so the
	 * camera eye aligns dead-center through the equipped optic's {@code eye_anchor} (or {@code backup_eye_anchor}
	 * for ACOG 1× top irons) at {@link AttachmentDef#adsEyeReliefZM()}, with safe fallback to iron sights.
	 */
	public static Vector3f resolveAdsEyeTransformMeters(
		WeaponModelAssets rifleAssets,
		WeaponModelAssets opticAssets,
		AttachmentDef opticDef,
		boolean backupIrons
	) {
		float unitsPerM = (rifleAssets != null && Float.isFinite(rifleAssets.unitsPerMeter()) && rifleAssets.unitsPerMeter() > 0.0f)
			? rifleAssets.unitsPerMeter()
			: WeaponSpecLoader.DEFAULT_UNITS_PER_METER;
		float scale1p = weapon1pScale(rifleAssets != null ? rifleAssets.id() : null);
		float invU = scale1p / unitsPerM;
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);
		WeaponModelMeta meta = rifleAssets != null ? rifleAssets.meta() : null;
		float[] ironU = (meta != null && meta.adsIronEyeOffsetU().length >= 3)
			? meta.adsIronEyeOffsetU()
			: new float[] {0.0f, 3.68f, 5.2f};
		float ironReliefZ = meta != null
			? meta.adsIronEyeReliefM()
			: (WeaponAssetRegistry.isPistolId(rifleAssets != null ? rifleAssets.id() : null) ? 0.50f : WeaponSpecLoader.DEFAULT_ADS_EYE_RELIEF_Z_M);
		float fallbackX = Float.isFinite(ironU[0]) ? ironU[0] * invU : 0.0f;
		float fallbackY = Float.isFinite(ironU[1]) ? -ironU[1] * invU : -0.115f * scale1p;
		float fallbackZ = -ironReliefZ - (Float.isFinite(ironU[2]) ? ironU[2] * invU : 0.0f);

		Map<String, Matrix4f> rifleBones = rifleAssets != null ? resolveRawGeoBones(rifleAssets.geo(), Map.of()) : Map.of();
		if (rifleAssets != null) {
			Matrix4f ironAimGeo = resolveAnchorFrameGeo(rifleAssets.geo(), rifleBones, "sight_iron_aim");
			if (ironAimGeo != null) {
				Vector3f ironLocalM = new Vector3f();
				new Matrix4f(mirrorScale).mul(ironAimGeo).transformPosition(ironLocalM);
				if (ironLocalM.isFinite()) {
					fallbackX = -ironLocalM.x;
					fallbackY = -ironLocalM.y;
					fallbackZ = -ironReliefZ - ironLocalM.z;
				}
			}
		}

		if (rifleAssets == null || opticAssets == null || opticDef == null) {
			return new Vector3f(fallbackX, fallbackY, fallbackZ);
		}

		Matrix4f slotOpticGeo = resolveAnchorFrameGeo(rifleAssets.geo(), rifleBones, AttachSlotKind.OPTIC.anchorBoneName());
		if (slotOpticGeo == null) {
			return new Vector3f(fallbackX, fallbackY, fallbackZ);
		}

		Map<String, Matrix4f> opticBones = resolveRawGeoBones(opticAssets.geo(), Map.of());
		boolean useBackup = backupIrons && opticDef.hasBackupIrons();
		Matrix4f eyeGeo = null;
		if (useBackup) {
			eyeGeo = resolveAnchorFrameGeo(opticAssets.geo(), opticBones, "backup_eye_anchor");
		}
		if (eyeGeo == null) {
			eyeGeo = resolveAnchorFrameGeo(opticAssets.geo(), opticBones, "eye_anchor");
		}
		if (eyeGeo == null) {
			eyeGeo = resolveAnchorFrameGeo(opticAssets.geo(), opticBones, "lens_rear");
		}
		if (eyeGeo == null) {
			eyeGeo = resolveAnchorFrameGeo(opticAssets.geo(), opticBones, "reticle_plane");
		}
		if (eyeGeo == null) {
			return new Vector3f(fallbackX, fallbackY, fallbackZ);
		}

		Vector3f eyeLocalM = new Vector3f();
		new Matrix4f(mirrorScale).mul(slotOpticGeo).mul(eyeGeo).transformPosition(eyeLocalM);
		if (!eyeLocalM.isFinite()) {
			return new Vector3f(fallbackX, fallbackY, fallbackZ);
		}

		float targetReliefZ = useBackup
			? 0.215f
			: Math.clamp(opticDef.adsEyeReliefZM(), 0.06f, 0.45f);
		return new Vector3f(
			-eyeLocalM.x,
			-eyeLocalM.y,
			-targetReliefZ - eyeLocalM.z
		);
	}

	private static boolean projectViewOcularLensCircle(
		Minecraft mc,
		Matrix4f weaponViewPose,
		Matrix4f attRootMeterMat,
		Matrix4f lensRearGeo,
		float lensRadiusM,
		WeaponClientState ws
	) {
		Matrix4f viewFromLens = new Matrix4f(weaponViewPose).mul(attRootMeterMat).mul(lensRearGeo);
		Vector3f centerV = viewFromLens.transformPosition(new Vector3f(0.0f, 0.0f, 0.0f));
		if (!centerV.isFinite() || centerV.z >= -0.02f) {
			return false;
		}
		Vector3f upV = viewFromLens.transformDirection(new Vector3f(0.0f, 1.0f, 0.0f));
		if (upV.lengthSquared() < 1e-6f) {
			return false;
		}
		upV.normalize();
		Vector3f topV = new Vector3f(centerV).fma(lensRadiusM, upV);
		if (!topV.isFinite() || topV.z >= -0.02f) {
			return false;
		}
		var win = mc.getWindow();
		float fbW = Math.max(1.0f, win.getWidth());
		float fbH = Math.max(1.0f, win.getHeight());
		float aspect = fbW / fbH;
		// 1P weapon renders in fixed 70-degree vertical hand FOV
		float tanHalfHand = (float) Math.tan(Math.toRadians(35.0));

		float ndcX = centerV.x / (-centerV.z * tanHalfHand * aspect);
		float ndcY = centerV.y / (-centerV.z * tanHalfHand);
		float topNdcY = topV.y / (-topV.z * tanHalfHand);

		// OpenGL bottom-left UV space matching s0_weapon_fx.fsh texCoord
		float lensU = ndcX * 0.5f + 0.5f;
		float lensV = ndcY * 0.5f + 0.5f;
		float lensRadiusNormY = Math.abs(topNdcY - ndcY) * 0.5f;
		if (!Float.isFinite(lensU) || !Float.isFinite(lensV) || !Float.isFinite(lensRadiusNormY) || lensRadiusNormY <= 0.02f) {
			return false;
		}
		ws.updateProjectedOcularLens(lensU, lensV, lensRadiusNormY, true);
		return true;
	}

	private static void submitFirstPersonWeaponHands(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderer<?> avatarRenderer,
		AvatarRenderState avatarState,
		Identifier skinTex,
		int packedLight,
		Vector3f rightIkM,
		Vector3f leftIkM,
		float adsT,
		boolean hasVerticalGrip
	) {
		// Solid natural-proportion Minecraft forearms aimed via exact 2-point IK from off-screen shoulders directly onto
		// pistol grip (hand_right_ik) and tucked cleanly underneath the mid-handguard (including C-key customize mode!).
		float armScale = Mth.lerp(adsT, 0.64f, 0.56f);

		Vector3f rightFist = new Vector3f(rightIkM.x + 0.008f, rightIkM.y - 0.032f, rightIkM.z + 0.020f);
		Vector3f rightShoulder = new Vector3f(rightFist.x + 0.18f, rightFist.y - 0.24f, rightFist.z + 0.36f);
		submitFirstPersonArmBetween(
			poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
			rightShoulder, rightFist, -16.0f, armScale, true
		);

		Vector3f leftFist = new Vector3f(
			leftIkM.x + 0.010f * adsT,
			leftIkM.y - 0.022f * adsT,
			leftIkM.z
		);
		Vector3f leftShoulder = new Vector3f(
			leftFist.x - Mth.lerp(adsT, 0.21f, 0.14f),
			leftFist.y - Mth.lerp(adsT, 0.31f, 0.36f),
			leftFist.z + Mth.lerp(adsT, 0.32f, 0.26f)
		);
		submitFirstPersonArmBetween(
			poseStack, collector, avatarRenderer, avatarState, skinTex, packedLight,
			leftShoulder, leftFist, hasVerticalGrip ? 8.0f : 18.0f, armScale, false
		);
	}

	/**
	 * Exact 2-point 1P arm placer: cancels {@code AvatarRenderer.renderHand}'s built-in {@code (±5/16, +2/16, 0)}
	 * pivot offset &amp; {@code ±0.1 rad} zRot so the forearm extends cleanly along {@code shoulderM -> fistM} with
	 * the fist gripping dead-on at {@code fistM}.
	 */
	private static void submitFirstPersonArmBetween(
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
			shoulderM, fistM, twistDeg, armScale, rightArm
		);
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
		submitGeoModelWithHeat(
			poseStack, collector, assets, rawGeoBones, rootMeterMat, packedLight, tintArgb,
			skipMagRoundMask, heat01, flirActive, allBonesHot, null
		);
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
		boolean allBonesHot,
		ScopeInteriorCull scopeCull
	) {
		final Matrix4f rootCopy = new Matrix4f(rootMeterMat);
		final float hotFrac = heat01 > 0.22f ? Math.clamp((heat01 - 0.22f) / 0.78f, 0.0f, 1.0f) : 0.0f;
		if (flirActive && hotFrac > 0.02f && allBonesHot) {
			Sector0ClientMod.decalAtlas().ensureUploaded();
		}
		final Identifier texId = (flirActive && hotFrac > 0.02f && allBonesHot)
			? Sector0ClientMod.decalAtlas().solidWhiteTextureId()
			: assets.textureId();
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutout(texId),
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
						? (flirActive ? LightCoordsUtil.FULL_BRIGHT : LightCoordsUtil.lightCoordsWithEmission(packedLight, Math.round(3.0f + hotFrac * 12.0f)))
						: packedLight;
					int boneTint = tintArgb;
					if (heatedBone) {
						if (flirActive) {
							boneTint = ThermalGlowColor.fromHeat(Math.clamp(0.45f + hotFrac * 0.55f, 0.0f, 1.0f));
						} else {
							int g = Math.clamp(Math.round(255.0f - hotFrac * 85.0f), 140, 255);
							int b = Math.clamp(Math.round(255.0f - hotFrac * 140.0f), 90, 255);
							boneTint = 0xFF000000 | (255 << 16) | (g << 8) | b;
						}
					}
					worldMat.set(basePose).mul(rootCopy).mul(bmGeo);
					boneRot.set(rootCopy).mul(new Matrix3f(bmGeo));
					normalMat.set(baseNorm).mul(boneRot).scale(assets.unitsPerMeter());
					List<BakedQuad> quadsToEmit = bone.quads();
					if (scopeCull != null && isScopeCullableBone(bone.name())) {
						List<BakedQuad> filtered = new java.util.ArrayList<>(quadsToEmit.size());
						for (BakedQuad q : quadsToEmit) {
							if (!shouldCullScopeInteriorQuadInAds(
								bone.name(), q,
								scopeCull.lensCenterX(), scopeCull.lensCenterY(),
								scopeCull.lensRearZ(), scopeCull.eyeZ(), scopeCull.ocularRadiusU()
							)) {
								filtered.add(q);
							}
						}
						quadsToEmit = filtered;
					}
					if (!quadsToEmit.isEmpty()) {
						Sector0WorldRenderer.emitQuads(vc, quadsToEmit, worldMat, normalMat, boneLight, boneTint, pos, norm);
					}
				}
			}
		);

		// Additive blackbody thermal glow pass (cherry-red -> orange -> bright white-orange) over dark steel barrel & muzzle
		if (!flirActive && hotFrac > 0.01f) {
			final float glowHeat = 0.15f + hotFrac * 0.85f;
			collector.order(1).submitCustomGeometry(
				poseStack,
				Sector0WorldRenderer.barrelHeatQuads(),
				(pose, vc) -> {
					Matrix4f basePose = pose.pose();
					Matrix4f worldMat = new Matrix4f();
					Vector3f pos = new Vector3f();
					for (GeoBone bone : assets.geo().bones()) {
						if (isSkippedMagRoundBone(bone.name(), skipMagRoundMask)) {
							continue;
						}
						if (!allBonesHot && !"barrel_assembly".equals(bone.name())) {
							continue;
						}
						Matrix4f bmGeo = rawGeoBones.get(bone.name());
						if (bmGeo == null || bone.quads().isEmpty()) {
							continue;
						}
						float minZ = Float.POSITIVE_INFINITY;
						float maxZ = Float.NEGATIVE_INFINITY;
						float invSpanZ = 0.0f;
						if (!allBonesHot) {
							for (BakedQuad q : bone.quads()) {
								minZ = Math.min(minZ, Math.min(Math.min(q.v0().z(), q.v1().z()), Math.min(q.v2().z(), q.v3().z())));
								maxZ = Math.max(maxZ, Math.max(Math.max(q.v0().z(), q.v1().z()), Math.max(q.v2().z(), q.v3().z())));
							}
							invSpanZ = 1.0f / Math.max(maxZ - minZ, 1e-3f);
						}
						worldMat.set(basePose).mul(rootCopy).mul(bmGeo);
						for (BakedQuad q : bone.quads()) {
							emitWeaponHeatVertex(vc, worldMat, q.v0(), allBonesHot, maxZ, invSpanZ, glowHeat, pos);
							emitWeaponHeatVertex(vc, worldMat, q.v1(), allBonesHot, maxZ, invSpanZ, glowHeat, pos);
							emitWeaponHeatVertex(vc, worldMat, q.v2(), allBonesHot, maxZ, invSpanZ, glowHeat, pos);
							emitWeaponHeatVertex(vc, worldMat, q.v3(), allBonesHot, maxZ, invSpanZ, glowHeat, pos);
						}
					}
				}
			);
		}
	}

	private static void emitWeaponHeatVertex(
		VertexConsumer vc,
		Matrix4f worldMat,
		BakedVertex v,
		boolean uniformGlow,
		float maxZ,
		float invSpanZ,
		float glowHeat,
		Vector3f pos
	) {
		float localHeat = uniformGlow
			? glowHeat
			: ThermalGlowColor.longitudinalBarrelHeat(glowHeat, Math.clamp((maxZ - v.z()) * invSpanZ, 0.0f, 1.0f));
		int glowArgb = ThermalGlowColor.glowArgb(localHeat);
		worldMat.transformPosition(pos.set(v.x(), v.y(), v.z()));
		vc.addVertex(pos.x, pos.y, pos.z).setColor(glowArgb);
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

	public static float computeHandInvFovRatioFromBaseFov(float baseWorldFovDeg) {
		float safeBase = Math.clamp(Float.isFinite(baseWorldFovDeg) ? baseWorldFovDeg : 70.0f, 30.0f, 110.0f);
		float tanWorld = (float) Math.tan(Math.toRadians(safeBase * 0.5));
		float tanHand = (float) Math.tan(Math.toRadians(35.0));
		return Math.clamp(tanHand / Math.max(0.1f, tanWorld), 0.50f, 1.50f);
	}

	/**
	 * Converts Pass A world-space torso shoulder sockets into hand-FOV (70 deg) camera space so 1P firearm arms
	 * weld pixel-for-pixel onto the visible left &amp; right sides of the player's torso when looking down, while
	 * keeping non-stretched compact reach when looking ahead and smoothly blending out in ADS/prone/customize.
	 */
	public static void resolveFirstPersonBodyAnchoredShoulders(
		Vector3f defaultRCam,
		Vector3f defaultLCam,
		Vector3f realRCam,
		Vector3f realLCam,
		float baseWorldFovDeg,
		float adsT,
		float proneT,
		float custT,
		boolean hasBodyShoulders,
		Vector3f outRCam,
		Vector3f outLCam
	) {
		outRCam.set(defaultRCam);
		outLCam.set(defaultLCam);
		if (!hasBodyShoulders || realRCam == null || realLCam == null || !realRCam.isFinite() || !realLCam.isFinite()) {
			return;
		}
		float bodyBlend = (1.0f - smoothstep(Math.clamp(adsT, 0.0f, 1.0f)))
			* (1.0f - Math.clamp(proneT, 0.0f, 1.0f))
			* (1.0f - Math.clamp(custT, 0.0f, 1.0f));
		if (bodyBlend <= 1e-3f) {
			return;
		}
		float invFovRatio = computeHandInvFovRatioFromBaseFov(baseWorldFovDeg);
		float rx = Math.clamp(realRCam.x * invFovRatio, 0.14f, 0.65f);
		float ry = Math.clamp(realRCam.y * invFovRatio, -0.65f, -0.06f);
		float rz = Math.clamp(Math.min(realRCam.z, -0.06f), -0.55f, -0.06f);
		float lx = Math.clamp(realLCam.x * invFovRatio, -0.65f, -0.14f);
		float ly = Math.clamp(realLCam.y * invFovRatio, -0.65f, -0.06f);
		float lz = Math.clamp(Math.min(realLCam.z, -0.14f), -0.55f, -0.14f);
		outRCam.lerp(new Vector3f(rx, ry, rz), bodyBlend);
		outLCam.lerp(new Vector3f(lx, ly, lz), bodyBlend);
	}

	private static float resolveHandToWorldFovRatio(Minecraft mc) {
		float worldFovDeg = 70.0f;
		Camera cam = (mc != null && mc.gameRenderer != null) ? mc.gameRenderer.mainCamera() : null;
		if (cam != null && Float.isFinite(cam.getFov()) && cam.getFov() > 5.0f) {
			worldFovDeg = Math.clamp(cam.getFov(), 5.0f, 170.0f);
		} else if (mc != null && mc.options != null && mc.options.fov() != null) {
			worldFovDeg = Math.clamp(mc.options.fov().get().floatValue(), 30.0f, 110.0f);
		}
		// Match 1P hand projection (70 deg base) to live zoomed world FOV so muzzle flash & tracers spawn visually ON the barrel tip
		float tanWorld = (float) Math.tan(Math.toRadians(worldFovDeg * 0.5));
		float tanHand = (float) Math.tan(Math.toRadians(35.0));
		return Math.clamp(tanWorld / Math.max(0.1f, tanHand), 0.10f, 2.20f);
	}

	/**
	 * Converts a 1P viewmodel point {@code (+X right, +Y up, -Z forward)} into exact world coordinates using
	 * Minecraft {@link Camera}'s orthonormal basis ({@code right = -leftVector, up = upVector, fwd = forwardVector}),
	 * eliminating the {@code Camera.rotation()} X-left mirror bug that previously spawned muzzle flashes/bullets sideways.
	 */
	private static double[] viewPointToWorld(Camera cam, float fovRatio, Vector3f viewPt) {
		var fwd = cam.forwardVector();
		var up = cam.upVector();
		var left = cam.leftVector();
		Vec3 cp = cam.position();
		float rx = viewPt.x * fovRatio;
		float ry = viewPt.y * fovRatio;
		float fz = -viewPt.z;
		double wx = cp.x - left.x() * rx + up.x() * ry + fwd.x() * fz;
		double wy = cp.y - left.y() * rx + up.y() * ry + fwd.y() * fz;
		double wz = cp.z - left.z() * rx + up.z() * ry + fwd.z() * fz;
		return new double[] {wx, wy, wz};
	}

	private static void updateWorldMuzzleFromViewPose(
		Camera cam,
		float fovRatio,
		Matrix4f weaponViewPose,
		Vector3f muzzleLocalM,
		Vector3f muzzleFwdLocal,
		WeaponClientState ws
	) {
		Vector3f muzzleView = new Vector3f(muzzleLocalM);
		weaponViewPose.transformPosition(muzzleView);
		Vector3f fwdView = muzzleFwdLocal != null ? new Vector3f(muzzleFwdLocal) : new Vector3f(0.0f, 0.0f, -1.0f);
		weaponViewPose.transformDirection(fwdView);
		if (fwdView.lengthSquared() > 1e-6f) {
			fwdView.normalize();
		} else {
			fwdView.set(0.0f, 0.0f, -1.0f);
		}

		double[] muzzleWorld = viewPointToWorld(cam, fovRatio, muzzleView);
		var fwd = cam.forwardVector();
		var up = cam.upVector();
		var left = cam.leftVector();
		float wfx = -left.x() * fwdView.x + up.x() * fwdView.y + fwd.x() * (-fwdView.z);
		float wfy = -left.y() * fwdView.x + up.y() * fwdView.y + fwd.y() * (-fwdView.z);
		float wfz = -left.z() * fwdView.x + up.z() * fwdView.y + fwd.z() * (-fwdView.z);
		float len = (float) Math.sqrt(wfx * wfx + wfy * wfy + wfz * wfz);
		if (len > 1e-6f) {
			wfx /= len;
			wfy /= len;
			wfz /= len;
		} else {
			wfx = fwd.x();
			wfy = fwd.y();
			wfz = fwd.z();
		}
		ws.setLastMuzzleWorldTransform(
			muzzleWorld[0], muzzleWorld[1], muzzleWorld[2],
			wfx, wfy, wfz
		);
	}

	/**
	 * Renders a large, clearly visible multi-shape fading pixel-art muzzle flash directly in 1P weapon view space
	 * right at {@code dynamicMuzzleLocalM} (outer warm golden-amber pixel cloud + inner blazing white core),
	 * matching the chunky Minecraft pixel-art flash aesthetic with smooth fast decay and per-shot shape variety.
	 */
	private static void submitFirstPersonPixelMuzzleFlash(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Vector3f muzzleLocalM,
		WeaponClientState.FirstPersonMuzzleFlashSnapshot flash
	) {
		float t = Math.clamp(flash.ageS() / Math.max(0.01f, flash.durationS()), 0.0f, 1.0f);
		if (t >= 1.0f) {
			return;
		}
		// Fast explosive bloom over first 22% of life, then smooth expanding fade-out!
		float bloom = t < 0.22f ? (0.76f + 0.28f * (t / 0.22f)) : (1.04f + 0.34f * ((t - 0.22f) / 0.78f));
		float alpha = (1.0f - t) * (1.0f - t * 0.35f);
		float baseHalf = (flash.suppressed() ? 0.085f : 0.245f) * bloom;
		float outerAlpha = Math.clamp(alpha * (flash.suppressed() ? 0.50f : 0.92f), 0.0f, 1.0f);
		if (outerAlpha <= 0.015f) {
			return;
		}
		int v = flash.variant() & 3;
		float u0 = (v & 1) * 0.5f + 0.008f;
		float u1 = u0 + 0.484f;
		float v0 = ((v >>> 1) & 1) * 0.5f + 0.008f;
		float v1 = v0 + 0.484f;
		if (flash.flipU()) {
			float tmp = u0; u0 = u1; u1 = tmp;
		}
		if (flash.flipV()) {
			float tmp = v0; v0 = v1; v1 = tmp;
		}
		final float fu0 = u0, fu1 = u1, fv0 = v0, fv1 = v1;
		// Shift warm white -> golden amber -> smoky warm orange as it dissipates
		int gOuter = Math.clamp(Math.round(255.0f - t * 52.0f), 190, 255);
		int bOuter = Math.clamp(Math.round(255.0f - t * 125.0f), 115, 255);
		final int outerArgb = (Math.clamp(Math.round(outerAlpha * 255.0f), 0, 255) << 24)
			| (255 << 16) | (gOuter << 8) | bOuter;
		float coreAlpha = Math.clamp((1.0f - t * 1.45f) * (flash.suppressed() ? 0.45f : 0.96f), 0.0f, 1.0f);
		final int coreArgb = (Math.clamp(Math.round(coreAlpha * 255.0f), 0, 255) << 24) | 0x00FFFFFF;

		final float cx = muzzleLocalM.x;
		final float cy = muzzleLocalM.y;
		final float cz = muzzleLocalM.z - (flash.suppressed() ? 0.025f : 0.055f);
		final float cosR = (float) Math.cos(flash.rollRad());
		final float sinR = (float) Math.sin(flash.rollRad());

		collector.order(2).submitCustomGeometry(
			poseStack,
			RenderTypes.entityTranslucent(MUZZLE_FLASH_PIXEL_ATLAS),
			(pose, vc) -> {
				Matrix4f mat = pose.pose();
				Vector3f p = new Vector3f();
				emitViewAlignedPixelFlashQuad(mat, vc, p, cx, cy, cz, baseHalf, cosR, sinR, fu0, fv0, fu1, fv1, outerArgb);
				if (coreAlpha > 0.02f) {
					// Camera looks down -Z in 1P view space: cz + 0.012f places blazing white core cleanly IN FRONT of amber outer glow!
					emitViewAlignedPixelFlashQuad(mat, vc, p, cx, cy, cz + 0.012f, baseHalf * 0.56f, -sinR, cosR, fu0, fv0, fu1, fv1, coreArgb);
				}
			}
		);
	}

	private static void emitViewAlignedPixelFlashQuad(
		Matrix4f mat,
		VertexConsumer vc,
		Vector3f tmp,
		float cx, float cy, float cz,
		float half,
		float cosR, float sinR,
		float u0, float v0, float u1, float v1,
		int argb
	) {
		float rx = cosR * half;
		float ry = sinR * half;
		float ux = -sinR * half;
		float uy = cosR * half;
		mat.transformPosition(tmp.set(cx - rx - ux, cy - ry - uy, cz));
		vc.addVertex(tmp.x, tmp.y, tmp.z, argb, u0, v1, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 0.0f, 1.0f);
		mat.transformPosition(tmp.set(cx + rx - ux, cy + ry - uy, cz));
		vc.addVertex(tmp.x, tmp.y, tmp.z, argb, u1, v1, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 0.0f, 1.0f);
		mat.transformPosition(tmp.set(cx + rx + ux, cy + ry + uy, cz));
		vc.addVertex(tmp.x, tmp.y, tmp.z, argb, u1, v0, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 0.0f, 1.0f);
		mat.transformPosition(tmp.set(cx - rx + ux, cy - ry + uy, cz));
		vc.addVertex(tmp.x, tmp.y, tmp.z, argb, u0, v0, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 0.0f, 1.0f);
	}

	private static boolean isSkippedMagRoundBone(String boneName, int skipMask) {
		if (skipMask == 0 || boneName == null) {
			return false;
		}
		if ((skipMask & 1) != 0 && "round_top_1".equals(boneName)) {
			return true;
		}
		if ((skipMask & 2) != 0 && "round_top_2".equals(boneName)) {
			return true;
		}
		if ((skipMask & SKIP_BONE_IRONS_REAR) != 0 && "irons_rear".equals(boneName)) {
			return true;
		}
		return (skipMask & SKIP_BONE_IRONS_FRONT) != 0 && "irons_front".equals(boneName);
	}

	private static float smoothstep(float t) {
		float c = Math.clamp(t, 0.0f, 1.0f);
		return c * c * (3.0f - 2.0f * c);
	}

	private static String resolveNpcWeaponId(int visualId) {
		return switch (visualId) {
			case com.sector0.client.protocol.Sector0Messages.NPC_WEAPON_VISUAL_AK12 -> WeaponAssetRegistry.ID_AK12_2023;
			case com.sector0.client.protocol.Sector0Messages.NPC_WEAPON_VISUAL_M4A1 -> WeaponAssetRegistry.ID_M4A1_BLOCK2;
			case com.sector0.client.protocol.Sector0Messages.NPC_WEAPON_VISUAL_AWM -> WeaponAssetRegistry.ID_AWM_338;
			case com.sector0.client.protocol.Sector0Messages.NPC_WEAPON_VISUAL_SVDS -> WeaponAssetRegistry.ID_SVDS;
			case com.sector0.client.protocol.Sector0Messages.NPC_WEAPON_VISUAL_GLOCK17 -> WeaponAssetRegistry.ID_GLOCK17;
			case com.sector0.client.protocol.Sector0Messages.NPC_WEAPON_VISUAL_DEAGLE -> WeaponAssetRegistry.ID_DEAGLE_50;
			default -> null;
		};
	}

	/**
	 * Renders real 3D Blockbench firearms (with default magazine & muzzle attachments) in the hands
	 * of armed living military NPCs, including directional shadow casting.
	 */
	public static void submitNpcWeaponAttachments(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Vec3 cam,
		ClientLevel level,
		boolean flirActive,
		List<com.sector0.client.vfx.RagdollNpcManager.NpcWeaponAttachment> attachments
	) {
		if (poseStack == null || collector == null || cam == null || attachments == null || attachments.isEmpty()) {
			return;
		}
		WeaponAssetRegistry reg = Sector0ClientMod.weaponAssetRegistry();
		WeaponCatalog catalog = reg.catalog();
		boolean collectShadows = com.sector0.client.render.Sector0ShadowRenderer.isCollecting();
		com.sector0.client.render.Sector0ShadowCollector shadowCol = collectShadows
			? com.sector0.client.render.Sector0ShadowRenderer.collector()
			: null;
		float maxShadowR = collectShadows ? (com.sector0.client.render.Sector0ShadowRenderer.collectRangeM() + 6.0f) : 0.0f;
		double maxShadowRSq = (double) maxShadowR * (double) maxShadowR;
		Matrix4f shadowMat = collectShadows ? new Matrix4f() : null;
		Matrix4f rotMat = new Matrix4f();

		for (var att : attachments) {
			String weaponId = resolveNpcWeaponId(att.weaponVisualId());
			if (weaponId == null) {
				continue;
			}
			WeaponModelAssets rifleAssets = reg.tryGetWeapon(weaponId).orElse(null);
			if (rifleAssets == null) {
				continue;
			}
			int light = flirActive
				? LightCoordsUtil.FULL_BRIGHT
				: (level != null ? Sector0WorldRenderer.sampleWorldLight(level, att.x(), att.y(), att.z()) : LightCoordsUtil.FULL_BRIGHT);
			int tint = flirActive ? 0xFFB8B8B8 : 0xFFFFFFFF;
			Map<String, Matrix4f> rawBaseBones = resolveRawGeoBones(rifleAssets.geo(), Map.of());
			float invU = weapon3pScale(weaponId) / rifleAssets.unitsPerMeter();
			Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);
			Vector3f gripLocalM = resolveAnchorLocalMeters(rifleAssets.geo(), rawBaseBones, mirrorScale, "hand_right_ik", 0.0f, -0.04f, 0.01f);
			Vector3f rotatedGrip = new Vector3f(gripLocalM);
			att.rotation().transform(rotatedGrip);

			double ox = att.x() - cam.x - rotatedGrip.x;
			double oy = att.y() - cam.y - rotatedGrip.y;
			double oz = att.z() - cam.z - rotatedGrip.z;

			if (collectShadows && shadowCol != null && (ox * ox + oy * oy + oz * oz) <= maxShadowRSq) {
				boolean pistol = WeaponAssetRegistry.ID_GLOCK17.equals(weaponId)
					|| WeaponAssetRegistry.ID_DEAGLE_50.equals(weaponId);
				shadowMat.translationRotate((float) ox, (float) oy, (float) oz, att.rotation());
				if (pistol) {
					shadowCol.emitBox(shadowMat, -0.025f, -0.05f, -0.22f, 0.025f, 0.06f, 0.06f, 0);
				} else {
					shadowCol.emitBox(shadowMat, -0.035f, -0.06f, -0.68f, 0.035f, 0.09f, 0.24f, 0);
				}
			}

			poseStack.pushPose();
			poseStack.translate(ox, oy, oz);
			poseStack.mulPose(rotMat.rotation(att.rotation()));
			submitGeoModelWithHeat(poseStack, collector, rifleAssets, rawBaseBones, mirrorScale, light, tint, 0, 0.0f, flirActive, false, null);

			WeaponSpecLoader.WeaponDef wdef = catalog != null ? catalog.weapon(weaponId).orElse(null) : null;
			if (wdef != null && wdef.defaultAttachments() != null) {
				for (AttachSlotKind slot : AttachSlotKind.ALL) {
					if (slot == AttachSlotKind.OPTIC || (slot == AttachSlotKind.MAG && isArtV3Rig(rifleAssets.geo()))) {
						continue;
					}
					String attId = wdef.defaultAttachments().get(slot);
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
					submitGeoModelWithHeat(poseStack, collector, attAssets, rawAttBones, attRootMeterMat, light, tint, 0, 0.0f, flirActive, false);
				}
			}
			poseStack.popPose();
		}
	}

	private static boolean isArtV3Rig(GeoModel geo) {
		return geo != null && geo.boneIndex("s0_art_v3") >= 0;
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
