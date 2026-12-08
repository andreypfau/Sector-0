package com.sector0.client.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.math.Axis;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.VehicleCollisionHelper;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.protocol.Sector0Messages.PeerMedicalVisualSync;
import com.sector0.client.protocol.Sector0Messages.PeerRadioVisual;
import com.sector0.client.protocol.Sector0Messages.PlayerWeaponVisualSync;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.weapon.WeaponAssetRegistry;
import com.sector0.client.weapon.WeaponClientState;
import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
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
		Minecraft mcLocal = Minecraft.getInstance();
		int localPlayerId = mcLocal != null && mcLocal.player != null ? mcLocal.player.getId() : Integer.MIN_VALUE;
		WeaponClientState weaponState = Sector0ClientMod.weaponClientState();
		PlayerStance stance = weaponState.getEffectiveStance(avatar.getId(), localPlayerId);
		boolean crawling = weaponState.isEntityCrawling(avatar.getId(), localPlayerId);
		if (stance == PlayerStance.PRONE) {
			// Override vanilla swim flailing with authentic horizontal tactical prone posture.
			state.swimAmount = 0.0f;
			state.isVisuallySwimming = false;
			state.isCrouching = false;
		} else if (stance == PlayerStance.CROUCHING) {
			state.isCrouching = true;
		}

		RadioClientState radioState = Sector0ClientMod.radioClientState();
		PeerRadioVisual peer = radioState.peerVisual(avatar.getId()).orElse(null);

		String rightId = EquipmentAssetRegistry.resolveHeldItemId(state.rightHandItemStack).orElse(null);
		String leftId = EquipmentAssetRegistry.resolveHeldItemId(state.leftHandItemStack).orElse(null);

		// Sector-0 firearms, magazines & ammo boxes: hide vanilla proxy item and apply tactical rifle grip pose.
		PlayerWeaponVisualSync weaponVis = avatar.getId() == localPlayerId
			? weaponState.getLocalWeaponVisual(localPlayerId).orElse(null)
			: weaponState.getRemoteWeaponVisual(avatar.getId()).orElse(null);
		boolean rightFirearm = WeaponAssetRegistry.isWeaponId(rightId);
		boolean leftFirearm = WeaponAssetRegistry.isWeaponId(leftId);
		boolean rightWeaponProp = WeaponAssetRegistry.isMagazineId(rightId) || WeaponAssetRegistry.isAmmoBoxId(rightId);
		boolean leftWeaponProp = WeaponAssetRegistry.isMagazineId(leftId) || WeaponAssetRegistry.isAmmoBoxId(leftId);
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
			return;
		}
		boolean rightMed = MedicalAssetRegistry.isMedicalOrProvision(rightId);
		boolean leftMed = MedicalAssetRegistry.isMedicalOrProvision(leftId);
		PeerMedicalVisualSync peerMed = Sector0ClientMod.worldState().peerMedicalVisual(avatar.getId()).orElse(null);
		boolean peerAnimActive = peerMed != null && peerMed.animKind() != MedicalClientState.ANIM_NONE;
		boolean peerBackpackMed = peerAnimActive && !rightMed && !leftMed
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
			if (!EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(rightId)
				&& !EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(leftId)
				&& !EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(rightId)
				&& !EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(leftId)) {
				return;
			}
		}
		boolean hasJammer = EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(rightId)
			|| EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(leftId)
			|| (peer != null && peer.jammerHeld());
		if (hasJammer) {
			// Clear vanilla proxy items (heavy_weighted_pressure_plate) and enforce two-handed carry pose.
			state.rightHandItemState.clear();
			state.leftHandItemState.clear();
			state.rightArmPose = HumanoidModel.ArmPose.CROSSBOW_HOLD;
			state.leftArmPose = HumanoidModel.ArmPose.CROSSBOW_HOLD;
			return;
		}

		boolean rightRadio = EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(rightId);
		boolean leftRadio = EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(leftId);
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
		Minecraft mc = Minecraft.getInstance();
		int localId = mc != null && mc.player != null ? mc.player.getId() : Integer.MIN_VALUE;
		boolean tx = avatar.getId() == localId
			? radioState.handheldTx()
			: (peer != null && peer.txActive());
		HumanoidModel.ArmPose radioPose = tx ? HumanoidModel.ArmPose.TOOT_HORN : HumanoidModel.ArmPose.ITEM;
		if (rightRadio) {
			state.rightHandItemState.clear();
			state.rightArmPose = radioPose;
		}
		if (leftRadio) {
			state.leftHandItemState.clear();
			state.leftArmPose = radioPose;
		}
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
		float proneT = (state.id == localId)
			? ws.physics().proneProgress01()
			: (ws.getEffectiveStance(state.id, localId) == PlayerStance.PRONE ? 1.0f : 0.0f);
		if (proneT <= 0.001f) {
			return;
		}
		// Lay body horizontally face-down onto elbows without vanilla swim flailing.
		poseStack.rotateDegrees(Axis.XP, -90.0f * proneT);
		poseStack.translate(0.0f, -1.0f * proneT, 0.30f * proneT);
		if (ws.isEntityCrawling(state.id, localId)) {
			float phase = (System.currentTimeMillis() & 0xFFFFFL) * 0.001f * 11.3f;
			poseStack.rotateDegrees(Axis.ZP, (float) Math.sin(phase) * 6.0f * proneT);
		}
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
