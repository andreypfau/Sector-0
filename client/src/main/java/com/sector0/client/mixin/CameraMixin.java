package com.sector0.client.mixin;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.CameraShakeController.ShakeOffset;
import com.sector0.client.input.OpticsState;
import com.sector0.client.input.VehicleCollisionHelper;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.core.BlockPos;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.level.Level;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Camera.class)
public abstract class CameraMixin {
	private static final float DOWNED_EYE_HEIGHT_M = 0.55f;
	private static final float PIVOT_DAMPING_HZ = 16.0f;
	private static final float MIN_CLEAR_ORBIT_ZOOM_M = 4.6f;
	private static final float BORESIGHT_CLAMP_DEG = 4.0f;
	private static final float CAMERA_OBB_MARGIN_M = 0.28f;

	@Shadow
	private Entity entity;

	@Shadow
	private Level level;

	@Shadow
	@Final
	private Minecraft minecraft;

	@Shadow
	private Vec3 position;

	@Shadow
	private float eyeHeight;

	@Shadow
	private float eyeHeightOld;

	@Shadow
	private boolean detached;

	@Shadow
	@Final
	private Quaternionf rotation;

	@Shadow
	@Final
	private Vector3f up;

	@Shadow
	@Final
	private Vector3f left;

	@Shadow
	protected abstract void setPosition(double x, double y, double z);

	@Shadow
	protected abstract void setRotation(float yRot, float xRot);

	@Shadow
	protected abstract void move(float x, float y, float z);

	@Shadow
	protected abstract float getMaxZoom(float maxZoom);

	@Unique
	private long sector0$lastFrameNs;

	@Unique
	private boolean sector0$hasSmoothPivot;

	@Unique
	private double sector0$smoothPivotX;

	@Unique
	private double sector0$smoothPivotY;

	@Unique
	private double sector0$smoothPivotZ;

	@Unique
	private int sector0$lastVehicleId = Integer.MIN_VALUE;

	@Unique
	private String sector0$lastSeatId = "";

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
			sector0$hasSmoothPivot = false;
			sector0$lastVehicleId = Integer.MIN_VALUE;
			sector0$lastSeatId = "";
			return;
		}
		VehicleClientEntity vehicle = worldState.vehicle(seat.vehicleId()).orElse(null);
		if (vehicle == null || vehicle.isKnockedOut()) {
			sector0$hasSmoothPivot = false;
			return;
		}
		final VehicleAssets va;
		try {
			va = Sector0ClientMod.assetRegistry().get(vehicle.specId());
		} catch (RuntimeException ex) {
			return;
		}

		long frameNs = Sector0WorldRenderer.frameTimeNs();
		float dtS = sector0$lastFrameNs == 0L
			? 0.0f
			: Math.clamp((float) ((frameNs - sector0$lastFrameNs) * 1e-9), 0.0f, 0.1f);
		sector0$lastFrameNs = frameNs;

		boolean seatChanged = seat.vehicleId() != sector0$lastVehicleId || !seat.seatId().equals(sector0$lastSeatId);
		sector0$lastVehicleId = seat.vehicleId();
		sector0$lastSeatId = seat.seatId();

		InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePoseNs(vehicle, va, frameNs);
		OpticsState optics = Sector0ClientMod.opticsState();
		SeatDef seatDef = va.spec().findSeat(seat.seatId()).orElse(null);
		OpticDef optic = seatDef == null || seatDef.opticId() == null
			? null
			: va.spec().findOptic(seatDef.opticId()).orElse(null);
		optics.setActiveSeatContext(seat.vehicleId(), optic != null ? optic.id() : "");

		float viewYaw = this.entity.getViewYRot(partialTick);
		float viewPitch = this.entity.getViewXRot(partialTick);
		ShakeOffset shake = Sector0ClientMod.cameraShake().sample(dtS);

		if (optics.firstPersonOptics()) {
			sector0$hasSmoothPivot = false;
			double[] pos;
			if (optic != null) {
				pos = interp.toWorldPoint(optic.parentBone(), optic.pos(), 2.2f);
			} else if (seatDef != null) {
				pos = interp.toWorldPoint(seatDef.parentBone(), seatDef.eyePos(), 2.2f);
			} else {
				pos = interp.toWorldPoint(null, null, 2.2f);
			}

			float camYaw = viewYaw;
			float camPitch = Math.clamp(viewPitch, -89.0f, 89.0f);
			if (optic != null && ("gunner_primary".equals(optic.id()) || "rcws_crows_sight".equals(optic.id()))) {
				// Lock 1st-person gun sight to stabilized weapon boresight (+/-4 deg lead) so whipping the mouse never clips inside turret cheeks.
				float[] boreDir = interp.toWorldDirection(optic.parentBone(), new float[] {0.0f, 0.0f, -1.0f});
				float boreYaw = (float) Math.toDegrees(Math.atan2(-boreDir[0], boreDir[2]));
				float borePitch = (float) Math.toDegrees(-Math.asin(Math.clamp(boreDir[1], -1.0f, 1.0f)));
				float dYaw = Math.clamp(InterpolationMath.wrapDegrees(viewYaw - boreYaw), -BORESIGHT_CLAMP_DEG, BORESIGHT_CLAMP_DEG);
				float dPitch = Math.clamp(viewPitch - borePitch, -BORESIGHT_CLAMP_DEG, BORESIGHT_CLAMP_DEG);
				camYaw = boreYaw + dYaw;
				camPitch = Math.clamp(borePitch + dPitch, -89.0f, 89.0f);
			} else if (optic != null && "commander_citv".equals(optic.id())) {
				// Commander CITV is an independent 360-deg roof sight: -15 deg depression (+15 xRot) to +60 deg elevation (-60 xRot).
				camPitch = Math.clamp(viewPitch, -60.0f, 15.0f);
			}

			sector0$applyRotationWithRoll(camYaw + shake.yawDeg(), Math.clamp(camPitch + shake.pitchDeg(), -89.5f, 89.5f), shake.rollDeg());
			this.setPosition(pos[0], pos[1], pos[2]);
			this.detached = false;
			return;
		}

		// 3rd-person orbit: raised pivot cleanly above turret/RCWS with smooth ~16 Hz exponential damping.
		double[] targetPivot = interp.toWorldPoint(
			va.spec().turret().yawBone(),
			new float[] {0.0f, 56.0f, -3.0f},
			3.5f
		);
		if (!sector0$hasSmoothPivot || seatChanged) {
			sector0$smoothPivotX = targetPivot[0];
			sector0$smoothPivotY = targetPivot[1];
			sector0$smoothPivotZ = targetPivot[2];
			sector0$hasSmoothPivot = true;
		} else {
			double jdx = targetPivot[0] - sector0$smoothPivotX;
			double jdy = targetPivot[1] - sector0$smoothPivotY;
			double jdz = targetPivot[2] - sector0$smoothPivotZ;
			if (jdx * jdx + jdy * jdy + jdz * jdz > 16.0) {
				sector0$smoothPivotX = targetPivot[0];
				sector0$smoothPivotY = targetPivot[1];
				sector0$smoothPivotZ = targetPivot[2];
			} else {
				float alpha = InterpolationMath.expSmoothingAlpha(PIVOT_DAMPING_HZ, dtS);
				sector0$smoothPivotX += jdx * alpha;
				sector0$smoothPivotY += jdy * alpha;
				sector0$smoothPivotZ += jdz * alpha;
			}
		}

		sector0$applyRotationWithRoll(
			viewYaw + shake.yawDeg(),
			Math.clamp(viewPitch + shake.pitchDeg(), -89.0f, 89.0f),
			shake.rollDeg()
		);
		this.setPosition(sector0$smoothPivotX, sector0$smoothPivotY, sector0$smoothPivotZ);
		this.detached = true;

		float desiredDist = optics.thirdPersonOrbitDistM();
		float maxZoom = this.getMaxZoom(desiredDist);
		this.move(-maxZoom, 0.0f, 0.0f);

		boolean turretDetached = vehicle.isTurretDetached();
		boolean insideVehicle = VehicleCollisionHelper.isPointInsideVehicle(
			this.position.x, this.position.y, this.position.z,
			interp, va.spec(), turretDetached, CAMERA_OBB_MARGIN_M
		);
		if (maxZoom < MIN_CLEAR_ORBIT_ZOOM_M || insideVehicle) {
			// Lift camera cleanly above turret roof when walls or steep upward pitch pull the boom too close.
			double closeness = Math.clamp((MIN_CLEAR_ORBIT_ZOOM_M - Math.min(maxZoom, MIN_CLEAR_ORBIT_ZOOM_M)) / MIN_CLEAR_ORBIT_ZOOM_M, 0.0, 1.0);
			double desiredLift = 0.8 + closeness * 1.0;
			double safeLift = sector0$clampVerticalLift(sector0$smoothPivotX, sector0$smoothPivotY, sector0$smoothPivotZ, desiredLift);
			this.setPosition(sector0$smoothPivotX, sector0$smoothPivotY + safeLift, sector0$smoothPivotZ);
			float liftedZoom = this.getMaxZoom(desiredDist);
			this.move(-liftedZoom, 0.0f, 0.0f);

			if (VehicleCollisionHelper.isPointInsideVehicle(
				this.position.x, this.position.y, this.position.z,
				interp, va.spec(), turretDetached, CAMERA_OBB_MARGIN_M
			)) {
				double[] pushed = VehicleCollisionHelper.pushPointOutsideVehicle(
					this.position.x, this.position.y, this.position.z,
					interp, va.spec(), turretDetached, CAMERA_OBB_MARGIN_M + 0.04f
				);
				if (!sector0$isPointSolidBlock(pushed[0], pushed[1], pushed[2])) {
					this.setPosition(pushed[0], pushed[1], pushed[2]);
				}
			}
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

	@Unique
	private void sector0$applyRotationWithRoll(float yawDeg, float pitchDeg, float rollDeg) {
		this.setRotation(yawDeg, pitchDeg);
		if (Math.abs(rollDeg) > 1e-4f) {
			this.rotation.rotateZ((float) Math.toRadians(rollDeg));
			this.up.set(0.0f, 1.0f, 0.0f).rotate(this.rotation);
			this.left.set(-1.0f, 0.0f, 0.0f).rotate(this.rotation);
		}
	}

	@Unique
	private double sector0$clampVerticalLift(double px, double py, double pz, double desiredLift) {
		if (this.level == null || desiredLift <= 0.0) {
			return desiredLift;
		}
		Vec3 start = new Vec3(px, py, pz);
		Vec3 end = new Vec3(px, py + desiredLift + 0.25, pz);
		BlockHitResult hit = this.level.clip(
			new ClipContext(start, end, ClipContext.Block.VISUAL, ClipContext.Fluid.NONE, this.entity)
		);
		if (hit.getType() != HitResult.Type.MISS) {
			return Math.max(0.0, hit.getLocation().y - py - 0.25);
		}
		return desiredLift;
	}

	@Unique
	private boolean sector0$isPointSolidBlock(double x, double y, double z) {
		if (this.level == null) {
			return false;
		}
		BlockPos bp = BlockPos.containing(x, y, z);
		return !this.level.getBlockState(bp).getCollisionShape(this.level, bp).isEmpty();
	}
}
