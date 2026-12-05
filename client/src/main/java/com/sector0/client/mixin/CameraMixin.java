package com.sector0.client.mixin;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.OpticsState;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.world.entity.Entity;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Camera.class)
public abstract class CameraMixin {
	private static final float DOWNED_EYE_HEIGHT_M = 0.55f;
	private static final float THIRD_PERSON_ORBIT_DIST_M = 8.5f;

	@Shadow
	private Entity entity;

	@Shadow
	@Final
	private Minecraft minecraft;

	@Shadow
	private float eyeHeight;

	@Shadow
	private float eyeHeightOld;

	@Shadow
	private boolean detached;

	@Shadow
	protected abstract void setPosition(double x, double y, double z);

	@Shadow
	protected abstract void move(float x, float y, float z);

	@Shadow
	protected abstract float getMaxZoom(float maxZoom);

	@Inject(method = "tick()V", at = @At("TAIL"))
	private void sector0$applyDownedCrawlEyeHeight(CallbackInfo ci) {
		if (minecraft == null || entity == null || entity != minecraft.player) {
			return;
		}
		ClientWorldState worldState = Sector0ClientMod.worldState();
		if (worldState.localSeat().isPresent()) {
			return;
		}
		var medOpt = worldState.localMedical(entity.getId());
		if (medOpt.isPresent() && medOpt.get().lifeState() == LifeStateKind.DOWNED) {
			this.eyeHeight = this.eyeHeightOld + (DOWNED_EYE_HEIGHT_M - this.eyeHeightOld) * 0.5f;
		}
	}

	@Inject(method = "alignWithEntity(F)V", at = @At("TAIL"))
	private void sector0$applyVehicleCamera(float partialTick, CallbackInfo ci) {
		if (minecraft == null || entity == null || entity != minecraft.player) {
			return;
		}
		ClientWorldState worldState = Sector0ClientMod.worldState();
		SeatBinding seat = worldState.localSeat().orElse(null);
		if (seat == null) {
			return;
		}
		VehicleClientEntity vehicle = worldState.vehicle(seat.vehicleId()).orElse(null);
		if (vehicle == null || vehicle.isKnockedOut()) {
			return;
		}
		final VehicleAssets va;
		try {
			va = Sector0ClientMod.assetRegistry().get(vehicle.specId());
		} catch (RuntimeException ex) {
			return;
		}

		InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePose(
			vehicle, va, System.currentTimeMillis()
		);
		OpticsState optics = Sector0ClientMod.opticsState();
		if (optics.firstPersonOptics()) {
			SeatDef seatDef = va.spec().findSeat(seat.seatId()).orElse(null);
			OpticDef optic = seatDef == null || seatDef.opticId() == null
				? null
				: va.spec().findOptic(seatDef.opticId()).orElse(null);
			double[] pos;
			if (optic != null) {
				pos = interp.toWorldPoint(optic.parentBone(), optic.pos(), 2.2f);
			} else if (seatDef != null) {
				pos = interp.toWorldPoint(seatDef.parentBone(), seatDef.eyePos(), 2.2f);
			} else {
				pos = interp.toWorldPoint(null, null, 2.2f);
			}
			this.setPosition(pos[0], pos[1], pos[2]);
			this.detached = false;
		} else {
			double[] pivot = interp.toWorldPoint(
				va.spec().turret().yawBone(),
				new float[] {0.0f, 44.0f, -3.0f},
				2.75f
			);
			this.setPosition(pivot[0], pivot[1], pivot[2]);
			this.detached = true;
			this.move(-this.getMaxZoom(THIRD_PERSON_ORBIT_DIST_M), 0.0f, 0.0f);
		}
	}

	@Inject(method = "calculateFov(F)F", at = @At("RETURN"), cancellable = true)
	private void sector0$applyOpticsZoom(float partialTick, CallbackInfoReturnable<Float> cir) {
		if (minecraft == null || entity == null || entity != minecraft.player) {
			return;
		}
		if (Sector0ClientMod.worldState().localSeat().isEmpty()) {
			return;
		}
		OpticsState optics = Sector0ClientMod.opticsState();
		if (!optics.firstPersonOptics()) {
			return;
		}
		OpticDef optic = Sector0ClientMod.inputController().currentOptic().orElse(null);
		float divisor = optics.fovDivisor(optic);
		if (divisor > 1.0f) {
			cir.setReturnValue(Math.clamp(cir.getReturnValueF() / divisor, 1.0f, 170.0f));
		}
	}
}
