package com.sector0.client.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.math.Axis;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.VehicleCollisionHelper;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.protocol.Sector0Messages.PeerMedicalVisualSync;
import com.sector0.client.protocol.Sector0Messages.PeerRadioVisual;
import com.sector0.client.protocol.Sector0Messages.PeerUavVisualEntry;
import com.sector0.client.protocol.Sector0Messages.PlayerWeaponVisualSync;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.render.ArticulatedPlayerRenderer;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.weapon.WeaponAssetRegistry;
import com.sector0.client.weapon.WeaponClientState;
import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
import com.sector0.client.weapon.WeaponWorldRenderer;
import com.sector0.client.weapon.WeaponWorldRenderer.ProneAnimParams;
import net.minecraft.util.Mth;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.model.HumanoidModel;
import net.minecraft.client.model.player.PlayerModel;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.EntityRendererProvider;
import net.minecraft.client.renderer.entity.RenderLayerParent;
import net.minecraft.client.renderer.entity.layers.RenderLayer;
import net.minecraft.client.renderer.entity.player.AvatarRenderer;
import net.minecraft.client.renderer.entity.state.AvatarRenderState;
import net.minecraft.world.entity.Avatar;
import net.minecraft.world.entity.HumanoidArm;
import net.minecraft.world.phys.Vec3;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(AvatarRenderer.class)
public abstract class AvatarRendererMixin {
	@SuppressWarnings({"unchecked", "rawtypes"})
	@Inject(
		method = "<init>(Lnet/minecraft/client/renderer/entity/EntityRendererProvider$Context;Z)V",
		at = @At("TAIL")
	)
	private void sector0$addEquipmentRenderLayer(EntityRendererProvider.Context context, boolean slim, CallbackInfo ci) {
		AvatarRenderer<?> self = (AvatarRenderer<?>) (Object) this;
		if (context != null) {
			ArticulatedPlayerRenderer.setEquipmentAssets(context.getEquipmentAssets());
		}
		if (self.getModel() instanceof PlayerModel pm) {
			ArticulatedPlayerRenderer.setCachedPlayerModel(slim, pm);
		}
		((LivingEntityRendererAccessor) self).sector0$addLayer(new Sector0EquipmentLayer((RenderLayerParent<AvatarRenderState, PlayerModel>) self));
	}

	@Inject(
		method = "extractRenderState(Lnet/minecraft/world/entity/Avatar;Lnet/minecraft/client/renderer/entity/state/AvatarRenderState;F)V",
		at = @At("TAIL")
	)
	private void sector0$applyEquipmentArmPosesAndHideProxies(
		Avatar avatar,
		AvatarRenderState state,
		float partialTick,
		CallbackInfo ci
	) {
		if (avatar == null || state == null) {
			return;
		}
		ArticulatedPlayerRenderer.setEntityClimbing(avatar.getId(), avatar.onClimbable());
		Minecraft mcLocal = Minecraft.getInstance();
		int localPlayerId = mcLocal != null && mcLocal.player != null ? mcLocal.player.getId() : Integer.MIN_VALUE;
		WeaponClientState weaponState = Sector0ClientMod.weaponClientState();
		PlayerStance stance = weaponState.getEffectiveStance(avatar.getId(), localPlayerId);
		boolean crawling = weaponState.isEntityCrawling(avatar.getId(), localPlayerId);
		boolean downed = sector0$isEntityDowned(avatar.getId(), localPlayerId);
		if (stance == PlayerStance.PRONE || downed) {
			// Override vanilla swim flailing with authentic horizontal prone / collapsed downed posture.
			state.swimAmount = 0.0f;
			state.isVisuallySwimming = false;
			state.isCrouching = false;
		} else if (stance == PlayerStance.CROUCHING) {
			state.isCrouching = true;
		}

		RadioClientState radioState = Sector0ClientMod.radioClientState();
		PeerRadioVisual peer = radioState.peerVisual(avatar.getId()).orElse(null);
		PeerUavVisualEntry peerUav = Sector0ClientMod.worldState().peerUavVisual(avatar.getId()).orElse(null);

		String headId = EquipmentAssetRegistry.resolveHeldItemId(state.headEquipment).orElse(null);
		if (EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(headId)) {
			// Clear vanilla proxy item (carved_pumpkin) so only the 3D fpv_goggles layer renders.
			state.headItem.clear();
		}

		String rawRightId = EquipmentAssetRegistry.resolveHeldItemId(state.rightHandItemStack).orElse(null);
		String rawLeftId = EquipmentAssetRegistry.resolveHeldItemId(state.leftHandItemStack).orElse(null);
		String rightId = EquipmentAssetRegistry.isSector0ItemId(rawRightId) ? rawRightId : null;
		String leftId = EquipmentAssetRegistry.isSector0ItemId(rawLeftId) ? rawLeftId : null;
		boolean rightMed = MedicalAssetRegistry.isMedicalOrProvision(rawRightId);
		boolean leftMed = MedicalAssetRegistry.isMedicalOrProvision(rawLeftId);

		if (rightId == null && leftId == null) {
			if (peerUav != null && EquipmentAssetRegistry.isSector0ItemId(peerUav.heldItemId())) {
				if (state.mainArm == HumanoidArm.RIGHT) {
					rightId = peerUav.heldItemId();
				} else {
					leftId = peerUav.heldItemId();
				}
			} else if (peer != null && peer.radioHeld()) {
				if (state.mainArm == HumanoidArm.RIGHT) {
					rightId = EquipmentAssetRegistry.ID_TACTICAL_RADIO;
				} else {
					leftId = EquipmentAssetRegistry.ID_TACTICAL_RADIO;
				}
			}
		}

		// Sector-0 firearms, magazines & ammo boxes: hide vanilla proxy item and apply tactical rifle grip pose.
		PlayerWeaponVisualSync weaponVis = avatar.getId() == localPlayerId
			? weaponState.getLocalWeaponVisual(localPlayerId).orElse(null)
			: weaponState.getRemoteWeaponVisual(avatar.getId()).orElse(null);
		boolean rightFirearm = WeaponAssetRegistry.isWeaponId(rawRightId);
		boolean leftFirearm = WeaponAssetRegistry.isWeaponId(rawLeftId);
		boolean rightWeaponProp = WeaponAssetRegistry.isMagazineId(rawRightId) || WeaponAssetRegistry.isAmmoBoxId(rawRightId);
		boolean leftWeaponProp = WeaponAssetRegistry.isMagazineId(rawLeftId) || WeaponAssetRegistry.isAmmoBoxId(rawLeftId);
		if (rightFirearm || leftFirearm || (weaponVis != null && WeaponAssetRegistry.isWeaponId(weaponVis.weaponId()))) {
			boolean ads3p = weaponVis != null && weaponVis.ads01Q() > 110;
			HumanoidModel.ArmPose riflePose = (ads3p && !crawling)
				? HumanoidModel.ArmPose.BOW_AND_ARROW
				: HumanoidModel.ArmPose.CROSSBOW_HOLD;
			if (rightFirearm || !leftFirearm) {
				state.rightHandItemState.clear();
				state.rightArmPose = riflePose;
				state.leftArmPose = HumanoidModel.ArmPose.CROSSBOW_HOLD;
			} else {
				state.leftHandItemState.clear();
				state.leftArmPose = riflePose;
				state.rightArmPose = HumanoidModel.ArmPose.CROSSBOW_HOLD;
			}
			return;
		}
		if (rightWeaponProp || leftWeaponProp) {
			if (rightWeaponProp) {
				state.rightHandItemState.clear();
				state.rightArmPose = HumanoidModel.ArmPose.ITEM;
			}
			if (leftWeaponProp) {
				state.leftHandItemState.clear();
				state.leftArmPose = HumanoidModel.ArmPose.ITEM;
			}
			if (!rightMed && !leftMed && rightId == null && leftId == null) {
				return;
			}
		}
		PeerMedicalVisualSync peerMed = Sector0ClientMod.worldState().peerMedicalVisual(avatar.getId()).orElse(null);
		boolean peerAnimActive = peerMed != null && peerMed.animKind() != MedicalClientState.ANIM_NONE;
		boolean peerBackpackMed = peerAnimActive && !rightMed && !leftMed
			&& rightId == null && leftId == null
			&& MedicalAssetRegistry.isMedicalOrProvision(peerMed.heldItemId());
		if (rightMed || leftMed || peerAnimActive) {
			int anim = peerMed != null ? peerMed.animKind() : MedicalClientState.ANIM_NONE;
			HumanoidModel.ArmPose medPose = switch (anim) {
				case MedicalClientState.ANIM_SELF_EAT_DRINK, MedicalClientState.ANIM_SELF_PILLS -> HumanoidModel.ArmPose.TOOT_HORN;
				case MedicalClientState.ANIM_SELF_BANDAGE, MedicalClientState.ANIM_SELF_SURGERY,
					MedicalClientState.ANIM_SELF_INJECT, MedicalClientState.ANIM_TREAT_ALLY_KNEEL -> HumanoidModel.ArmPose.CROSSBOW_HOLD;
				default -> HumanoidModel.ArmPose.ITEM;
			};
			if (rightMed || (peerBackpackMed && state.mainArm == HumanoidArm.RIGHT)) {
				state.rightHandItemState.clear();
				state.rightArmPose = medPose;
			}
			if (leftMed || (peerBackpackMed && state.mainArm == HumanoidArm.LEFT)) {
				state.leftHandItemState.clear();
				state.leftArmPose = medPose;
			}
			if (anim == MedicalClientState.ANIM_TREAT_ALLY_KNEEL || anim == MedicalClientState.ANIM_VOMIT_BEND) {
				state.isCrouching = true;
			}
		}

		String twoHandedId = EquipmentWorldRenderer.resolveDominantTwoHandedItem(
			rightId, leftId, state.mainArm == HumanoidArm.RIGHT
		);
		if (twoHandedId != null || (peer != null && peer.jammerHeld())) {
			// Clear vanilla proxy items and enforce two-handed carry pose for any 2H Sector-0 item.
			state.rightHandItemState.clear();
			state.leftHandItemState.clear();
			state.rightArmPose = HumanoidModel.ArmPose.CROSSBOW_HOLD;
			state.leftArmPose = HumanoidModel.ArmPose.CROSSBOW_HOLD;
			return;
		}

		if (rightId == null && leftId == null) {
			return;
		}

		Minecraft mc = Minecraft.getInstance();
		int localId = mc != null && mc.player != null ? mc.player.getId() : Integer.MIN_VALUE;
		boolean isLocal = avatar.getId() == localId;
		boolean tx = isLocal ? radioState.handheldTx() : (peer != null && peer.txActive());

		if (rightId != null) {
			state.rightHandItemState.clear();
			state.rightArmPose = sector0$resolveSingleHandArmPose(rightId, avatar.getId(), isLocal, tx, peerUav);
		}
		if (leftId != null) {
			state.leftHandItemState.clear();
			state.leftArmPose = sector0$resolveSingleHandArmPose(leftId, avatar.getId(), isLocal, tx, peerUav);
		}
		if (leftId == null && !leftMed && !leftWeaponProp && rightId != null && state.rightArmPose == HumanoidModel.ArmPose.CROSSBOW_HOLD) {
			state.leftArmPose = HumanoidModel.ArmPose.CROSSBOW_HOLD;
		} else if (rightId == null && !rightMed && !rightWeaponProp && leftId != null && state.leftArmPose == HumanoidModel.ArmPose.CROSSBOW_HOLD) {
			state.rightArmPose = HumanoidModel.ArmPose.CROSSBOW_HOLD;
		}
	}

	@Unique
	private static HumanoidModel.ArmPose sector0$resolveSingleHandArmPose(
		String itemId,
		int entityId,
		boolean isLocal,
		boolean radioTx,
		PeerUavVisualEntry peerUav
	) {
		if (EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(itemId)) {
			return radioTx ? HumanoidModel.ArmPose.TOOT_HORN : HumanoidModel.ArmPose.ITEM;
		}
		if (EquipmentAssetRegistry.isGrenadeItemId(itemId)) {
			EquipmentWorldRenderer.GrenadeHandPose gPose = EquipmentWorldRenderer.resolveEntityGrenadeHandPose(
				entityId, isLocal, peerUav, System.currentTimeMillis()
			);
			if (gPose.spoonPopped()) {
				return HumanoidModel.ArmPose.THROW_TRIDENT;
			}
			if (gPose.pinPulled()) {
				return HumanoidModel.ArmPose.CROSSBOW_HOLD;
			}
		}
		return HumanoidModel.ArmPose.ITEM;
	}

	@Inject(
		method = "shouldShowName(Lnet/minecraft/world/entity/Avatar;D)Z",
		at = @At("RETURN"),
		cancellable = true
	)
	private void sector0$hideNameTagBehindVehicleArmor(
		Avatar avatar,
		double distanceToCameraSq,
		CallbackInfoReturnable<Boolean> cir
	) {
		if (!cir.getReturnValueZ()) {
			return;
		}
		ClientWorldState worldState = Sector0ClientMod.worldState();
		if (worldState.vehicles().isEmpty()) {
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.gameRenderer == null) {
			return;
		}
		Camera cam = mc.gameRenderer.mainCamera();
		if (cam == null || !cam.isInitialized()) {
			return;
		}
		Vec3 camPos = cam.position();
		if (VehicleCollisionHelper.isSegmentOccludedByVehicle(
			camPos.x, camPos.y, camPos.z,
			avatar.getX(), avatar.getY() + avatar.getBbHeight() + 0.15, avatar.getZ(),
			worldState, Sector0ClientMod.assetRegistry(), Sector0WorldRenderer.frameTimeNs()
		)) {
			cir.setReturnValue(false);
		}
	}

	@Inject(
		method = "setupRotations(Lnet/minecraft/client/renderer/entity/state/AvatarRenderState;Lcom/mojang/blaze3d/vertex/PoseStack;FF)V",
		at = @At("TAIL")
	)
	private void sector0$applyProneHorizontalPose(
		AvatarRenderState state,
		PoseStack poseStack,
		float bodyRot,
		float scale,
		CallbackInfo ci
	) {
		if (state == null || poseStack == null) {
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		int localId = mc != null && mc.player != null ? mc.player.getId() : Integer.MIN_VALUE;
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		boolean localRolling = state.id == localId && ws.physics().isRolling();
		ProneAnimParams p = WeaponWorldRenderer.resolveProneAnimParams(state);
		if (p.proneT() > 0.001f) {
			// Lay body horizontally face-down onto elbows without vanilla swim flailing.
			poseStack.rotateDegrees(Axis.XP, -90.0f * p.proneT());
			poseStack.translate(0.0f, -1.0f * p.proneT(), 0.24f * p.proneT());
			if (localRolling) {
				poseStack.rotateDegrees(Axis.YP, ws.physics().rollBodyAngleDeg());
			} else if (p.crawlAmp() > 0.001f) {
				float rollDeg = p.downed() ? 2.2f : (p.holdingWeapon() ? 2.4f : 3.2f);
				poseStack.rotateDegrees(Axis.ZP, Mth.sin(p.crawlPhase()) * rollDeg * p.crawlAmp() * p.proneT());
			}
		} else if (localRolling) {
			float u = ws.physics().rollProgress01();
			float arch = Mth.sin(u * Mth.PI);
			poseStack.translate(0.0f, 0.55f * arch, 0.0f);
			poseStack.rotateDegrees(Axis.XP, -360.0f * u * u * (3.0f - 2.0f * u));
			poseStack.translate(0.0f, -0.55f * arch, 0.0f);
		}
	}

	@Unique
	private static boolean sector0$isEntityDowned(int entityId, int localId) {
		var ws = Sector0ClientMod.worldState();
		if (entityId == localId) {
			if (ws.localDetailedMedical().map(d -> d.lifeState() == com.sector0.client.protocol.Sector0Messages.LifeStateKind.DOWNED).orElse(false)) {
				return true;
			}
		}
		return ws.localMedical(entityId)
			.map(m -> m.lifeState() == com.sector0.client.protocol.Sector0Messages.LifeStateKind.DOWNED)
			.orElse(false);
	}

	@Unique
	private static final class Sector0EquipmentLayer extends RenderLayer<AvatarRenderState, PlayerModel> {
		Sector0EquipmentLayer(RenderLayerParent<AvatarRenderState, PlayerModel> parent) {
			super(parent);
		}

		@Override
		public void submit(
			PoseStack poseStack,
			SubmitNodeCollector collector,
			int packedLight,
			AvatarRenderState state,
			float yRot,
			float xRot
		) {
			EquipmentWorldRenderer.submitThirdPersonPlayerEquipment(
				this.getParentModel(),
				poseStack,
				collector,
				packedLight,
				state,
				Sector0ClientMod.radioClientState(),
				System.currentTimeMillis()
			);
		}
	}
}
