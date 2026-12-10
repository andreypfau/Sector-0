package com.sector0.client.mixin;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.weapon.WeaponClientState;
import net.minecraft.client.renderer.SectionOcclusionGraph;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.state.level.ChunkLoadingRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/**
 * Prevents forward terrain chunks from being culled and visibly popping out during a 360-degree
 * 1st-person combat roll camera flip: keeps the pre-roll visible chunk graph frozen while rolling
 * and forces an immediate graph refresh the frame the roll finishes.
 */
@Mixin(SectionOcclusionGraph.class)
public abstract class SectionOcclusionGraphMixin {
	@Shadow
	public abstract void invalidate();

	@Unique
	private boolean sector0$wasRolling;
	@Unique
	private int sector0$postRollRefreshFrames;

	@Inject(method = "invalidateIfNeeded", at = @At("HEAD"), cancellable = true)
	private void sector0$freezeInvalidationDuringRoll(CameraRenderState camera, int renderDistance, CallbackInfo ci) {
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		if (ws != null && ws.physics().isRolling()) {
			this.sector0$wasRolling = true;
			this.sector0$postRollRefreshFrames = 4;
			ci.cancel();
		}
	}

	@Inject(method = "update", at = @At("HEAD"), cancellable = true)
	private void sector0$preserveForwardChunksDuringRoll(
		CameraRenderState camera,
		int renderDistance,
		ChunkLoadingRenderState chunkLoading,
		CallbackInfo ci
	) {
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		if (ws != null && ws.physics().isRolling()) {
			this.sector0$wasRolling = true;
			this.sector0$postRollRefreshFrames = 4;
			ci.cancel();
			return;
		}
		if (this.sector0$wasRolling || this.sector0$postRollRefreshFrames > 0) {
			this.sector0$wasRolling = false;
			this.sector0$postRollRefreshFrames = Math.max(0, this.sector0$postRollRefreshFrames - 1);
			this.invalidate();
		}
	}
}
