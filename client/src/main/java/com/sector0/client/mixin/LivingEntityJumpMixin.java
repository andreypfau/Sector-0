package com.sector0.client.mixin;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.input.ParkourController;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.PlayerMovementEvent;
import com.sector0.client.protocol.Sector0Messages.WeaponActionRequest;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.weapon.WeaponClientState;
import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
import net.minecraft.client.Minecraft;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.client.resources.sounds.SimpleSoundInstance;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.SectionPos;
import net.minecraft.util.Mth;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;
import net.minecraft.world.phys.shapes.VoxelShape;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/**
 * Applies Tarkov-style diegetic jump-series fatigue (vertical impulse degradation {@code 1.00x -> 0.86x -> 0.72x},
 * horizontal sprint-jump damping, and exhaustion jump lock) strictly to the local player in Survival/Adventure,
 * freezes local travel while standing in any unloaded chunk (remote UAV camera / post-detach chunk re-stream),
 * and seamlessly converts close-range grounded Space presses against 1-block obstacles into smooth Mantle/Vault parkour.
 */
@Mixin(LivingEntity.class)
public abstract class LivingEntityJumpMixin {
	@Inject(method = "travel(Lnet/minecraft/world/phys/Vec3;)V", at = @At("HEAD"), cancellable = true)
	private void sector0$freezeTravelInUnloadedChunk(Vec3 travelVector, CallbackInfo ci) {
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.player == null || (Object) this != mc.player || mc.level == null) {
			return;
		}
		LocalPlayer player = mc.player;
		if (player.isPassenger() || player.getAbilities().flying || player.isSpectator()) {
			return;
		}
		AABB box = player.getBoundingBox();
		// ClientLevel.hasChunk() unconditionally returns true in MC 26.4; query the chunk source directly!
		int minCx = SectionPos.blockToSectionCoord(Mth.floor(box.minX));
		int maxCx = SectionPos.blockToSectionCoord(Mth.floor(box.maxX));
		int minCz = SectionPos.blockToSectionCoord(Mth.floor(box.minZ));
		int maxCz = SectionPos.blockToSectionCoord(Mth.floor(box.maxZ));
		var chunkSource = mc.level.getChunkSource();
		for (int cx = minCx; cx <= maxCx; cx++) {
			for (int cz = minCz; cz <= maxCz; cz++) {
				if (!chunkSource.hasChunk(cx, cz)) {
					player.setDeltaMovement(Vec3.ZERO);
					player.resetFallDistance();
					ci.cancel();
					return;
				}
			}
		}
	}

	@Inject(method = "jumpFromGround()V", at = @At("HEAD"), cancellable = true)
	private void sector0$gateExhaustedJump(CallbackInfo ci) {
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.player == null || (Object) this != mc.player) {
			return;
		}
		LocalPlayer player = mc.player;
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		ParkourController parkour = Sector0ClientMod.parkourController();
		if (parkour.isActive()) {
			ci.cancel();
			return;
		}
		boolean creativeOrSpec = player.isCreative() || player.isSpectator();
		if (mc.level != null && mc.options != null && player.onGround() && !player.isInWater()
			&& !player.isSpectator()
			&& Sector0ClientMod.worldState().localSeat().isEmpty()
			&& !ws.physics().isRolling()
			&& ws.getLocalStance() != PlayerStance.PRONE
			&& (mc.options.keyUp.isDown() || (player.input != null && player.input.keyPresses.forward()))
			&& parkour.canStart()) {
			SolidBlockQuery solid = (bx, by, bz) -> !mc.level.getBlockState(new BlockPos(bx, by, bz))
				.getCollisionShape(mc.level, new BlockPos(bx, by, bz)).isEmpty();
			ParkourController.ObstacleShapeQuery shapeQuery = new ParkourController.ObstacleShapeQuery() {
				@Override
				public double topHeightM(int bx, int by, int bz) {
					BlockPos bp = new BlockPos(bx, by, bz);
					VoxelShape s = mc.level.getBlockState(bp).getCollisionShape(mc.level, bp);
					return s.isEmpty() ? 0.0 : s.max(Direction.Axis.Y);
				}

				@Override
				public boolean isThinCenteredRail(int bx, int by, int bz) {
					BlockPos bp = new BlockPos(bx, by, bz);
					VoxelShape s = mc.level.getBlockState(bp).getCollisionShape(mc.level, bp);
					if (s.isEmpty()) {
						return false;
					}
					double minX = s.min(Direction.Axis.X);
					double maxX = s.max(Direction.Axis.X);
					double minZ = s.min(Direction.Axis.Z);
					double maxZ = s.max(Direction.Axis.Z);
					double spanX = maxX - minX;
					double spanZ = maxZ - minZ;
					if (spanX <= 0.60 && spanX <= spanZ) {
						double midX = 0.5 * (minX + maxX);
						return midX >= 0.35 && midX <= 0.65;
					}
					if (spanZ <= 0.60) {
						double midZ = 0.5 * (minZ + maxZ);
						return midZ >= 0.35 && midZ <= 0.65;
					}
					return false;
				}
			};
			ParkourController.ProbeResult probe = ParkourController.probeGrounded(
				player.getX(), player.getY(), player.getZ(), player.getYRot(), true, solid, shapeQuery
			);
			Vec3 entryDm = player.getDeltaMovement();
			float entrySpeedMps = (float) (Math.hypot(entryDm.x, entryDm.z) * 20.0);
			if (probe.isValid()
				&& (creativeOrSpec || ws.canLocalParkour(probe.kind().legStaminaCost(), probe.kind().armStaminaCost()))
				&& parkour.start(probe, player.getX(), player.getY(), player.getZ(), ws.totalGearKg(), entrySpeedMps)) {
				ws.consumeLocalParkour(creativeOrSpec, probe.kind().legStaminaCost(), probe.kind().armStaminaCost());
				ws.cancelForParkour();
				if (ws.isCustomizeMode()) {
					ws.setCustomizeMode(false, -1);
					Sector0Network.send(new WeaponActionRequest(WeaponClientState.ACTION_TOGGLE_CUSTOMIZE, (byte) -1));
				}
				int flags = buildJumpMovementFlags(ws);
				byte dxQ = (byte) Math.clamp(Math.round(probe.dirX() * 127.0f), -127, 127);
				byte dzQ = (byte) Math.clamp(Math.round(probe.dirZ() * 127.0f), -127, 127);
				Sector0Network.send(new PlayerMovementEvent(flags, probe.kind().movementEventKind(), dxQ, dzQ));
				var sfx = probe.kind() == ParkourController.MoveKind.VAULT_1B
					? Sector0AudioEngine.PLAYER_VAULT_WHOOSH
					: Sector0AudioEngine.PLAYER_MANTLE_GRAB;
				mc.getSoundManager().play(SimpleSoundInstance.forUI(sfx, 1.0f, 0.82f));
				ci.cancel();
				return;
			}
		}
		if (creativeOrSpec) {
			return;
		}
		if (!ws.canLocalPlayerJump()) {
			ci.cancel();
		}
	}

	private static int buildJumpMovementFlags(WeaponClientState ws) {
		int flags = 0;
		if (ws.isSprintActive()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_SPRINTING;
		}
		if (ws.isTacSprinting()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_TAC_SPRINTING;
		}
		if (ws.isHoldBreathActive()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_HOLD_BREATH;
		}
		if (ws.isAdsActive()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_ADS_HELD;
		}
		if (ws.isLocalMounted()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_MOUNTED;
		}
		return flags;
	}

	@Inject(method = "jumpFromGround()V", at = @At("TAIL"))
	private void sector0$applyJumpSeriesFatigueImpulse(CallbackInfo ci) {
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.player == null || (Object) this != mc.player) {
			return;
		}
		LocalPlayer player = mc.player;
		if (player.isCreative() || player.isSpectator()) {
			return;
		}
		// Guard against MC 26.4 early return when getJumpPower() <= 1e-5 (no actual jump impulse applied).
		if (player.getDeltaMovement().y <= 0.05) {
			return;
		}
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		WeaponClientState.JumpFeedback jump = ws.consumeLocalJump(false);
		if (!jump.allowed()) {
			return;
		}
		if (jump.heightMult() < 0.999f || jump.horizMult() < 0.999f) {
			Vec3 dm = player.getDeltaMovement();
			player.setDeltaMovement(
				dm.x * jump.horizMult(),
				dm.y * jump.heightMult(),
				dm.z * jump.horizMult()
			);
		}
		int flags = 0;
		if (ws.isSprintActive()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_SPRINTING;
		}
		if (ws.isTacSprinting()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_TAC_SPRINTING;
		}
		if (ws.isHoldBreathActive()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_HOLD_BREATH;
		}
		if (ws.isAdsActive()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_ADS_HELD;
		}
		if (ws.isLocalMounted()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_MOUNTED;
		}
		Sector0Network.send(new PlayerMovementEvent(
			flags, Sector0Messages.MOVEMENT_EVENT_JUMP, (byte) 0, (byte) 0
		));
	}
}
