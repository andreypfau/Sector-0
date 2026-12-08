package com.sector0.client.mixin;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.qa.QaBridgeServer;
import com.sector0.client.qa.QaControlState;
import com.sector0.client.uav.UavCameraState;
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
		if (Sector0ClientMod.worldState().localSeat().isPresent()
			|| UavCameraState.shared().shouldSuppressVanillaControls()) {
			this.keyPresses = Input.EMPTY;
			this.moveVector = Vec2.ZERO;
			return;
		}
		if (!QaBridgeServer.isActive()) {
			return;
		}
		QaControlState.HeldMovement qa = QaBridgeServer.controlState().sampleMovementHolds(System.currentTimeMillis());
		if (!qa.active()) {
			return;
		}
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
