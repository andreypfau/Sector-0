package com.sector0.client.mixin;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.CameraShakeController.ShakeOffset;
import com.sector0.client.input.OpticsState;
import com.sector0.client.input.OpticsState.FirstPersonOpticRole;
import com.sector0.client.input.VehicleCollisionHelper;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.medical.MedicalPoseAnimator.ProvisionLoopController;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.render.MedicalShaderBridge;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import com.sector0.client.uav.UavCameraState;
import com.sector0.client.uav.UavCameraState.CameraPose;
import com.sector0.client.vfx.ConcussionController;
import com.sector0.client.vfx.HumanoidRagdollSolver;
import com.sector0.client.vfx.HumanoidRagdollSolver.HeadCameraSample;
import com.sector0.client.vfx.HumanoidRagdollSolver.LimpCameraOffset;
import com.sector0.client.weapon.WeaponClientState;
import com.sector0.client.weapon.WeaponProceduralPhysics;
import com.sector0.client.weapon.WeaponSpecLoader.AttachSlotKind;
import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.core.BlockPos;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.level.Level;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;
import net.minecraft.world.phys.shapes.VoxelShape;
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
	private static final float DOWNED_EYE_HEIGHT_M = 0.38f;
	private static final float PIVOT_DAMPING_HZ = 16.0f;
	private static final float MIN_CLEAR_ORBIT_ZOOM_M = 4.6f;
	private static final float CAMERA_OBB_MARGIN_M = 0.28f;
	private static final double CAMERA_POST_CLEAR_BOX_M = 0.22;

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
	private Vector3f forwards;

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

	@Unique
	private boolean sector0$wasInBoresightOptic;

	@Unique
	private boolean sector0$wasInFirstPersonCab;

	@Unique
	private float sector0$lastCabHullYawDeg;

	@Unique
	private int sector0$lastVomitSeq;

	@Unique
	private float sector0$vomitElapsedS = HumanoidRagdollSolver.VOMIT_DURATION_S;

	@Unique
	private float sector0$smoothParkourPitch;

	@Unique
	private float sector0$smoothParkourRoll;

	@Unique
	private float sector0$smoothGearGlancePitch;

	@Unique
	private float sector0$smoothLimpDy;

	@Unique
	private float sector0$smoothLimpPitch;

	@Unique
	private float sector0$smoothLimpRoll;

	@Unique
	private float sector0$smoothDownedRoll;

	@Unique
	private float sector0$smoothPainPitch;

	@Unique
	private float sector0$smoothPainRoll;

	@Unique
	private float sector0$prevPainForWince;

	@Unique
	private float sector0$painWinceImpulse;

	@Unique
	private float sector0$smoothProvisionPitch;

	@Inject(method = "tick()V", at = @At("TAIL"))
	private void sector0$applyDownedCrawlEyeHeight(CallbackInfo ci) {
		if (minecraft == null || entity == null || entity != minecraft.player) {
			return;
		}
		ClientWorldState worldState = Sector0ClientMod.worldState();
		if (worldState.localSeat().isPresent() || UavCameraState.shared().isActive()) {
			return;
		}
		boolean downed = worldState.localDetailedMedical()
			.map(d -> d.lifeState() == LifeStateKind.DOWNED)
			.orElse(false)
			|| worldState.localMedical(entity.getId())
				.map(m -> m.lifeState() == LifeStateKind.DOWNED)
				.orElse(false);
		if (downed) {
			this.eyeHeight = this.eyeHeightOld + (DOWNED_EYE_HEIGHT_M - this.eyeHeightOld) * 0.60f;
			return;
		}
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		WeaponProceduralPhysics wPhys = ws.physics();
		if (ws.getLocalStance() != PlayerStance.STANDING || wPhys.stanceTransitionProgress01() < 0.999f) {
			float targetEye = wPhys.currentEyeHeightM();
			this.eyeHeight = this.eyeHeightOld + (targetEye - this.eyeHeightOld) * 0.65f;
		}
	}

	@Inject(method = "alignWithEntity(F)V", at = @At("TAIL"))
	private void sector0$applyVehicleCamera(float partialTick, CallbackInfo ci) {
		if (minecraft == null || entity == null || entity != minecraft.player) {
			return;
		}
		long frameNs = Sector0WorldRenderer.frameTimeNs();
		float dtS = (sector0$lastFrameNs == 0L || minecraft.isPaused())
			? 0.0f
			: Math.clamp((float) ((frameNs - sector0$lastFrameNs) * 1e-9), 0.0f, 0.1f);
		sector0$lastFrameNs = frameNs;

		ClientWorldState worldState = Sector0ClientMod.worldState();
		float concussionOnFoot = ConcussionController.shared().intensity();
		UavCameraState uavCam = UavCameraState.shared();
		uavCam.reconcile(worldState, concussionOnFoot);

		if (uavCam.isActive()) {
			if (minecraft.options != null && minecraft.gui.screen() == null && !minecraft.isPaused()) {
				uavCam.setLiveKeyInputs(
					minecraft.options.keyUp.isDown(),
					minecraft.options.keyDown.isDown(),
					minecraft.options.keyLeft.isDown(),
					minecraft.options.keyRight.isDown(),
					minecraft.options.keyJump.isDown(),
					minecraft.options.keyShift.isDown()
				);
			} else {
				uavCam.setLiveKeyInputs(false, false, false, false, false, false);
			}
			CameraPose uavPose = uavCam.computeCameraPose(
				worldState,
				Sector0ClientMod.uavAssetRegistry(),
				frameNs,
				dtS,
				Sector0ClientMod.cameraShake()
			).orElse(null);
			if (uavPose != null) {
				ArtilleryStrategicCamera stratCam = ArtilleryStrategicCamera.shared();
				if (!Sector0ClientMod.isUavMissionScreenOpen()) {
					stratCam.deactivate();
					stratCam.clearSavedPlan();
				}
				sector0$hasSmoothPivot = false;
				sector0$wasInBoresightOptic = false;
				sector0$wasInFirstPersonCab = false;
				sector0$smoothProvisionPitch = 0.0f;
				sector0$smoothParkourRoll = 0.0f;
				sector0$smoothParkourPitch = 0.0f;
				sector0$smoothGearGlancePitch = 0.0f;
				Sector0ClientMod.opticsState().setGunnerLeadDeg(0.0f, 0.0f);
				ShakeOffset blastOverlay = Sector0ClientMod.cameraShake().sampleOperatorBlastOverlay(dtS);
				float uavPitch = blastOverlay.isZero()
					? uavPose.pitchDeg()
					: Math.clamp(uavPose.pitchDeg() + blastOverlay.pitchDeg(), -89.95f, 90.0f);
				this.sector0$applyRotationWithRoll(
					uavPose.yawDeg() + blastOverlay.yawDeg(),
					uavPitch,
					uavPose.rollDeg() + blastOverlay.rollDeg()
				);
				this.setPosition(uavPose.x(), uavPose.y(), uavPose.z());
				this.detached = true;
				return;
			}
		}

		MedicalDetailedState det = worldState.localDetailedMedical().orElse(null);
		float aimSwayMult = det != null
			? det.weaponMods().aimSwayMult()
			: worldState.localMedical(entity.getId()).map(MedicalState::aimSwayMult).orElse(1.0f);
		SeatBinding seat = worldState.localSeat().orElse(null);
		if (seat == null) {
			ArtilleryStrategicCamera stratCam = ArtilleryStrategicCamera.shared();
			boolean keepStrategic = Sector0ClientMod.isUavMissionScreenOpen();
			if (!keepStrategic) {
				stratCam.deactivate();
				stratCam.clearSavedPlan();
			}
			sector0$hasSmoothPivot = false;
			sector0$lastVehicleId = Integer.MIN_VALUE;
			sector0$lastSeatId = "";
			sector0$wasInBoresightOptic = false;
			sector0$wasInFirstPersonCab = false;
			Sector0ClientMod.opticsState().setGunnerLeadDeg(0.0f, 0.0f);
			if (keepStrategic && stratCam.isActive()) {
				stratCam.stepSmoothing(dtS);
				int renderDist = this.minecraft.options != null
					? this.minecraft.options.getEffectiveRenderDistance()
					: 12;
				double maxSectionTopY = this.level != null
					? ArtilleryStrategicCamera.maxSectionTopBlockY(this.level.getMaxSectionY())
					: 320.0;
				ArtilleryStrategicCamera.CameraPose stratPose = stratCam.computeCameraPose(
					this.entity.getX(), this.entity.getZ(),
					this.entity.getX(), this.entity.getZ(),
					renderDist,
					maxSectionTopY
				);
				this.setRotation(stratPose.yawDeg(), stratPose.pitchDeg());
				this.setPosition(stratPose.x(), stratPose.y(), stratPose.z());
				this.detached = true;
				return;
			}
			ShakeOffset onFootShake = Sector0ClientMod.cameraShake().sampleWithSway(dtS, concussionOnFoot, aimSwayMult);
			if (det != null) {
				if (det.vomitEventSeq() != sector0$lastVomitSeq) {
					sector0$lastVomitSeq = det.vomitEventSeq();
					sector0$vomitElapsedS = 0.0f;
				} else if (sector0$vomitElapsedS < HumanoidRagdollSolver.VOMIT_DURATION_S) {
					sector0$vomitElapsedS += dtS;
				}
			}
			boolean localDeadNow = (det != null && det.lifeState() == LifeStateKind.DEAD)
				|| worldState.isEntityDead(entity.getId());
			if (!localDeadNow) {
				Sector0ClientMod.humanoidRagdollSolver().detachCorpseCameraOwner(entity.getId());
			}
			HeadCameraSample ragdollHead = Sector0ClientMod.humanoidRagdollSolver()
				.sampleHeadCamera(entity.getId(), partialTick, localDeadNow)
				.orElse(null);
			if (ragdollHead != null) {
				sector0$smoothParkourRoll = 0.0f;
				sector0$smoothParkourPitch = 0.0f;
				sector0$smoothGearGlancePitch = 0.0f;
				this.setPosition(ragdollHead.x(), ragdollHead.y(), ragdollHead.z());
				sector0$applyRotationWithRoll(
					ragdollHead.yawDeg() + onFootShake.yawDeg(),
					Math.clamp(ragdollHead.pitchDeg() + onFootShake.pitchDeg(), -89.5f, 89.5f),
					Math.clamp(ragdollHead.rollDeg() + onFootShake.rollDeg(), -HumanoidRagdollSolver.MAX_HEAD_CAMERA_ROLL_DEG, HumanoidRagdollSolver.MAX_HEAD_CAMERA_ROLL_DEG)
				);
				this.detached = false;
				return;
			}
			boolean downedNow = (det != null && det.lifeState() == LifeStateKind.DOWNED)
				|| worldState.localMedical(entity.getId()).map(m -> m.lifeState() == LifeStateKind.DOWNED).orElse(false);
			LimpCameraOffset rawLimp = LimpCameraOffset.ZERO;
			if (!downedNow && det != null && det.limpMode() > 0 && entity instanceof LivingEntity living) {
				boolean pkSuppressed = det.painkillerStrength() >= 0.70f || det.adrenalineS() > 0.0f;
				float walkSpeed = Math.clamp(living.walkAnimation.speed(partialTick), 0.0f, 1.0f);
				if (walkSpeed > 0.02f) {
					float cycles = living.walkAnimation.position(partialTick) / (float) (Math.PI * 2.0);
					LimpCameraOffset r = HumanoidRagdollSolver.computeLimpCameraOffset(det.limpMode(), cycles, pkSuppressed);
					rawLimp = new LimpCameraOffset(r.eyeDyM() * walkSpeed, r.pitchDeg() * walkSpeed, r.rollDeg() * walkSpeed);
				}
			}
			float limpAlpha = dtS > 0.0f ? (1.0f - (float) Math.exp(-dtS / 0.065f)) : 1.0f;
			sector0$smoothLimpDy += (rawLimp.eyeDyM() - sector0$smoothLimpDy) * limpAlpha;
			sector0$smoothLimpPitch += (rawLimp.pitchDeg() - sector0$smoothLimpPitch) * limpAlpha;
			sector0$smoothLimpRoll += (rawLimp.rollDeg() - sector0$smoothLimpRoll) * limpAlpha;
			LimpCameraOffset limp = new LimpCameraOffset(sector0$smoothLimpDy, sector0$smoothLimpPitch, sector0$smoothLimpRoll);

			float targetDownedRoll = downedNow ? -9.5f : 0.0f;
			float downedAlpha = dtS > 0.0f ? (1.0f - (float) Math.exp(-dtS / 0.14f)) : 1.0f;
			sector0$smoothDownedRoll += (targetDownedRoll - sector0$smoothDownedRoll) * downedAlpha;

			// Smooth, organic painful breathing heave + brief physical wince on fresh injury (zero harsh jitter!)
			float effPain = (det != null && Float.isFinite(det.effectivePain01()))
				? Math.clamp(det.effectivePain01(), 0.0f, 1.0f)
				: 0.0f;
			if (!downedNow && effPain >= 0.18f && (effPain - sector0$prevPainForWince) >= 0.12f) {
				sector0$painWinceImpulse = Math.max(sector0$painWinceImpulse, Math.min(2.6f, effPain * 3.0f));
			}
			sector0$prevPainForWince = effPain;
			if (dtS > 0.0f && sector0$painWinceImpulse > 1e-4f) {
				sector0$painWinceImpulse *= (float) Math.exp(-dtS / 0.35f);
			} else if (effPain < 0.05f) {
				sector0$painWinceImpulse = 0.0f;
			}
			float pTime = (float) ((frameNs & 0x3FFF_FFFF_FFFFL) * 1e-9);
			float painTargetPitch = 0.0f;
			float painTargetRoll = 0.0f;
			if (!downedNow && effPain >= 0.20f) {
				painTargetPitch = (float) Math.sin(pTime * 2.45f) * 0.48f * effPain + sector0$painWinceImpulse;
				painTargetRoll = (float) Math.cos(pTime * 1.70f) * 0.85f * effPain + sector0$painWinceImpulse * 0.55f;
			}
			float painAlpha = dtS > 0.0f ? (1.0f - (float) Math.exp(-dtS / 0.12f)) : 1.0f;
			sector0$smoothPainPitch += (painTargetPitch - sector0$smoothPainPitch) * painAlpha;
			sector0$smoothPainRoll += (painTargetRoll - sector0$smoothPainRoll) * painAlpha;

			float vomitPitch = HumanoidRagdollSolver.computeVomitPitchDeg(sector0$vomitElapsedS);
			WeaponClientState ws = Sector0ClientMod.weaponClientState();
			WeaponProceduralPhysics wPhys = ws.physics();
			// Step on-foot locomotion & combat-roll kinematics at full render frame rate EVEN WHEN UNARMED!
			if (this.entity instanceof LocalPlayer lp && !minecraft.isPaused()) {
				float ergo = ws.isHoldingFirearm()
					? Sector0ClientMod.weaponAssetRegistry().catalog()
						.effectiveStats(ws.heldWeaponId(), ws.equippedAttachments(), ws.tacticalMode()).ergo()
					: 64.0f;
				Vec3 dm = lp.getDeltaMovement();
				float vx = (float) dm.x * 20.0f;
				float vy = (float) dm.y * 20.0f;
				float vz = (float) dm.z * 20.0f;
				float yawRad = (float) Math.toRadians(lp.getYRot());
				float fwdX = -(float) Math.sin(yawRad);
				float fwdZ = (float) Math.cos(yawRad);
				float rightX = -(float) Math.cos(yawRad);
				float rightZ = -(float) Math.sin(yawRad);
				ws.stepRenderFrame(
					frameNs,
					lp.getYRot(),
					lp.getXRot(),
					ergo,
					vx * rightX + vz * rightZ,
					vx * fwdX + vz * fwdZ,
					vy,
					lp.onGround()
				);
			}
			float recoilPitchDelta = wPhys.consumePendingApplyPitchDeltaDeg();
			float recoilYawDelta = wPhys.consumePendingApplyYawDeltaDeg();
			if (Math.abs(recoilPitchDelta) > 1e-4f || Math.abs(recoilYawDelta) > 1e-4f) {
				float oldXRot = this.entity.getXRot();
				float nextXRot = WeaponProceduralPhysics.clampMinecraftXRotDeg(
					oldXRot - recoilPitchDelta, downedNow ? PlayerStance.PRONE : ws.getLocalStance()
				);
				this.entity.setXRot(nextXRot);
				this.entity.xRotO = nextXRot;
				this.entity.setYRot(this.entity.getYRot() + recoilYawDelta);
				this.entity.yRotO += recoilYawDelta;
				// Prevent camera recoil from feeding back into first-person weapon mouse-look lag.
				ws.compensateCameraRecoilLookDelta(recoilYawDelta, nextXRot - oldXRot);
			}
			// Enforce prone camera pitch clamp [-30 deg down .. +55 deg up] -> MC xRot [-55 .. +30]
			if (ws.getLocalStance() == PlayerStance.PRONE || downedNow) {
				float clampedX = WeaponProceduralPhysics.clampMinecraftXRotDeg(this.entity.getXRot(), PlayerStance.PRONE);
				if (Math.abs(this.entity.getXRot() - clampedX) > 1e-3f) {
					this.entity.setXRot(clampedX);
					this.entity.xRotO = clampedX;
				}
			}
			float diveNodPitch = wPhys.diveNodPitchDeg();
			float adsSwayPitch = ws.isHoldingFirearm() && ws.adsProgress01() > 0.25f
				? -wPhys.breathSwayYDeg() * ws.adsProgress01()
				: 0.0f;
			float adsSwayYaw = ws.isHoldingFirearm() && ws.adsProgress01() > 0.25f
				? wPhys.breathSwayXDeg() * ws.adsProgress01()
				: 0.0f;
			boolean firstPersonCam = !this.detached
				&& (minecraft.options == null || minecraft.options.getCameraType().isFirstPerson());
			// Smooth stride bob, strafe tilt, landing dip, calm crawl sway, CapsLock combat roll & exponentially-smoothed WeaponAnimationGraph camera bone!
			float animCamOffX = (firstPersonCam && !downedNow) ? ws.cameraBoneOffsetXM() : 0.0f;
			float animCamOffY = (firstPersonCam && !downedNow) ? ws.cameraBoneOffsetYM() : 0.0f;
			float animCamOffZ = (firstPersonCam && !downedNow) ? ws.cameraBoneOffsetZM() : 0.0f;
			float animCamPitch = (firstPersonCam && !downedNow) ? ws.cameraBonePitchDeg() : 0.0f;
			float animCamYaw = (firstPersonCam && !downedNow) ? ws.cameraBoneYawDeg() : 0.0f;
			float animCamRoll = (firstPersonCam && !downedNow) ? ws.cameraBoneRollDeg() : 0.0f;
			float flinchPitch = (firstPersonCam && !downedNow) ? ws.flinchPitchDeg() : 0.0f;
			float flinchYaw = (firstPersonCam && !downedNow) ? ws.flinchYawDeg() : 0.0f;
			float flinchRoll = (firstPersonCam && !downedNow) ? ws.flinchRollDeg() : 0.0f;
			float onFootBobX = (firstPersonCam && !downedNow) ? (wPhys.cameraBobOffsetXM() + animCamOffX) : 0.0f;
			float onFootBobY = (firstPersonCam && !downedNow) ? (wPhys.cameraBobOffsetYM() + wPhys.rollCameraEyeDyM() + animCamOffY) : 0.0f;
			var parkourCam = Sector0ClientMod.parkourController();
			if (parkourCam.isActive()) {
				if (!minecraft.isPaused()) {
					parkourCam.stepRenderFrame(frameNs);
				}
				if (firstPersonCam && !downedNow) {
					// Lock 1P camera directly onto the 144 Hz analytical parkour trajectory (zero 55 ms drift vs hand IK!)
					double[] pkPos = parkourCam.evaluatePositionAt(parkourCam.progress01());
					double interpEyeH = this.eyeHeightOld + (this.eyeHeight - this.eyeHeightOld) * (double) partialTick;
					this.setPosition(pkPos[0], pkPos[1] + interpEyeH, pkPos[2]);
				}
			}
			float rawParkourRoll = (firstPersonCam && !downedNow) ? parkourCam.cameraRollOffsetDeg() : 0.0f;
			float rawParkourPitch = (firstPersonCam && !downedNow) ? parkourCam.cameraPitchOffsetDeg() : 0.0f;
			float rawGearGlancePitch = 0.0f;
			if (firstPersonCam && !downedNow && this.entity instanceof LocalPlayer lpGear) {
				var gearSync = Sector0ClientMod.worldState().localPlayerGear().orElse(null);
				rawGearGlancePitch = Sector0ClientMod.gearClientState().computeFirstPersonGearGlancePitchDeg(
					lpGear.getId(), gearSync
				);
			}
			float camOffsetAlpha = dtS > 0.0f ? (1.0f - (float) Math.exp(-dtS * 16.0f)) : 0.0f;
			sector0$smoothParkourRoll += (rawParkourRoll - sector0$smoothParkourRoll) * camOffsetAlpha;
			sector0$smoothParkourPitch += (rawParkourPitch - sector0$smoothParkourPitch) * camOffsetAlpha;
			sector0$smoothGearGlancePitch += (rawGearGlancePitch - sector0$smoothGearGlancePitch) * camOffsetAlpha;
			float parkourRoll = sector0$smoothParkourRoll;
			float parkourPitch = sector0$smoothParkourPitch;
			float gearGlancePitch = sector0$smoothGearGlancePitch;
			float rollFlipPitch = (firstPersonCam && !downedNow) ? wPhys.rollCameraPitchDeg() : 0.0f;
			float onFootBobRoll = (firstPersonCam && !downedNow)
				? (wPhys.cameraBobRollDeg() + wPhys.rollCameraRollDeg() + animCamRoll + flinchRoll
					+ wPhys.cameraShockRollDeg() + wPhys.physioCameraRollDeg() + parkourRoll)
				: 0.0f;
			float onFootJumpLandPitch = (firstPersonCam && !downedNow)
				? (wPhys.cameraPitchKickDeg() + animCamPitch + flinchPitch
					+ wPhys.physioCardiacPitchDeg() + gearGlancePitch + parkourPitch)
				: 0.0f;
			if (Math.abs(limp.eyeDyM()) > 1e-4f || Math.abs(onFootBobX) > 1e-4f || Math.abs(onFootBobY) > 1e-4f || Math.abs(animCamOffZ) > 1e-4f) {
				double bobDx = -this.left.x * (double) onFootBobX + this.up.x * (double) onFootBobY - this.forwards.x * (double) animCamOffZ;
				double bobDy = -this.left.y * (double) onFootBobX + this.up.y * (double) onFootBobY - this.forwards.y * (double) animCamOffZ + limp.eyeDyM();
				double bobDz = -this.left.z * (double) onFootBobX + this.up.z * (double) onFootBobY - this.forwards.z * (double) animCamOffZ;
				this.setPosition(this.position.x + bobDx, this.position.y + bobDy, this.position.z + bobDz);
				if (wPhys.isRolling()) {
					sector0$ensureClearOfSolidBlocks(this.position.x, this.position.y + 0.4, this.position.z);
				}
			}
			float adsT = ws.isHoldingFirearm() ? ws.adsProgress01() : 0.0f;
			float adsDamp = 1.0f - adsT * 0.85f;
			float adrenCam = MedicalShaderBridge.adrenalineIntensity01();
			float morphCam = MedicalShaderBridge.morphineIntensity01();
			float drugPitch = 0.0f;
			float drugRoll = 0.0f;
			if (!downedNow && morphCam > 0.005f) {
				drugRoll += (float) Math.sin(pTime * 0.68) * 1.15f * morphCam * adsDamp;
				drugPitch += (float) Math.cos(pTime * 0.51) * 0.60f * morphCam * adsDamp;
			}
			if (!downedNow && adrenCam > 0.005f) {
				drugPitch += 0.18f * adrenCam * MedicalShaderBridge.adrenalineHeartbeatPulse01(pTime);
			}
			float provTargetPitch = 0.0f;
			if (firstPersonCam && !downedNow) {
				ProvisionLoopController prov = Sector0ClientMod.provisionLoopController();
				if (prov.phase() == ProvisionLoopController.Phase.CONSUMING) {
					float dur = Math.max(0.1f, prov.currentPhaseDurationS());
					float u = Math.clamp(prov.renderPhaseTimeS() / dur, 0.0f, 1.0f);
					if (prov.activeClipName().startsWith("drink")) {
						provTargetPitch = u < 0.70f
							? -2.5f * (float) Math.sin((u / 0.70f) * Math.PI)
							: 1.5f * (float) Math.sin(((u - 0.70f) / 0.30f) * Math.PI);
					} else {
						provTargetPitch = (float) (Math.sin(u * Math.PI * 4.0) * 1.2 * Math.sin(u * Math.PI));
					}
				}
			}
			float provAlpha = dtS > 0.0f ? (1.0f - (float) Math.exp(-dtS / 0.08f)) : 1.0f;
			sector0$smoothProvisionPitch += (provTargetPitch - sector0$smoothProvisionPitch) * provAlpha;
			float totalPitch = onFootShake.pitchDeg() + limp.pitchDeg() + vomitPitch + diveNodPitch
				+ onFootJumpLandPitch + adsSwayPitch + sector0$smoothPainPitch
				+ drugPitch + sector0$smoothProvisionPitch;
			float totalYaw = onFootShake.yawDeg() + adsSwayYaw + animCamYaw + flinchYaw;
			float totalRoll = onFootShake.rollDeg() + limp.rollDeg() + onFootBobRoll
				+ sector0$smoothDownedRoll + sector0$smoothPainRoll + drugRoll;
			if (!onFootShake.isZero() || Math.abs(totalPitch) > 1e-4f || Math.abs(totalYaw) > 1e-4f
				|| Math.abs(totalRoll) > 1e-4f || Math.abs(rollFlipPitch) > 1e-4f) {
				float viewYaw = this.entity.getViewYRot(partialTick);
				float viewPitch = this.entity.getViewXRot(partialTick);
				boolean mirrored = minecraft.options != null && minecraft.options.getCameraType().isMirrored();
				float baseYaw = mirrored ? (viewYaw + 180.0f) : viewYaw;
				float basePitch = mirrored ? -viewPitch : viewPitch;
				float finalPitch = mirrored
					? Math.clamp(basePitch + totalPitch, -89.5f, 89.5f)
					: WeaponProceduralPhysics.clampMinecraftXRotDeg(basePitch + totalPitch, ws.getLocalStance());
				sector0$applyRotationWithLocalFlip(
					baseYaw + totalYaw,
					finalPitch,
					rollFlipPitch,
					totalRoll
				);
			}
			return;
		}
		sector0$smoothProvisionPitch = 0.0f;
		sector0$smoothParkourRoll = 0.0f;
		sector0$smoothParkourPitch = 0.0f;
		sector0$smoothGearGlancePitch = 0.0f;
		VehicleClientEntity vehicle = worldState.vehicle(seat.vehicleId()).orElse(null);
		if (vehicle == null || vehicle.isKnockedOut()) {
			ArtilleryStrategicCamera stratCam = ArtilleryStrategicCamera.shared();
			stratCam.deactivate();
			stratCam.clearSavedPlan();
			sector0$hasSmoothPivot = false;
			sector0$wasInBoresightOptic = false;
			sector0$wasInFirstPersonCab = false;
			Sector0ClientMod.opticsState().setGunnerLeadDeg(0.0f, 0.0f);
			// Keep advancing trauma decay while knocked out so residual shake never freezes.
			Sector0ClientMod.cameraShake().sampleWithSway(dtS, 0.0f, 1.0f);
			return;
		}
		final VehicleAssets va;
		try {
			va = Sector0ClientMod.assetRegistry().get(vehicle.specId());
		} catch (RuntimeException ex) {
			return;
		}

		boolean seatChanged = seat.vehicleId() != sector0$lastVehicleId || !seat.seatId().equals(sector0$lastSeatId);
		sector0$lastVehicleId = seat.vehicleId();
		sector0$lastSeatId = seat.seatId();

		InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePoseNs(vehicle, va, frameNs);
		OpticsState optics = Sector0ClientMod.opticsState();
		SeatDef seatDef = va.spec().findSeat(seat.seatId()).orElse(null);
		OpticDef optic = seatDef == null || seatDef.opticId() == null
			? null
			: va.spec().findOptic(seatDef.opticId()).orElse(null);
		optics.setActiveSeatContext(seat.vehicleId(), optic != null ? optic.id() : "", seatDef != null ? seatDef.role() : null);

		float viewYaw = this.entity.getViewYRot(partialTick);
		float viewPitch = this.entity.getViewXRot(partialTick);
		boolean seatEnclosed = seatDef == null || seatDef.isEnclosed();
		float concussion = seatEnclosed ? 0.0f : ConcussionController.shared().intensity();
		ShakeOffset shake = Sector0ClientMod.cameraShake().sampleWithSway(
			dtS, concussion, aimSwayMult, optics.firstPersonOptics()
		);

		ArtilleryStrategicCamera stratCam = ArtilleryStrategicCamera.shared();
		if (stratCam.isActive()) {
			stratCam.stepSmoothing(dtS);
			int renderDist = this.minecraft.options != null
				? this.minecraft.options.getEffectiveRenderDistance()
				: 12;
			double maxSectionTopY = this.level != null
				? ArtilleryStrategicCamera.maxSectionTopBlockY(this.level.getMaxSectionY())
				: 320.0;
			ArtilleryStrategicCamera.CameraPose pose = stratCam.computeCameraPose(
				interp.x(), interp.z(),
				interp.x(), interp.z(),
				renderDist,
				maxSectionTopY
			);
			this.setRotation(pose.yawDeg(), pose.pitchDeg());
			this.setPosition(pose.x(), pose.y(), pose.z());
			this.detached = true;
			sector0$hasSmoothPivot = false;
			sector0$wasInBoresightOptic = false;
			sector0$wasInFirstPersonCab = false;
			optics.setGunnerLeadDeg(0.0f, 0.0f);
			return;
		}

		if (optics.firstPersonOptics()) {
			sector0$hasSmoothPivot = false;
			sector0$wasInFirstPersonCab = false;
			OpticDef renderOptic = optic;
			if (optics.isHunterKillerActive()) {
				for (OpticDef cand : va.spec().optics()) {
					if (OpticsState.classifyOpticRole(cand.id()) == FirstPersonOpticRole.COMMANDER) {
						renderOptic = cand;
						break;
					}
				}
			}
			double[] pos;
			if (renderOptic != null) {
				pos = interp.toWorldPoint(renderOptic.parentBone(), renderOptic.pos(), 2.2f);
			} else if (seatDef != null) {
				pos = interp.toWorldPoint(seatDef.parentBone(), seatDef.eyePos(), 2.2f);
			} else {
				pos = interp.toWorldPoint(null, null, 2.2f);
			}

			FirstPersonOpticRole opticRole = optics.activeFirstPersonOpticRole(seat.vehicleId());
			float camYaw = viewYaw;
			float camPitch = Math.clamp(viewPitch, -89.0f, 89.0f);
			if (renderOptic != null && (opticRole == FirstPersonOpticRole.GUNNER || opticRole == FirstPersonOpticRole.RCWS)) {
				// Lock 1st-person gun sight to the stabilized boresight axis and clamp player aim lead
				// directly to +/-18 deg yaw / +/-12 deg pitch so mouse movement can never wind past +/-180 deg.
				// For LRF-zeroed slow-velocity / artillery FCS sights, decouple scope pitch from barrel elevation
				// (independent mirror sight) so pressing V elevates the barrel without pitching the reticle into the sky.
				float[] boreDir = interp.toWorldDirection(renderOptic.parentBone(), new float[] {0.0f, 0.0f, -1.0f});
				float boreYaw = (float) Math.toDegrees(Math.atan2(-boreDir[0], boreDir[2]));
				float borePitch = (float) Math.toDegrees(-Math.asin(Math.clamp(boreDir[1], -1.0f, 1.0f)));

				boolean fcsIndependentPitch = OpticsState.isFcsIndependentPitch(
					va.spec(), vehicle.currState(), opticRole
				);

				boolean enteringBoresight = !sector0$wasInBoresightOptic || seatChanged;
				sector0$wasInBoresightOptic = true;

				float rawYaw = this.entity.getYRot();
				float rawPitch = this.entity.getXRot();
				float leadYaw = InterpolationMath.wrapDegrees(rawYaw - boreYaw);
				float leadPitch = rawPitch - borePitch;
				// Always align entity look to current boresight on scope entry so 3rd-person camera height
				// parallax (downward xRot) never pulls the barrel downward on the first scoped ticks.
				if (enteringBoresight) {
					this.entity.setYRot(boreYaw);
					this.entity.yRotO = boreYaw;
					leadYaw = 0.0f;
					if (!fcsIndependentPitch) {
						float snappedPitch = Math.clamp(borePitch, -89.0f, 89.0f);
						this.entity.setXRot(snappedPitch);
						this.entity.xRotO = snappedPitch;
						leadPitch = 0.0f;
					}
				}

				float clampedLeadYaw = Math.clamp(leadYaw, -OpticsState.MAX_GUNNER_LEAD_YAW_DEG, OpticsState.MAX_GUNNER_LEAD_YAW_DEG);
				if (Math.abs(leadYaw - clampedLeadYaw) > 1e-3f) {
					float snappedYaw = boreYaw + clampedLeadYaw;
					this.entity.setYRot(snappedYaw);
					this.entity.yRotO = snappedYaw;
				}
				if (fcsIndependentPitch) {
					// Independent mirror sight: keep player LOS pitch decoupled from elevated artillery barrel.
					float clampedLosPitch = Math.clamp(this.entity.getXRot(), -89.0f, 89.0f);
					if (Math.abs(this.entity.getXRot() - clampedLosPitch) > 1e-3f) {
						this.entity.setXRot(clampedLosPitch);
						this.entity.xRotO = clampedLosPitch;
					}
					optics.setGunnerLeadDeg(clampedLeadYaw, 0.0f);
					camYaw = boreYaw;
					camPitch = Math.clamp(viewPitch, -89.0f, 89.0f);
				} else {
					float clampedLeadPitch = Math.clamp(leadPitch, -OpticsState.MAX_GUNNER_LEAD_PITCH_DEG, OpticsState.MAX_GUNNER_LEAD_PITCH_DEG);
					float clampedPitchWorld = Math.clamp(borePitch + clampedLeadPitch, -89.0f, 89.0f);
					if (Math.abs(this.entity.getXRot() - clampedPitchWorld) > 1e-3f) {
						this.entity.setXRot(clampedPitchWorld);
						this.entity.xRotO = clampedPitchWorld;
						clampedLeadPitch = clampedPitchWorld - borePitch;
					}
					optics.setGunnerLeadDeg(clampedLeadYaw, clampedLeadPitch);
					camYaw = boreYaw;
					camPitch = Math.clamp(borePitch, -89.0f, 89.0f);
				}
			} else {
				sector0$wasInBoresightOptic = false;
				optics.setGunnerLeadDeg(0.0f, 0.0f);
				if (renderOptic != null && opticRole == FirstPersonOpticRole.COMMANDER) {
					// Commander CITV is an independent 360-deg roof sight: -15 deg depression (+15 xRot) to +60 deg elevation (-60 xRot).
					camPitch = Math.clamp(viewPitch, -60.0f, 15.0f);
				}
			}

			float recoilKickDeg = (float) Math.toDegrees(vehicle.opticRecoilKickRad());
			sector0$applyRotationWithRoll(
				camYaw + shake.yawDeg(),
				Math.clamp(camPitch - recoilKickDeg + shake.pitchDeg(), -89.5f, 89.5f),
				shake.rollDeg()
			);
			this.setPosition(pos[0], pos[1], pos[2]);
			this.detached = false;
			return;
		}
		sector0$wasInBoresightOptic = false;
		optics.setGunnerLeadDeg(0.0f, 0.0f);

		if (optics.isFirstPersonCab() && seatDef != null) {
			double[] pos = interp.toWorldPoint(seatDef.parentBone(), seatDef.eyePos(), 2.2f);
			float[] hullFwd = interp.toWorldDirection(null, new float[] {0.0f, 0.0f, -1.0f});
			float hullYawDeg = (float) Math.toDegrees(Math.atan2(-hullFwd[0], hullFwd[2]));
			if (sector0$wasInFirstPersonCab && !seatChanged) {
				float dHullYaw = InterpolationMath.wrapDegrees(hullYawDeg - sector0$lastCabHullYawDeg);
				if (Math.abs(dHullYaw) > 1e-4f) {
					this.entity.setYRot(this.entity.getYRot() + dHullYaw);
					this.entity.yRotO += dHullYaw;
					viewYaw = this.entity.getViewYRot(partialTick);
				}
			}
			sector0$wasInFirstPersonCab = true;
			sector0$lastCabHullYawDeg = hullYawDeg;
			float rawRelYaw = InterpolationMath.wrapDegrees(viewYaw - hullYawDeg);
			float clampedRelYaw = Math.clamp(rawRelYaw, -110.0f, 110.0f);
			float camYaw = hullYawDeg + clampedRelYaw;
			float camPitch = Math.clamp(viewPitch, -45.0f, 50.0f);
			if (Math.abs(rawRelYaw - clampedRelYaw) > 1e-3f) {
				this.entity.setYRot(camYaw);
				this.entity.yRotO = camYaw;
			}
			if (Math.abs(viewPitch - camPitch) > 1e-3f) {
				this.entity.setXRot(camPitch);
				this.entity.xRotO = camPitch;
			}
			double relYawRad = Math.toRadians(clampedRelYaw);
			Vector3f chassisEuler = interp.chassisRot().getEulerAnglesYXZ(new Vector3f());
			float cabRollDeg = (float) Math.toDegrees(
				chassisEuler.z * Math.cos(relYawRad) - chassisEuler.x * Math.sin(relYawRad)
			);
			sector0$applyRotationWithRoll(
				camYaw + shake.yawDeg(),
				Math.clamp(camPitch + shake.pitchDeg(), -89.0f, 89.0f),
				cabRollDeg + shake.rollDeg()
			);
			this.setPosition(pos[0], pos[1], pos[2]);
			this.detached = false;
			sector0$hasSmoothPivot = false;
			return;
		}
		sector0$wasInFirstPersonCab = false;

		// 3rd-person orbit: raised pivot cleanly above turret/RCWS with smooth ~16 Hz exponential damping.
		// When heavily rolled onto its side, lift in world +Y so the camera stays cleanly above the fallen truck.
		Vector3f orbitEuler = interp.chassisRot().getEulerAnglesYXZ(new Vector3f());
		double[] targetPivot = Math.abs(orbitEuler.z) > 0.45f
			? new double[] {interp.x(), interp.y() + 2.6, interp.z()}
			: interp.toWorldPoint(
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

		boolean frontView = optics.vehicleCameraMode() == OpticsState.VehicleCameraMode.THIRD_PERSON_FRONT;
		float orbitYaw = frontView ? (viewYaw + 180.0f) : viewYaw;
		float orbitPitch = frontView ? -viewPitch : viewPitch;
		sector0$applyRotationWithRoll(
			orbitYaw + shake.yawDeg(),
			Math.clamp(orbitPitch + shake.pitchDeg(), -89.0f, 89.0f),
			shake.rollDeg()
		);
		double activePivotX = sector0$smoothPivotX;
		double activePivotY = sector0$smoothPivotY;
		double activePivotZ = sector0$smoothPivotZ;
		this.setPosition(activePivotX, activePivotY, activePivotZ);
		this.detached = true;

		float desiredDist = optics.thirdPersonOrbitDistM();
		float maxZoom = sector0$safeOrbitZoom(activePivotX, activePivotY, activePivotZ, desiredDist);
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
			activePivotY = sector0$smoothPivotY + safeLift;
			this.setPosition(activePivotX, activePivotY, activePivotZ);
			float liftedZoom = sector0$safeOrbitZoom(activePivotX, activePivotY, activePivotZ, desiredDist);
			this.move(-liftedZoom, 0.0f, 0.0f);

			if (VehicleCollisionHelper.isPointInsideVehicle(
				this.position.x, this.position.y, this.position.z,
				interp, va.spec(), turretDetached, CAMERA_OBB_MARGIN_M
			)) {
				double[] pushed = VehicleCollisionHelper.pushPointOutsideVehicle(
					this.position.x, this.position.y, this.position.z,
					interp, va.spec(), turretDetached, CAMERA_OBB_MARGIN_M + 0.04f
				);
				if (!sector0$isBoxInSolidBlock(pushed[0], pushed[1], pushed[2], CAMERA_POST_CLEAR_BOX_M)) {
					this.setPosition(pushed[0], pushed[1], pushed[2]);
				}
			}
		}

		// Final post-placement guard guaranteeing camera eye never rests inside a solid block.
		sector0$ensureClearOfSolidBlocks(activePivotX, activePivotY, activePivotZ);
	}

	@Inject(method = "calculateFov(F)F", at = @At("RETURN"), cancellable = true)
	private void sector0$applyOpticsZoom(float partialTick, CallbackInfoReturnable<Float> cir) {
		if (minecraft == null || entity == null || entity != minecraft.player) {
			return;
		}
		UavCameraState uavCam = UavCameraState.shared();
		if (uavCam.isActive()) {
			cir.setReturnValue(Math.clamp(uavCam.currentFovDeg(), 1.0f, 170.0f));
			return;
		}
		boolean seated = Sector0ClientMod.worldState().localSeat().isPresent();
		if ((seated || Sector0ClientMod.isUavMissionScreenOpen()) && ArtilleryStrategicCamera.shared().isActive()) {
			cir.setReturnValue(ArtilleryStrategicCamera.STRATEGIC_FOV_DEG);
			return;
		}
		float baseFov = cir.getReturnValueF();
		float outFov = baseFov;
		boolean firstPersonOptic = false;
		float adsT = 0.0f;
		if (seated) {
			OpticsState optics = Sector0ClientMod.opticsState();
			if (optics.firstPersonOptics()) {
				firstPersonOptic = true;
				OpticDef optic = Sector0ClientMod.inputController().currentOptic().orElse(null);
				float divisor = optics.fovDivisor(optic);
				if (divisor > 1.0f) {
					outFov = Math.clamp(baseFov / divisor, 1.0f, 170.0f);
				}
			}
		} else {
			WeaponClientState ws = Sector0ClientMod.weaponClientState();
			adsT = ws.isHoldingFirearm() ? ws.adsProgress01() : 0.0f;
			if (adsT > 0.001f) {
				String opticId = ws.equippedAttachment(AttachSlotKind.OPTIC);
				float fovMult = Sector0ClientMod.weaponAssetRegistry().catalog().adsFovMult(opticId, ws.isBackupIronsActive());
				float targetFov = baseFov * fovMult;
				outFov = Math.clamp(baseFov + (targetFov - baseFov) * adsT, 6.0f, 170.0f);
			}
		}
		float drugFovDelta = 0.0f;
		if (!firstPersonOptic && adsT <= 0.001f) {
			float adren = MedicalShaderBridge.adrenalineIntensity01();
			float morph = MedicalShaderBridge.morphineIntensity01();
			if (adren > 0.005f || morph > 0.005f) {
				float tSec = (float) ((System.nanoTime() & 0x3FFF_FFFF_FFFFL) * 1e-9);
				if (adren > 0.005f) {
					drugFovDelta += 3.8f * adren + 0.55f * adren * MedicalShaderBridge.adrenalineHeartbeatPulse01(tSec);
				}
				if (morph > 0.005f) {
					drugFovDelta += -2.2f * morph + 0.45f * morph * (float) Math.sin(tSec * 0.85);
				}
			}
		}
		float fovKick = Sector0ClientMod.cameraShake().sampleFovKickDeg(firstPersonOptic);
		float recoilFovPunch = (!seated && !firstPersonOptic && Sector0ClientMod.weaponClientState().isHoldingFirearm())
			? Sector0ClientMod.weaponClientState().physics().fovPunchDeg() * (1.0f - adsT * 0.45f)
			: 0.0f;
		if (fovKick > 1e-4f || recoilFovPunch > 1e-4f || Math.abs(drugFovDelta) > 1e-4f || outFov != baseFov) {
			cir.setReturnValue(Math.clamp(outFov + fovKick + recoilFovPunch + drugFovDelta, 1.0f, 170.0f));
		}
	}

	@Unique
	private void sector0$applyRotationWithRoll(float yawDeg, float pitchDeg, float rollDeg) {
		sector0$applyRotationWithLocalFlip(yawDeg, pitchDeg, 0.0f, rollDeg);
	}

	@Unique
	private void sector0$applyRotationWithLocalFlip(float yawDeg, float pitchDeg, float localFlipPitchDeg, float rollDeg) {
		this.setRotation(yawDeg, pitchDeg);
		boolean hasPitchFlip = Math.abs(localFlipPitchDeg) > 1e-4f;
		boolean hasRoll = Math.abs(rollDeg) > 1e-4f;
		if (hasPitchFlip || hasRoll) {
			if (hasPitchFlip) {
				this.rotation.rotateX((float) Math.toRadians(-localFlipPitchDeg));
			}
			if (hasRoll) {
				this.rotation.rotateZ((float) Math.toRadians(rollDeg));
			}
			this.forwards.set(0.0f, 0.0f, -1.0f).rotate(this.rotation);
			this.up.set(0.0f, 1.0f, 0.0f).rotate(this.rotation);
			this.left.set(-1.0f, 0.0f, 0.0f).rotate(this.rotation);
		}
	}

	@Unique
	private float sector0$safeOrbitZoom(double px, double py, double pz, float desiredDist) {
		if (this.level == null) {
			return desiredDist;
		}
		return VehicleCollisionHelper.computeSafeSpringArmDistance(
			px, py, pz,
			-this.forwards.x, -this.forwards.y, -this.forwards.z,
			desiredDist,
			VehicleCollisionHelper.CAMERA_BOX_MARGIN_M,
			VehicleCollisionHelper.CAMERA_WALL_PULLBACK_M,
			(sx, sy, sz, ex, ey, ez) -> {
				Vec3 start = new Vec3(sx, sy, sz);
				BlockHitResult hit = this.level.clip(
					new ClipContext(start, new Vec3(ex, ey, ez), ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, this.entity)
				);
				return hit.getType() == HitResult.Type.MISS ? Double.NaN : hit.getLocation().distanceTo(start);
			}
		);
	}

	@Unique
	private void sector0$ensureClearOfSolidBlocks(double pivotX, double pivotY, double pivotZ) {
		if (this.level == null) {
			return;
		}
		double cx = this.position.x;
		double cy = this.position.y;
		double cz = this.position.z;
		if (!sector0$isBoxInSolidBlock(cx, cy, cz, CAMERA_POST_CLEAR_BOX_M)) {
			return;
		}
		// Pull back toward the orbit pivot until a 0.22 m box around the eye is completely clear.
		for (int step = 1; step <= 10; step++) {
			double t = step / 10.0;
			double tx = cx + (pivotX - cx) * t;
			double ty = cy + (pivotY - cy) * t;
			double tz = cz + (pivotZ - cz) * t;
			if (!sector0$isBoxInSolidBlock(tx, ty, tz, CAMERA_POST_CLEAR_BOX_M)) {
				this.setPosition(tx, ty, tz);
				return;
			}
		}
		// Fallback: nudge upward into clear air above the wall/overhang.
		for (int step = 1; step <= 8; step++) {
			double ty = pivotY + step * 0.25;
			if (!sector0$isPointSolidBlock(pivotX, ty, pivotZ)) {
				this.setPosition(pivotX, ty, pivotZ);
				return;
			}
		}
	}

	@Unique
	private double sector0$clampVerticalLift(double px, double py, double pz, double desiredLift) {
		if (this.level == null || desiredLift <= 0.0) {
			return desiredLift;
		}
		Vec3 start = new Vec3(px, py, pz);
		Vec3 end = new Vec3(px, py + desiredLift + 0.28, pz);
		BlockHitResult hit = this.level.clip(
			new ClipContext(start, end, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, this.entity)
		);
		if (hit.getType() != HitResult.Type.MISS) {
			return Math.max(0.0, hit.getLocation().y - py - 0.28);
		}
		return desiredLift;
	}

	@Unique
	private boolean sector0$isBoxInSolidBlock(double x, double y, double z, double halfM) {
		if (this.level == null) {
			return false;
		}
		AABB probe = new AABB(x - halfM, y - halfM, z - halfM, x + halfM, y + halfM, z + halfM);
		int minBx = (int) Math.floor(probe.minX);
		int minBy = (int) Math.floor(probe.minY);
		int minBz = (int) Math.floor(probe.minZ);
		int maxBx = (int) Math.floor(probe.maxX);
		int maxBy = (int) Math.floor(probe.maxY);
		int maxBz = (int) Math.floor(probe.maxZ);
		BlockPos.MutableBlockPos bp = new BlockPos.MutableBlockPos();
		for (int bx = minBx; bx <= maxBx; bx++) {
			for (int by = minBy; by <= maxBy; by++) {
				for (int bz = minBz; bz <= maxBz; bz++) {
					bp.set(bx, by, bz);
					VoxelShape shape = this.level.getBlockState(bp).getCollisionShape(this.level, bp);
					if (shape.isEmpty()) {
						continue;
					}
					for (AABB box : shape.toAabbs()) {
						if (box.move(bx, by, bz).intersects(probe)) {
							return true;
						}
					}
				}
			}
		}
		return false;
	}

	@Unique
	private boolean sector0$isPointSolidBlock(double x, double y, double z) {
		if (this.level == null) {
			return false;
		}
		BlockPos bp = BlockPos.containing(x, y, z);
		VoxelShape shape = this.level.getBlockState(bp).getCollisionShape(this.level, bp);
		if (shape.isEmpty()) {
			return false;
		}
		for (AABB box : shape.toAabbs()) {
			if (box.move(bp).contains(x, y, z)) {
				return true;
			}
		}
		return false;
	}
}
