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
import com.sector0.client.render.Sector0ShaderBridge;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.vfx.ConcussionController;
import com.sector0.client.vfx.OpticPostEffectController;
import com.sector0.client.weapon.WeaponShaderBridge;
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
	private static final Identifier FLIR_POST_EFFECT =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "flir");
	private static final Identifier NVG_POST_EFFECT =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "nvg");

	@Shadow
	@Final
	private Minecraft minecraft;

	@Shadow
	@Final
	private List<Identifier> requestedPostEffects;

	@Inject(method = "update(Lnet/minecraft/client/DeltaTracker;)V", at = @At("HEAD"))
	private void sector0$latchFrameTimestamp(DeltaTracker deltaTracker, CallbackInfo ci) {
		Sector0WorldRenderer.updateFrameTimeNs();
	}

	@Inject(method = "update(Lnet/minecraft/client/DeltaTracker;)V", at = @At("TAIL"))
	private void sector0$applyOpticsPostEffect(DeltaTracker deltaTracker, CallbackInfo ci) {
		boolean flirActive = false;
		boolean nvgActive = false;
		boolean strategicActive = ArtilleryStrategicCamera.shared().isActive();
		if (!strategicActive && Sector0ClientMod.worldState().localSeat().isPresent()) {
			OpticsState optics = Sector0ClientMod.opticsState();
			OpticDef activeOptic = Sector0ClientMod.inputController().currentOptic().orElse(null);
			if (optics.isFlirActive() && OpticPostEffectController.flirProfile(activeOptic).flirAvailable()) {
				flirActive = true;
				if (!this.requestedPostEffects.contains(FLIR_POST_EFFECT)) {
					this.requestedPostEffects.add(FLIR_POST_EFFECT);
				}
			} else if (optics.isNvgActive()) {
				nvgActive = true;
				if (!this.requestedPostEffects.contains(NVG_POST_EFFECT)) {
					this.requestedPostEffects.add(NVG_POST_EFFECT);
				}
			}
		} else if (!strategicActive
			&& Sector0ClientMod.worldState().localSeat().isEmpty()
			&& Sector0ClientMod.weaponClientState().isInfantryNvgActive()) {
			// Dismounted infantry NVG toggle (K): chains nvg.json -> weapon_fx.json!
			nvgActive = true;
			if (!this.requestedPostEffects.contains(NVG_POST_EFFECT)) {
				this.requestedPostEffects.add(NVG_POST_EFFECT);
			}
		}
		if (this.minecraft.level != null) {
			Identifier cinema = Sector0ShaderBridge.resolveActivePostEffect(this.minecraft, flirActive, nvgActive);
			if (cinema != null && !this.requestedPostEffects.contains(cinema)) {
				this.requestedPostEffects.add(cinema);
			}
			// Chain standalone concussion/glare post-effect only while active (zero extra FBO when idle).
			if (!strategicActive && ConcussionController.shared().hasAnyPostEffect()) {
				Identifier conc = Sector0ShaderBridge.resolveConcussionFallbackPostEffect(this.minecraft, flirActive, nvgActive);
				if (conc != null && !this.requestedPostEffects.contains(conc)) {
					this.requestedPostEffects.add(conc);
				}
			}
			// Chain standalone s0_weapon_fx unconditionally (even at ShaderTier.OFF & after nvg.json!)
			// whenever glare / suppression / heat shimmer / scope vignette / NVG spot is active (> 0.002).
			// Yields to Iris which draws the equivalent 2D HUD glare + starburst fallback.
			if (!strategicActive) {
				Identifier weaponFx = WeaponShaderBridge.resolveActivePostEffect(this.minecraft, false);
				if (weaponFx != null && !this.requestedPostEffects.contains(weaponFx)) {
					this.requestedPostEffects.add(weaponFx);
				}
			}
			// Chain standalone s0_medical_fx post-effect after cinema, concussion & weapon_fx only when injured/medicated.
			if (!strategicActive) {
				var detMed = Sector0ClientMod.worldState().localDetailedMedical().orElse(null);
				Identifier medFx = MedicalShaderBridge.resolveActivePostEffect(this.minecraft, detMed, flirActive || nvgActive);
				if (medFx != null && !this.requestedPostEffects.contains(medFx)) {
					this.requestedPostEffects.add(medFx);
				}
			}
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
			|| curScreen instanceof SyringeDoseScreen;
		if (Sector0ClientMod.worldState().localSeat().isPresent()
			|| Sector0ClientMod.isTacticalRadioScreenOpen()
			|| medScreenOpen) {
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
