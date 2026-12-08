package com.sector0.client.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.VehicleCollisionHelper;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.protocol.Sector0Messages.PeerMedicalVisualSync;
import com.sector0.client.protocol.Sector0Messages.PeerRadioVisual;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.state.ClientWorldState;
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
		RadioClientState radioState = Sector0ClientMod.radioClientState();
		PeerRadioVisual peer = radioState.peerVisual(avatar.getId()).orElse(null);

		String rightId = EquipmentAssetRegistry.resolveHeldItemId(state.rightHandItemStack).orElse(null);
		String leftId = EquipmentAssetRegistry.resolveHeldItemId(state.leftHandItemStack).orElse(null);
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
