package com.sector0.client.mixin;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.input.OpticsState;
import com.sector0.client.input.Sector0Keybinds;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.uav.UavCameraState;
import com.sector0.client.weapon.WeaponClientState;
import com.sector0.client.weapon.WeaponSpecLoader.AttachSlotKind;
import net.minecraft.client.Minecraft;
import net.minecraft.client.MouseHandler;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(MouseHandler.class)
public abstract class MouseHandlerMixin {
	private static final double MAX_BORESIGHT_FRAME_YAW_DEG = 15.0;
	private static final double MAX_BORESIGHT_FRAME_PITCH_DEG = 10.0;

	@Shadow
	@Final
	private Minecraft minecraft;

	@Shadow
	private double accumulatedDX;

	@Shadow
	private double accumulatedDY;

	@Inject(
		method = "onScroll(JDD)V",
		at = @At(
			value = "INVOKE",
			target = "Lnet/minecraft/client/player/LocalPlayer;getInventory()Lnet/minecraft/world/entity/player/Inventory;"
		),
		cancellable = true
	)
	private void sector0$interceptSeatedScrollZoom(
		long window,
		double horizontal,
		double vertical,
		CallbackInfo ci
	) {
		UavCameraState uavCam = UavCameraState.shared();
		if (uavCam.shouldSuppressVanillaControls()) {
			double delta = vertical != 0.0 ? vertical : -horizontal;
			if (Double.isFinite(delta) && delta != 0.0) {
				uavCam.adjustZoom(delta > 0.0 ? 1 : -1);
			}
			ci.cancel();
			return;
		}
		if (Sector0ClientMod.worldState().localSeat().isEmpty()) {
			WeaponClientState ws = Sector0ClientMod.weaponClientState();
			// C-key attachment customization: mouse wheel cycles the modification on the looked-at slot
			// (blocking vanilla hotbar slot scrolling).
			if (ws.isHoldingFirearm() && ws.isCustomizeMode()) {
				double delta = vertical != 0.0 ? vertical : -horizontal;
				if (Double.isFinite(delta) && delta != 0.0) {
					ws.queueCustomizeScrollDelta(delta > 0.0 ? 1 : -1);
				}
				ci.cancel();
				return;
			}
			// ACOG TA31 backup 1x top irons toggle via mouse wheel in ADS on foot
			if (ws.isHoldingFirearm()
				&& !ws.isCustomizeMode()
				&& ws.adsProgress01() > 0.5f
				&& "optic_acog_ta31".equals(ws.equippedAttachment(AttachSlotKind.OPTIC))) {
				double delta = vertical != 0.0 ? vertical : -horizontal;
				if (Double.isFinite(delta) && delta != 0.0) {
					ws.toggleBackupIrons();
					Sector0ClientMod.audioEngine().playWeaponFoley(
						this.minecraft, Sector0AudioEngine.WEAPON_TACTICAL_SWITCH, 0.55f, 1.05f
					);
					ci.cancel();
				}
				return;
			}
			if (Sector0Keybinds.isGrenadeCooked()
				&& this.minecraft != null && this.minecraft.player != null
				&& (this.minecraft.gui == null || this.minecraft.gui.screen() == null)) {
				ci.cancel();
				return;
			}
			// Timed put_away hotbar scroll queue when holding a Sector-0 firearm on foot!
			if (ws.isHoldingFirearm() && !ws.isCustomizeMode() && !Sector0Keybinds.isGrenadePinActive()
				&& this.minecraft != null && this.minecraft.player != null
				&& (this.minecraft.gui == null || this.minecraft.gui.screen() == null)) {
				double delta = vertical != 0.0 ? vertical : -horizontal;
				if (Double.isFinite(delta) && delta != 0.0) {
					int curSlot = this.minecraft.player.getInventory().getSelectedSlot();
					int baseSlot = ws.pendingHotbarSlot() >= 0 ? ws.pendingHotbarSlot() : curSlot;
					int step = delta > 0.0 ? -1 : 1;
					int targetSlot = Math.floorMod(baseSlot + step, 9);
					if (ws.requestHotbarSwitch(curSlot, targetSlot, true, false)) {
						ci.cancel();
					}
				}
			}
			return;
		}
		double delta = vertical != 0.0 ? vertical : -horizontal;
		OpticsState optics = Sector0ClientMod.opticsState();
		if (optics.firstPersonOptics()) {
			Sector0Keybinds.accumulateScroll(delta);
		} else if (!optics.isFirstPersonCab() && Double.isFinite(delta) && delta != 0.0) {
			optics.adjustThirdPersonZoom(delta > 0.0 ? 1 : -1);
		}
		ci.cancel();
	}

	@Inject(method = "turnPlayer(D)V", at = @At("HEAD"), cancellable = true)
	private void sector0$scaleOpticsAimSensitivity(double movementTime, CallbackInfo ci) {
		UavCameraState uavCam = UavCameraState.shared();
		if (uavCam.shouldSuppressVanillaControls()) {
			if (this.minecraft != null && this.minecraft.options != null) {
				double sens = this.minecraft.options.sensitivity().get() * 0.6 + 0.2;
				double degPerPx = sens * sens * sens * 8.0 * 0.15;
				double dxDeg = this.accumulatedDX * degPerPx
					* (this.minecraft.options.invertMouseX().get() ? -1.0 : 1.0);
				double dyDeg = this.accumulatedDY * degPerPx
					* (this.minecraft.options.invertMouseY().get() ? -1.0 : 1.0);
				uavCam.consumeMouseDelta(dxDeg, dyDeg);
			}
			this.accumulatedDX = 0.0;
			this.accumulatedDY = 0.0;
			ci.cancel();
			return;
		}
		if (Sector0ClientMod.worldState().localSeat().isEmpty()) {
			// In C-key customization mode, looking around shifts the inspection gaze across the raised rifle's
			// 3D attachment points without spinning the player away from cover.
			WeaponClientState ws = Sector0ClientMod.weaponClientState();
			if (ws.isHoldingFirearm() && ws.isCustomizeMode()) {
				if (this.minecraft != null && this.minecraft.options != null) {
					double sens = this.minecraft.options.sensitivity().get() * 0.6 + 0.2;
					double degPerPx = sens * sens * sens * 8.0 * 0.15;
					double dxDeg = this.accumulatedDX * degPerPx
						* (this.minecraft.options.invertMouseX().get() ? -1.0 : 1.0);
					double dyDeg = this.accumulatedDY * degPerPx
						* (this.minecraft.options.invertMouseY().get() ? -1.0 : 1.0);
					ws.addCustomizeLookDelta((float) dxDeg, (float) dyDeg);
				}
				this.accumulatedDX = 0.0;
				this.accumulatedDY = 0.0;
				ci.cancel();
			} else if (ws.isHoldingFirearm() && ws.adsProgress01() > 0.001f) {
				String opticId = ws.equippedAttachment(AttachSlotKind.OPTIC);
				float fovMult = Sector0ClientMod.weaponAssetRegistry().catalog().adsFovMult(opticId, ws.isBackupIronsActive());
				float baseFov = (this.minecraft != null && this.minecraft.options != null && this.minecraft.options.fov() != null)
					? this.minecraft.options.fov().get().floatValue()
					: 70.0f;
				double adsSensScale = OpticsState.weaponAdsSensitivityMultiplier(ws.adsProgress01(), fovMult, baseFov);
				this.accumulatedDX *= adsSensScale;
				this.accumulatedDY *= adsSensScale;
			}
			return;
		}
		OpticsState optics = Sector0ClientMod.opticsState();
		if (!optics.firstPersonOptics()) {
			return;
		}
		OpticDef optic = Sector0ClientMod.inputController().currentOptic().orElse(null);
		float zoom = optics.fovDivisor(optic);
		double sensScale = OpticsState.scopeSensitivityMultiplier(zoom);
		this.accumulatedDX *= sensScale;
		this.accumulatedDY *= sensScale;
		if (optics.isBoresightCoupledOptic() && this.minecraft != null && this.minecraft.options != null) {
			// Cap single-frame turn angle below the lead clamp so rapid mouse flicks can never wrap past +/-180 deg.
			double sens = this.minecraft.options.sensitivity().get() * 0.6 + 0.2;
			double degPerPx = sens * sens * sens * 8.0 * 0.15;
			if (degPerPx > 1e-6) {
				double maxDx = MAX_BORESIGHT_FRAME_YAW_DEG / degPerPx;
				double maxDy = MAX_BORESIGHT_FRAME_PITCH_DEG / degPerPx;
				this.accumulatedDX = Math.clamp(this.accumulatedDX, -maxDx, maxDx);
				this.accumulatedDY = Math.clamp(this.accumulatedDY, -maxDy, maxDy);
			}
		}
	}
}
