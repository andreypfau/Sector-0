package com.sector0.client.mixin;

import com.sector0.client.weapon.WeaponWorldRenderer;
import com.sector0.client.weapon.WeaponWorldRenderer.ProneAnimParams;
import net.minecraft.client.model.player.PlayerModel;
import net.minecraft.client.renderer.entity.state.AvatarRenderState;
import net.minecraft.util.Mth;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/**
 * Drives realistic 3rd-person prone &amp; crawling limb poses (unarmed army crawl, tactical firearm
 * prone/crawl, and collapsed downed pose) in MC 26.4's post-rotate prone frame where model {@code -Y}
 * points horizontally forward, {@code +Z} points up, and {@code -Z} points into the ground.
 * Overlay layers ({@code hat}, {@code jacket}, sleeves, pants) are children of the base parts in
 * MC 26.4 {@link PlayerModel}, so animating base limbs transforms them automatically.
 */
@Mixin(PlayerModel.class)
public abstract class PlayerModelMixin {
	@Inject(
		method = "setupAnim(Lnet/minecraft/client/renderer/entity/state/AvatarRenderState;)V",
		at = @At("TAIL")
	)
	private void sector0$applyProneCrawlAnim(AvatarRenderState state, CallbackInfo ci) {
		ProneAnimParams p = WeaponWorldRenderer.resolveProneAnimParams(state);
		if (p.proneT() <= 0.001f) {
			return;
		}
		PlayerModel self = (PlayerModel) (Object) this;
		float t = p.proneT();
		float amp = p.crawlAmp();
		float c = Mth.sin(p.crawlPhase());
		float s = Mth.cos(p.crawlPhase());
		float pitchRad = Math.clamp(state.xRot * Mth.DEG_TO_RAD, -0.45f, 0.50f);
		float yawRad = Math.clamp(state.yRot * Mth.DEG_TO_RAD, -0.70f, 0.70f);
		float rPush = Math.max(0.0f, c);
		float lPush = Math.max(0.0f, -c);

		float headX;
		float headY;
		float headZ;
		float rArmX;
		float rArmY;
		float rArmZ;
		float lArmX;
		float lArmY;
		float lArmZ;
		float rLegX;
		float rLegZ;
		float lLegX;
		float lLegZ;
		float bodyZ;

		if (p.downed()) {
			headX = -0.42f;
			headY = 0.22f;
			headZ = 0.28f;
			rArmX = -2.84f + c * 0.14f * amp;
			rArmY = -0.15f;
			rArmZ = -1.18f + c * 0.28f * amp;
			lArmX = -2.80f - c * 0.14f * amp;
			lArmY = 0.15f;
			lArmZ = 1.42f - c * 0.28f * amp;
			rLegX = -0.06f + rPush * 0.14f * amp;
			lLegX = -0.04f + lPush * 0.14f * amp;
			rLegZ = 0.18f + rPush * 0.16f * amp;
			lLegZ = -0.14f - lPush * 0.16f * amp;
			bodyZ = c * 0.04f * amp;
		} else if (p.holdingWeapon()) {
			float aimPitch = Math.clamp(pitchRad, -0.35f, 0.35f) * 0.55f;
			float cheekWeld = (p.leftHandWeapon() ? -0.08f : 0.08f) * (1.0f - amp);
			headX = -1.28f + Math.clamp(pitchRad, -0.38f, 0.42f);
			headY = yawRad * 0.22f;
			headZ = -yawRad * 0.85f + cheekWeld;

			// Stationary prone rifle stance (arms lifted parallel above grass, left arm reaching across onto handguard)
			// -> tactical low-crawl cradle (both elbows tucked cleanly above grass carrying rifle diagonally across forearms).
			float primStatX = -3.02f + aimPitch;
			float primStatY = -0.08f;
			float primStatZ = 0.22f;
			float suppStatX = -3.06f + aimPitch;
			float suppStatY = 0.28f;
			float suppStatZ = -0.36f;

			float primMoveX = -2.94f + c * 0.08f;
			float primMoveY = -0.14f + s * 0.08f;
			float primMoveZ = 0.16f + c * 0.14f;
			float suppMoveX = -2.96f - c * 0.10f;
			float suppMoveY = 0.32f + s * 0.08f;
			float suppMoveZ = -0.30f + c * 0.14f;

			float pX = Mth.lerp(amp, primStatX, primMoveX);
			float pY = Mth.lerp(amp, primStatY, primMoveY);
			float pZ = Mth.lerp(amp, primStatZ, primMoveZ);
			float uX = Mth.lerp(amp, suppStatX, suppMoveX);
			float uY = Mth.lerp(amp, suppStatY, suppMoveY);
			float uZ = Mth.lerp(amp, suppStatZ, suppMoveZ);
			if (p.leftHandWeapon()) {
				lArmX = pX;
				lArmY = -pY;
				lArmZ = -pZ;
				rArmX = uX;
				rArmY = -uY;
				rArmZ = -uZ;
			} else {
				rArmX = pX;
				rArmY = pY;
				rArmZ = pZ;
				lArmX = uX;
				lArmY = uY;
				lArmZ = uZ;
			}

			rLegX = Mth.lerp(amp, -0.06f, -0.04f + rPush * 0.20f);
			lLegX = Mth.lerp(amp, -0.06f, -0.04f + lPush * 0.20f);
			rLegZ = Mth.lerp(amp, 0.24f, 0.24f + rPush * 0.34f);
			lLegZ = Mth.lerp(amp, -0.24f, -0.24f - lPush * 0.34f);
			bodyZ = c * 0.05f * amp;
		} else {
			// Unarmed prone: head lifted looking forward, stationary elbow brace -> alternating hand-over-hand army crawl.
			headX = -1.25f + pitchRad;
			headY = yawRad * 0.25f;
			headZ = -yawRad * 0.85f;

			// Reach forward ahead of head (xRot ~ -2.92, zRot ~ -0.10), then pull back toward shoulder (xRot ~ -2.28, zRot ~ -0.72),
			// lifting slightly during forward recovery stroke so hands visibly step hand-over-hand.
			float moveRArmX = -2.62f - c * 0.30f + Math.max(0.0f, s) * 0.22f;
			float moveRArmY = 0.08f - c * 0.20f;
			float moveRArmZ = -0.40f + c * 0.30f - Math.max(0.0f, s) * 0.12f;

			float moveLArmX = -2.62f + c * 0.30f + Math.max(0.0f, -s) * 0.22f;
			float moveLArmY = -0.08f - c * 0.20f;
			float moveLArmZ = 0.40f + c * 0.30f + Math.max(0.0f, -s) * 0.12f;

			rArmX = Mth.lerp(amp, -2.68f, moveRArmX);
			rArmY = Mth.lerp(amp, 0.14f, moveRArmY);
			rArmZ = Mth.lerp(amp, -0.18f, moveRArmZ);
			lArmX = Mth.lerp(amp, -2.68f, moveLArmX);
			lArmY = Mth.lerp(amp, -0.14f, moveLArmY);
			lArmZ = Mth.lerp(amp, 0.18f, moveLArmZ);

			rLegX = Mth.lerp(amp, -0.06f, -0.04f + lPush * 0.22f);
			lLegX = Mth.lerp(amp, -0.06f, -0.04f + rPush * 0.22f);
			rLegZ = Mth.lerp(amp, 0.14f, 0.16f + lPush * 0.36f);
			lLegZ = Mth.lerp(amp, -0.14f, -0.16f - rPush * 0.36f);
			bodyZ = c * 0.07f * amp;
		}

		self.head.xRot = Mth.lerp(t, self.head.xRot, headX);
		self.head.yRot = Mth.lerp(t, self.head.yRot, headY);
		self.head.zRot = Mth.lerp(t, self.head.zRot, headZ);

		self.body.xRot = Mth.lerp(t, self.body.xRot, 0.0f);
		self.body.yRot = Mth.lerp(t, self.body.yRot, 0.0f);
		self.body.zRot = Mth.lerp(t, self.body.zRot, bodyZ);

		self.rightArm.xRot = Mth.lerp(t, self.rightArm.xRot, rArmX);
		self.rightArm.yRot = Mth.lerp(t, self.rightArm.yRot, rArmY);
		self.rightArm.zRot = Mth.lerp(t, self.rightArm.zRot, rArmZ);

		self.leftArm.xRot = Mth.lerp(t, self.leftArm.xRot, lArmX);
		self.leftArm.yRot = Mth.lerp(t, self.leftArm.yRot, lArmY);
		self.leftArm.zRot = Mth.lerp(t, self.leftArm.zRot, lArmZ);

		self.rightLeg.xRot = Mth.lerp(t, self.rightLeg.xRot, rLegX);
		self.rightLeg.yRot = Mth.lerp(t, self.rightLeg.yRot, 0.0f);
		self.rightLeg.zRot = Mth.lerp(t, self.rightLeg.zRot, rLegZ);

		self.leftLeg.xRot = Mth.lerp(t, self.leftLeg.xRot, lLegX);
		self.leftLeg.yRot = Mth.lerp(t, self.leftLeg.yRot, 0.0f);
		self.leftLeg.zRot = Mth.lerp(t, self.leftLeg.zRot, lLegZ);
	}
}
