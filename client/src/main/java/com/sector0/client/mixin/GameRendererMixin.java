package com.sector0.client.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.renderpearl.api.textures.GpuTextureView;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.OpticsState;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.medical.ui.BlisterPackScreen;
import com.sector0.client.medical.ui.MedicalInspectionScreen;
import com.sector0.client.medical.ui.SyringeDoseScreen;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.qa.QaBridgeServer;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.render.MedicalShaderBridge;
import com.sector0.client.render.Sector0ShadowRenderer;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.uav.UavCameraState;
import com.sector0.client.uav.UavSignalShaderBridge;
import com.sector0.client.vfx.ConcussionController;
import com.sector0.client.vfx.OpticPostEffectController;
import com.sector0.client.weapon.WeaponShaderBridge;
import com.sector0.client.weapon.WeaponWorldRenderer;
import com.sector0.client.weapon.ui.MagPackingScreen;
import java.util.List;
import net.minecraft.client.DeltaTracker;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.FirstPersonHandsAndItemsRenderer;
import net.minecraft.client.renderer.GameRenderer;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.state.level.FirstPersonHandsAndItemsRenderState;
import net.minecraft.client.renderer.state.level.PlayerRenderState;
import net.minecraft.resources.Identifier;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.Redirect;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(GameRenderer.class)
public abstract class GameRendererMixin {
	@Shadow
	@Final
	private Minecraft minecraft;

	@Shadow
	@Final
	private List<Identifier> requestedPostEffects;

	@Inject(method = "update(Lnet/minecraft/client/DeltaTracker;)V", at = @At("HEAD"))
	private void sector0$latchFrameTimestamp(DeltaTracker deltaTracker, CallbackInfo ci) {
		long frameNs = Sector0WorldRenderer.updateFrameTimeNs();
		WeaponWorldRenderer.stepWeaponAnimationGraphUnconditional(this.minecraft);
		EquipmentWorldRenderer.stepMedicalAndProvisionAnimationsUnconditional(this.minecraft);
		Sector0ClientMod.gearClientState().stepRenderFrame(frameNs, Sector0ClientMod.worldState(), this.minecraft);
		Sector0ClientMod.parkourController().stepRenderFrame(frameNs);
	}

	@Inject(method = "preparePostEffects(Ljava/util/List;)V", at = @At("HEAD"))
	private void sector0$ensureShadowAtlasRegistered(List<Identifier> requested, CallbackInfo ci) {
		if (this.minecraft != null && this.minecraft.getTextureManager() != null) {
			Sector0ShadowRenderer.ensureRegistered(this.minecraft.getTextureManager());
		}
	}

	@Inject(method = "update(Lnet/minecraft/client/DeltaTracker;)V", at = @At("TAIL"))
	private void sector0$applyOpticsPostEffect(DeltaTracker deltaTracker, CallbackInfo ci) {
		if (this.minecraft.level == null) {
			return;
		}
		boolean strategicActive = ArtilleryStrategicCamera.shared().isActive();
		boolean seated = Sector0ClientMod.worldState().localSeat().isPresent();
		boolean seatFlirActive = false;
		boolean seatNvgActive = false;
		if (!strategicActive && seated) {
			OpticsState optics = Sector0ClientMod.opticsState();
			OpticDef activeOptic = Sector0ClientMod.inputController().currentOptic().orElse(null);
			if (optics.isFlirActive() && OpticPostEffectController.flirProfile(activeOptic).flirAvailable()) {
				seatFlirActive = true;
			} else if (optics.isNvgActive()) {
				seatNvgActive = true;
			}
		}
		boolean uavCamActive = UavCameraState.shared().isActive();
		boolean uavFlirActive = uavCamActive && UavCameraState.shared().isFlirActive();
		boolean infantryNvgActive = !strategicActive
			&& !seated
			&& !uavCamActive
			&& Sector0ClientMod.weaponClientState().isInfantryNvgActive();
		boolean concussionActive = !strategicActive && !uavCamActive && ConcussionController.shared().hasAnyPostEffect();

		List<Identifier> effects = UavSignalShaderBridge.resolveLivePostEffects(
			this.minecraft,
			strategicActive,
			seated,
			seatFlirActive,
			seatNvgActive,
			infantryNvgActive,
			uavCamActive,
			uavFlirActive,
			concussionActive
		);
		for (Identifier id : effects) {
			if (!this.requestedPostEffects.contains(id)) {
				this.requestedPostEffects.add(id);
			}
		}
		// Chain standalone s0_weapon_fx unconditionally (even at ShaderTier.OFF & after nvg.json!)
		// whenever glare / suppression / heat shimmer / scope vignette / NVG spot is active (> 0.002).
		// Yields to Iris which draws the equivalent 2D HUD glare + starburst fallback.
		if (!strategicActive && !uavCamActive) {
			Identifier weaponFx = WeaponShaderBridge.resolveActivePostEffect(this.minecraft, false);
			if (weaponFx != null && !this.requestedPostEffects.contains(weaponFx)) {
				this.requestedPostEffects.add(weaponFx);
			}
		}
		// Chain standalone s0_medical_fx post-effect after cinema, concussion & weapon_fx only when injured/medicated,
		// while ensuring anti-cheat uav_signal still runs strictly last whenever a live UAV feed is active.
		if (!strategicActive) {
			var detMed = Sector0ClientMod.worldState().localDetailedMedical().orElse(null);
			Identifier medFx = MedicalShaderBridge.resolveActivePostEffect(
				this.minecraft, detMed, seatFlirActive || seatNvgActive || infantryNvgActive || uavFlirActive
			);
			if (medFx != null && !this.requestedPostEffects.contains(medFx)) {
				this.requestedPostEffects.add(medFx);
			}
		}
		if (!strategicActive && uavCamActive && effects.contains(UavSignalShaderBridge.UAV_SIGNAL_POST_EFFECT_ID)) {
			this.requestedPostEffects.remove(UavSignalShaderBridge.UAV_SIGNAL_POST_EFFECT_ID);
			this.requestedPostEffects.add(UavSignalShaderBridge.UAV_SIGNAL_POST_EFFECT_ID);
		}
	}

	@Inject(
		method = "renderItemInHand(Lnet/minecraft/client/renderer/state/level/CameraRenderState;Lnet/minecraft/client/renderer/state/level/PlayerRenderState;Lcom/mojang/renderpearl/api/textures/GpuTextureView;)V",
		at = @At("HEAD"),
		cancellable = true
	)
	private void sector0$hideHandWhileSeated(
		CameraRenderState cameraState,
		PlayerRenderState playerState,
		GpuTextureView depthTexture,
		CallbackInfo ci
	) {
		var curScreen = this.minecraft != null ? this.minecraft.gui.screen() : null;
		boolean medScreenOpen = curScreen instanceof MedicalInspectionScreen
			|| curScreen instanceof BlisterPackScreen
			|| curScreen instanceof SyringeDoseScreen
			|| curScreen instanceof MagPackingScreen;
		if (EquipmentWorldRenderer.shouldHideFirstPersonHands() || medScreenOpen) {
			ci.cancel();
		}
	}

	@Inject(
		method = "bobView(Lnet/minecraft/client/renderer/state/level/CameraRenderState;Lcom/mojang/blaze3d/vertex/PoseStack;)V",
		at = @At("HEAD"),
		cancellable = true
	)
	private void sector0$suppressVanillaBobOnFoot(
		CameraRenderState cameraState,
		PoseStack poseStack,
		CallbackInfo ci
	) {
		// Replace choppy vanilla Minecraft view bob with Sector-0 smooth tactical camera stride/landing/roll
		// for ALL on-foot play (both armed and unarmed).
		if (Sector0ClientMod.worldState().localSeat().isEmpty()
			&& !UavCameraState.shared().isActive()
			&& !ArtilleryStrategicCamera.shared().isActive()) {
			ci.cancel();
		}
	}

	@Redirect(
		method = "renderItemInHand(Lnet/minecraft/client/renderer/state/level/CameraRenderState;Lnet/minecraft/client/renderer/state/level/PlayerRenderState;Lcom/mojang/renderpearl/api/textures/GpuTextureView;)V",
		at = @At(
			value = "INVOKE",
			target = "Lnet/minecraft/client/renderer/FirstPersonHandsAndItemsRenderer;submitHandsWithItems(FLcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;Lnet/minecraft/client/renderer/state/level/PlayerRenderState;Lnet/minecraft/client/renderer/state/level/FirstPersonHandsAndItemsRenderState;)V"
		)
	)
	private void sector0$submitEquipmentFirstPerson(
		FirstPersonHandsAndItemsRenderer renderer,
		float partialTicks,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		PlayerRenderState playerState,
		FirstPersonHandsAndItemsRenderState fph
	) {
		EquipmentWorldRenderer.submitFirstPersonHands(renderer, partialTicks, poseStack, collector, playerState, fph);
	}

	@Inject(method = "render()V", at = @At("TAIL"))
	private void sector0$qaEndOfFrame(CallbackInfo ci) {
		if (QaBridgeServer.isActive()) {
			QaBridgeServer.onFrameRendered(this.minecraft);
		}
	}
}
