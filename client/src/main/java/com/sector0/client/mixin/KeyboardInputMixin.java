package com.sector0.client.mixin;

import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.medical.ui.BlisterPackScreen;
import com.sector0.client.medical.ui.MedicalInspectionScreen;
import com.sector0.client.medical.ui.SyringeDoseScreen;
import com.sector0.client.qa.QaBridgeServer;
import com.sector0.client.qa.QaControlState;
import com.sector0.client.uav.UavCameraState;
import com.sector0.client.weapon.WeaponClientState;
import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
import com.sector0.client.weapon.ui.MagPackingScreen;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.player.ClientInput;
import net.minecraft.client.player.KeyboardInput;
import net.minecraft.world.entity.player.Input;
import net.minecraft.world.phys.Vec2;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(KeyboardInput.class)
public abstract class KeyboardInputMixin extends ClientInput {
	@Inject(method = "tick()V", at = @At("TAIL"))
	private void sector0$suppressVanillaMovementWhileSeated(CallbackInfo ci) {
		var worldState = Sector0ClientMod.worldState();
		boolean lockedMedical = worldState.localDetailedMedical()
			.map(det -> det.lifeState() == com.sector0.client.protocol.Sector0Messages.LifeStateKind.DEAD
				|| det.posture() != com.sector0.client.vfx.HumanoidRagdollSolver.POSTURE_NORMAL)
			.orElse(false);
		if (worldState.localSeat().isPresent()
			|| Sector0ClientMod.parkourController().isActive()
			|| UavCameraState.shared().shouldSuppressVanillaControls()
			|| lockedMedical) {
			this.keyPresses = Input.EMPTY;
			this.moveVector = Vec2.ZERO;
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		Screen screen = mc != null ? mc.gui.screen() : null;
		if (screen instanceof BlisterPackScreen || screen instanceof SyringeDoseScreen) {
			// Raw GLFW passthrough: allow 0.55x slow walk while measuring blister/syringe doses.
			boolean fwd = InputConstants.isKeyDown(InputConstants.KEY_W);
			boolean bwd = InputConstants.isKeyDown(InputConstants.KEY_S);
			boolean lft = InputConstants.isKeyDown(InputConstants.KEY_A);
			boolean rgt = InputConstants.isKeyDown(InputConstants.KEY_D);
			this.keyPresses = new Input(fwd, bwd, lft, rgt, false, false, false);
			float fImp = (fwd == bwd) ? 0.0f : (fwd ? 1.0f : -1.0f);
			float lImp = (lft == rgt) ? 0.0f : (lft ? 1.0f : -1.0f);
			Vec2 norm = new Vec2(lImp, fImp).normalized();
			this.moveVector = new Vec2(norm.x * 0.55f, norm.y * 0.55f);
			return;
		}
		if (screen instanceof MagPackingScreen magScreen) {
			boolean sprint = InputConstants.isKeyDown(InputConstants.KEY_LCONTROL);
			boolean jump = InputConstants.isKeyDown(InputConstants.KEY_SPACE);
			if (sprint || jump) {
				magScreen.cancelFromMovementInterrupt();
				this.keyPresses = Input.EMPTY;
				this.moveVector = Vec2.ZERO;
				return;
			}
			// Slow 0.25x crouch creep while packing magazines.
			boolean fwd = InputConstants.isKeyDown(InputConstants.KEY_W);
			boolean bwd = InputConstants.isKeyDown(InputConstants.KEY_S);
			boolean lft = InputConstants.isKeyDown(InputConstants.KEY_A);
			boolean rgt = InputConstants.isKeyDown(InputConstants.KEY_D);
			this.keyPresses = new Input(fwd, bwd, lft, rgt, false, true, false);
			float fImp = (fwd == bwd) ? 0.0f : (fwd ? 1.0f : -1.0f);
			float lImp = (lft == rgt) ? 0.0f : (lft ? 1.0f : -1.0f);
			Vec2 norm = new Vec2(lImp, fImp).normalized();
			this.moveVector = new Vec2(norm.x * 0.25f, norm.y * 0.25f);
			return;
		}
		if (screen instanceof MedicalInspectionScreen medScreen) {
			if (medScreen.isComplexMinigameActive()) {
				boolean sprint = InputConstants.isKeyDown(InputConstants.KEY_LCONTROL);
				boolean jump = InputConstants.isKeyDown(InputConstants.KEY_SPACE);
				if (sprint || jump) {
					medScreen.cancelComplexProcedureFromMovement();
				}
			}
			this.keyPresses = Input.EMPTY;
			this.moveVector = Vec2.ZERO;
			return;
		}
		WeaponClientState weaponState = Sector0ClientMod.weaponClientState();
		if (weaponState.isCustomizeMode()) {
			Input base = this.keyPresses;
			this.keyPresses = new Input(
				base.forward(), base.backward(), base.left(), base.right(),
				base.jump(), base.shift(), false
			);
			this.moveVector = new Vec2(this.moveVector.x * 0.45f, this.moveVector.y * 0.45f);
		} else if (weaponState.getLocalStance() == PlayerStance.PRONE) {
			Input base = this.keyPresses;
			this.keyPresses = new Input(
				base.forward(), base.backward(), base.left(), base.right(),
				false, false, false
			);
			this.moveVector = new Vec2(this.moveVector.x * 0.25f, this.moveVector.y * 0.25f);
		}
		if (QaBridgeServer.isActive()) {
			QaControlState.HeldMovement qa = QaBridgeServer.controlState().sampleMovementHolds(System.currentTimeMillis());
			if (qa.active()) {
				Input base = this.keyPresses;
				boolean fwd = base.forward() || qa.forward();
				boolean bwd = base.backward() || qa.backward();
				boolean lft = base.left() || qa.left();
				boolean rgt = base.right() || qa.right();
				boolean jmp = base.jump() || qa.jump();
				boolean snk = base.shift() || qa.sneak();
				boolean spr = base.sprint() || qa.sprint();
				this.keyPresses = new Input(fwd, bwd, lft, rgt, jmp, snk, spr);
				float fImp = (fwd == bwd) ? 0.0f : (fwd ? 1.0f : -1.0f);
				float lImp = (lft == rgt) ? 0.0f : (lft ? 1.0f : -1.0f);
				this.moveVector = new Vec2(lImp, fImp).normalized();
			}
		}

		// Apply authoritative Sector-0 medical slowdown, broken-leg sprint/jump gating, and Downed crawl physics
		// cleanly on the client so movement slows smoothly without server rubber-band jitter.
		var detMed = worldState.localDetailedMedical().orElse(null);
		if (detMed != null) {
			boolean downed = detMed.lifeState() == com.sector0.client.protocol.Sector0Messages.LifeStateKind.DOWNED;
			boolean strongPk = detMed.painkillerStrength() >= 0.70f || detMed.adrenalineS() > 0.0f;
			if (downed) {
				Input base = this.keyPresses;
				this.keyPresses = new Input(
					base.forward(), base.backward(), base.left(), base.right(),
					false, false, false
				);
				if (mc != null && mc.player != null && mc.player.isSprinting()) {
					mc.player.setSprinting(false);
				}
				this.moveVector = new Vec2(this.moveVector.x * 0.15f, this.moveVector.y * 0.15f);
			} else if (!strongPk) {
				int limp = detMed.limpMode();
				boolean blockSprint = limp > 0 || detMed.movementSpeedMult() < 0.88f;
				boolean blockJump = limp == 3;
				if (blockSprint || blockJump) {
					Input base = this.keyPresses;
					this.keyPresses = new Input(
						base.forward(), base.backward(), base.left(), base.right(),
						blockJump ? false : base.jump(),
						base.shift(),
						blockSprint ? false : base.sprint()
					);
					if (blockSprint && mc != null && mc.player != null && mc.player.isSprinting()) {
						mc.player.setSprinting(false);
					}
				}
				float spdMult = Math.clamp(detMed.movementSpeedMult(), 0.15f, 1.0f);
				if (spdMult < 0.999f) {
					this.moveVector = new Vec2(this.moveVector.x * spdMult, this.moveVector.y * spdMult);
				}
			}
		}

		// Block 3: Strictly diegetic leg stamina & jump-series landing slow (exempt in Creative/Spectator, ZERO HUD!)
		boolean creativeOrSpec = mc != null && mc.player != null
			&& (mc.player.isCreative() || mc.player.isSpectator());
		if (!creativeOrSpec && !weaponState.isStaminaCreativeExempt()) {
			boolean blockJump = !weaponState.canLocalPlayerJump();
			boolean blockSprint = weaponState.isLegExhausted();
			if (blockJump || blockSprint) {
				Input base = this.keyPresses;
				this.keyPresses = new Input(
					base.forward(), base.backward(), base.left(), base.right(),
					blockJump ? false : base.jump(),
					base.shift(),
					blockSprint ? false : base.sprint()
				);
				if (blockSprint && mc != null && mc.player != null && mc.player.isSprinting()) {
					mc.player.setSprinting(false);
				}
			}
			boolean onGround = mc == null || mc.player == null || mc.player.onGround();
			float stamSpeed = weaponState.effectiveStaminaMoveSpeedMult(onGround);
			if (stamSpeed < 0.999f) {
				this.moveVector = new Vec2(this.moveVector.x * stamSpeed, this.moveVector.y * stamSpeed);
			}
		}
	}
}
