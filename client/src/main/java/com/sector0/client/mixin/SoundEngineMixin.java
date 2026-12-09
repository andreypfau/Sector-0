package com.sector0.client.mixin;

import com.mojang.blaze3d.audio.Listener;
import com.mojang.blaze3d.audio.ListenerTransform;
import com.sector0.client.audio.MedicalAudioController;
import com.sector0.client.audio.OpenAlEfxReverb;
import com.sector0.client.audio.RetardedLoopSound;
import com.sector0.client.audio.RoomAcousticsSolver;
import com.sector0.client.audio.RoomAcousticsSolver.RoomAcoustics;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.audio.Sector0AudioEngine.LowPassFilterAccess;
import com.sector0.client.audio.Sector0AudioEngine.ReverbSendAccess;
import com.sector0.client.render.MedicalShaderBridge;
import com.sector0.client.render.Sector0WorldRenderer.LevelSolidBlockQuery;
import com.sector0.client.uav.UavCameraState;
import java.util.IdentityHashMap;
import java.util.Map;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.client.resources.sounds.SoundInstance;
import net.minecraft.client.sounds.ChannelAccess;
import net.minecraft.client.sounds.SoundEngine;
import net.minecraft.client.sounds.SoundEngineExecutor;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundSource;
import net.minecraft.world.phys.Vec3;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/**
 * Anchors OpenAL's 3D listener to the operator's physical body while viewing a remote UAV feed,
 * drives real-time Adrenaline/Morphine OpenAL low-pass muffling, volume focus ducking, and
 * Morphine pitch warp across world sounds, and pushes per-source OpenAL EFX low-pass filtering
 * onto active 3D {@link RetardedLoopSound} UAV propulsion loops (combining both via {@code Math.min}).
 */
@Mixin(SoundEngine.class)
public abstract class SoundEngineMixin {
	@Shadow
	private boolean loaded;

	@Shadow
	@Final
	private Listener listener;

	@Shadow
	@Final
	private SoundEngineExecutor executor;

	@Shadow
	@Final
	private Map<SoundInstance, ChannelAccess.ChannelHandle> instanceToChannel;

	@Shadow
	private float calculateVolume(SoundInstance soundInstance) {
		throw new AssertionError();
	}

	@Shadow
	private float calculatePitch(SoundInstance soundInstance) {
		throw new AssertionError();
	}

	@Unique
	private boolean sector0$wasDrugAudioActive;

	@Unique
	private boolean sector0$wasWorldLowPassActive;

	@Unique
	private int sector0$roomProbeTick;

	@Unique
	private RoomAcoustics sector0$listenerRoom = RoomAcoustics.OPEN_AIR;

	@Unique
	private ClientLevel sector0$cachedSolidLevel;

	@Unique
	private LevelSolidBlockQuery sector0$cachedSolidQuery;

	@Unique
	private final Map<SoundInstance, float[]> sector0$lastPushedFilter = new IdentityHashMap<>();

	@Unique
	private LevelSolidBlockQuery sector0$solidQueryFor(ClientLevel level) {
		if (level == null) {
			this.sector0$cachedSolidLevel = null;
			this.sector0$cachedSolidQuery = null;
			return null;
		}
		if (this.sector0$cachedSolidLevel != level || this.sector0$cachedSolidQuery == null) {
			this.sector0$cachedSolidLevel = level;
			this.sector0$cachedSolidQuery = new LevelSolidBlockQuery(level);
		}
		return this.sector0$cachedSolidQuery;
	}

	@Unique
	private static Vec3 sector0$listenerPos(Minecraft mc) {
		if (mc == null) {
			return null;
		}
		if (UavCameraState.shared().isActive() && mc.player != null) {
			return mc.player.getEyePosition();
		}
		if (mc.gameRenderer != null && mc.gameRenderer.mainCamera() != null && mc.gameRenderer.mainCamera().isInitialized()) {
			return mc.gameRenderer.mainCamera().position();
		}
		return mc.player != null ? mc.player.getEyePosition() : null;
	}

	@Unique
	private static double sector0$distanceToListener(SoundInstance sound, Vec3 listener) {
		if (sound == null || sound.isRelative() || listener == null) {
			return 0.0;
		}
		double dx = sound.getX() - listener.x;
		double dy = sound.getY() - listener.y;
		double dz = sound.getZ() - listener.z;
		return Math.sqrt(dx * dx + dy * dy + dz * dz);
	}

	@Inject(method = "destroy()V", at = @At("HEAD"))
	private void sector0$cleanupEfxOnDestroy(CallbackInfo ci) {
		this.sector0$listenerRoom = RoomAcoustics.OPEN_AIR;
		this.sector0$cachedSolidLevel = null;
		this.sector0$cachedSolidQuery = null;
		this.sector0$lastPushedFilter.clear();
		// Wait synchronously (bounded) BEFORE SoundEngine.stopAll()/executor.shutDown() drops pending tasks!
		// SoundEngine.reload() calls destroy() internally, so hooking destroy() alone covers both cleanly.
		if (this.loaded && this.executor != null) {
			CountDownLatch done = new CountDownLatch(1);
			this.executor.execute(() -> {
				try {
					OpenAlEfxReverb.destroyOnAudioThread();
				} finally {
					done.countDown();
				}
			});
			try {
				done.await(200L, TimeUnit.MILLISECONDS);
			} catch (InterruptedException ignored) {
				Thread.currentThread().interrupt();
			}
		}
		OpenAlEfxReverb.forceResetState();
	}

	@Unique
	private static boolean sector0$shouldApplyDrugAudio(SoundInstance sound) {
		if (sound == null) {
			return false;
		}
		SoundSource src = sound.getSource();
		if (src == SoundSource.MASTER || src == SoundSource.UI) {
			return false;
		}
		Identifier id = sound.getIdentifier();
		if (id == null) {
			return true;
		}
		String path = id.getPath();
		return !path.startsWith("med.") && !path.equals("audio.tinnitus_mild") && !path.equals("abrams.concussion_ring");
	}

	@Unique
	private static float sector0$retardedLowPassOrOne(SoundInstance sound) {
		if (sound instanceof RetardedLoopSound retarded && !retarded.isRelative() && !retarded.isStopped()) {
			return retarded.lowPassGainHf();
		}
		return 1.0f;
	}

	@Inject(method = "updateSource(Lnet/minecraft/client/Camera;)V", at = @At("HEAD"), cancellable = true)
	private void sector0$anchorListenerToOperatorBodyInUavCam(Camera camera, CallbackInfo ci) {
		if (!this.loaded || camera == null || !camera.isInitialized() || !UavCameraState.shared().isActive()) {
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		LocalPlayer player = mc != null ? mc.player : null;
		if (player == null) {
			return;
		}
		float partialTick = camera.getCameraEntityPartialTicks(mc.getDeltaTracker());
		Vec3 bodyEyePos = player.getEyePosition(partialTick);
		Vec3 bodyForward = player.getViewVector(partialTick);
		Vec3 bodyUp = player.getUpVector(partialTick);
		ListenerTransform bodyTransform = new ListenerTransform(bodyEyePos, bodyForward, bodyUp);
		this.executor.execute(() -> this.listener.setTransform(bodyTransform));
		ci.cancel();
	}

	@Inject(method = "calculateVolume(Lnet/minecraft/client/resources/sounds/SoundInstance;)F", at = @At("RETURN"), cancellable = true)
	private void sector0$applyDrugVolumeMuffle(SoundInstance sound, CallbackInfoReturnable<Float> cir) {
		if (!sector0$shouldApplyDrugAudio(sound)) {
			return;
		}
		float adren = MedicalShaderBridge.adrenalineIntensity01();
		float morph = MedicalShaderBridge.morphineIntensity01();
		if (adren <= 0.01f && morph <= 0.01f) {
			return;
		}
		float mult = MedicalAudioController.computeDrugVolumeMultiplier(adren, morph);
		cir.setReturnValue(Math.clamp(cir.getReturnValueF() * mult, 0.0f, 1.0f));
	}

	@Inject(method = "calculatePitch(Lnet/minecraft/client/resources/sounds/SoundInstance;)F", at = @At("RETURN"), cancellable = true)
	private void sector0$applyDrugPitchWarp(SoundInstance sound, CallbackInfoReturnable<Float> cir) {
		if (!sector0$shouldApplyDrugAudio(sound)) {
			return;
		}
		float adren = MedicalShaderBridge.adrenalineIntensity01();
		float morph = MedicalShaderBridge.morphineIntensity01();
		if (adren <= 0.05f && morph <= 0.05f) {
			return;
		}
		float tSec = (float) ((System.nanoTime() & 0x3FFF_FFFF_FFFFL) * 1e-9);
		float mult = MedicalAudioController.computeDrugPitchMultiplier(adren, morph, tSec);
		if (Math.abs(mult - 1.0f) > 1e-4f) {
			cir.setReturnValue(Math.clamp(cir.getReturnValueF() * mult, 0.5f, 2.0f));
		}
	}

	@Inject(
		method = "play(Lnet/minecraft/client/resources/sounds/SoundInstance;)Lnet/minecraft/client/sounds/SoundEngine$PlayResult;",
		at = @At("RETURN")
	)
	private void sector0$applyInitialFiltersOnPlay(SoundInstance sound, CallbackInfoReturnable<SoundEngine.PlayResult> cir) {
		if (!this.loaded || cir.getReturnValue() == SoundEngine.PlayResult.NOT_STARTED || sound == null) {
			return;
		}
		boolean isRetarded3d = sound instanceof RetardedLoopSound retarded && !retarded.isRelative();
		boolean worldFilterEligible = sector0$shouldApplyDrugAudio(sound);
		Identifier soundId = sound.getIdentifier();
		boolean ownCloseRifle = RoomAcousticsSolver.isOwnCloseRifleShot(soundId, sound.isRelative());
		boolean reverbEligible = RoomAcousticsSolver.shouldApplyIndoorReverb(soundId);
		Minecraft mc = Minecraft.getInstance();
		Vec3 listenerPos = sector0$listenerPos(mc);
		double distM = sector0$distanceToListener(sound, listenerPos);
		float airGainHf = (reverbEligible && !sound.isRelative())
			? RoomAcousticsSolver.computeDistanceAirAbsorptionGainHf(distM)
			: 1.0f;

		float sourceEnc = this.sector0$listenerRoom.enclosure01();
		if (reverbEligible && !sound.isRelative() && distM > 4.0 && distM < 96.0 && mc != null && mc.level != null) {
			LevelSolidBlockQuery sq = sector0$solidQueryFor(mc.level);
			if (sq != null) {
				sourceEnc = RoomAcousticsSolver.probeQuickEnclosure01(sound.getX(), sound.getY(), sound.getZ(), sq);
			}
		}
		float wetSendGain = reverbEligible
			? RoomAcousticsSolver.computeWetSendGain(this.sector0$listenerRoom.enclosure01(), sourceEnc, distM, sound.isRelative())
			: 0.0f;
		float wetSendHf = Math.clamp(0.55f + 0.40f * this.sector0$listenerRoom.reflectivity01(), 0.45f, 0.95f) * airGainHf;

		float adren = worldFilterEligible ? MedicalShaderBridge.adrenalineIntensity01() : 0.0f;
		float morph = worldFilterEligible ? MedicalShaderBridge.morphineIntensity01() : 0.0f;
		boolean drugActive = worldFilterEligible && (adren > 0.01f || morph > 0.01f);
		float worldGainHf = worldFilterEligible
			? (ownCloseRifle ? Sector0AudioEngine.computeWorldLowPassGainHfForOwnShot() : Sector0AudioEngine.computeWorldLowPassGainHf())
			: 1.0f;
		float directGainHf = Math.min(worldGainHf, airGainHf);
		boolean worldLowPassActive = directGainHf < 0.995f;
		if (!isRetarded3d && !drugActive && !worldLowPassActive && wetSendGain <= 0.01f) {
			return;
		}
		ChannelAccess.ChannelHandle handle = this.instanceToChannel.get(sound);
		if (handle == null || handle.isStopped()) {
			return;
		}
		float uavGainHf = isRetarded3d ? sector0$retardedLowPassOrOne(sound) : 1.0f;
		float combinedGainHf = Math.min(directGainHf, uavGainHf);
		if (drugActive) {
			float targetVol = this.calculateVolume(sound);
			handle.execute(channel -> {
				if (channel instanceof LowPassFilterAccess lpf) {
					lpf.sector0$setLowPass(combinedGainHf);
				}
				if (wetSendGain > 0.01f && channel instanceof ReverbSendAccess rev) {
					rev.sector0$setReverbSend(wetSendGain, wetSendHf);
				}
				channel.setVolume(targetVol);
			});
		} else {
			handle.execute(channel -> {
				if (channel instanceof LowPassFilterAccess lpf) {
					lpf.sector0$setLowPass(combinedGainHf);
				}
				if (wetSendGain > 0.01f && channel instanceof ReverbSendAccess rev) {
					rev.sector0$setReverbSend(wetSendGain, wetSendHf);
				}
			});
		}
	}

	@Inject(method = "tickInGameSound()V", at = @At("TAIL"))
	private void sector0$updateLiveAudioFilters(CallbackInfo ci) {
		if (!this.loaded) {
			return;
		}
		// Probe listener voxel room acoustics at ~6.6 Hz (every 3 ticks) and update the single shared EFX slot.
		Minecraft mc = Minecraft.getInstance();
		ClientLevel level = mc != null ? mc.level : null;
		Vec3 listenerPos = sector0$listenerPos(mc);
		if (level != null && listenerPos != null && (++this.sector0$roomProbeTick % 3 == 0)) {
			LevelSolidBlockQuery solidQ = sector0$solidQueryFor(level);
			BlockPos.MutableBlockPos mpos = new BlockPos.MutableBlockPos();
			RoomAcoustics raw = RoomAcousticsSolver.probeRoom(
				listenerPos.x, listenerPos.y, listenerPos.z,
				solidQ,
				(bx, by, bz) -> {
					mpos.set(bx, by, bz);
					return RoomAcousticsSolver.classifyBlockReflectivity(level.getBlockState(mpos).getBlock().getDescriptionId());
				}
			);
			this.sector0$listenerRoom = this.sector0$listenerRoom.lerp(raw, 0.45f);
			OpenAlEfxReverb.setLatestListenerRoom(this.sector0$listenerRoom);
			RoomAcoustics snapshot = this.sector0$listenerRoom;
			this.executor.execute(() -> OpenAlEfxReverb.updateListenerReverbOnAudioThread(snapshot));
		} else if (level == null && this.sector0$listenerRoom.enclosure01() > 0.01f) {
			this.sector0$listenerRoom = RoomAcoustics.OPEN_AIR;
			OpenAlEfxReverb.setLatestListenerRoom(RoomAcoustics.OPEN_AIR);
			this.executor.execute(() -> OpenAlEfxReverb.updateListenerReverbOnAudioThread(RoomAcoustics.OPEN_AIR));
		}
		if (this.instanceToChannel.isEmpty()) {
			this.sector0$lastPushedFilter.clear();
			return;
		}
		this.sector0$lastPushedFilter.keySet().removeIf(k -> !this.instanceToChannel.containsKey(k));
		float adren = MedicalShaderBridge.adrenalineIntensity01();
		float morph = MedicalShaderBridge.morphineIntensity01();
		boolean drugActive = adren > 0.01f || morph > 0.01f;
		boolean drugChangedOrActive = drugActive || this.sector0$wasDrugAudioActive;
		this.sector0$wasDrugAudioActive = drugActive;
		float worldGainHf = Sector0AudioEngine.computeWorldLowPassGainHf();
		float ownShotWorldGainHf = Sector0AudioEngine.computeWorldLowPassGainHfForOwnShot();
		boolean worldFilterActive = drugActive || worldGainHf < 0.995f;
		boolean filterChangedOrActive = worldFilterActive || this.sector0$wasWorldLowPassActive;
		this.sector0$wasWorldLowPassActive = worldFilterActive;
		float listenerEnc = this.sector0$listenerRoom.enclosure01();
		float wetHfBase = Math.clamp(0.55f + 0.40f * this.sector0$listenerRoom.reflectivity01(), 0.45f, 0.95f);

		for (Map.Entry<SoundInstance, ChannelAccess.ChannelHandle> entry : this.instanceToChannel.entrySet()) {
			SoundInstance sound = entry.getKey();
			ChannelAccess.ChannelHandle handle = entry.getValue();
			if (handle == null || handle.isStopped() || sound == null || sound.getSound() == null) {
				continue;
			}
			boolean isRetarded3d = sound instanceof RetardedLoopSound retarded && !retarded.isRelative() && !retarded.isStopped();
			boolean reverbEligible3d = !sound.isRelative() && listenerPos != null
				&& RoomAcousticsSolver.shouldApplyIndoorReverb(sound.getIdentifier());
			boolean applyWorldFilter = filterChangedOrActive && sector0$shouldApplyDrugAudio(sound);
			if (!isRetarded3d && !applyWorldFilter && !reverbEligible3d) {
				continue;
			}
			float uavGainHf = isRetarded3d ? sector0$retardedLowPassOrOne(sound) : 1.0f;
			float perSoundWorldHf = 1.0f;
			if (applyWorldFilter) {
				perSoundWorldHf = RoomAcousticsSolver.isOwnCloseRifleShot(sound.getIdentifier(), sound.isRelative())
					? ownShotWorldGainHf
					: worldGainHf;
			}
			float wetSendGain = 0.0f;
			float wetSendHf = wetHfBase;
			if (reverbEligible3d) {
				double distM = sector0$distanceToListener(sound, listenerPos);
				float airHf = RoomAcousticsSolver.computeDistanceAirAbsorptionGainHf(distM);
				perSoundWorldHf = Math.min(perSoundWorldHf, airHf);
				wetSendGain = RoomAcousticsSolver.computeWetSendGain(listenerEnc, listenerEnc, distM, false);
				wetSendHf = wetHfBase * airHf;
			}
			float combinedGainHf = Math.min(perSoundWorldHf, uavGainHf);
			float[] prev = this.sector0$lastPushedFilter.get(sound);
			boolean changed = prev == null
				|| Math.abs(combinedGainHf - prev[0]) > 0.01f
				|| Math.abs(wetSendGain - prev[1]) > 0.015f
				|| (applyWorldFilter && drugChangedOrActive);
			if (!changed) {
				continue;
			}
			if (prev == null) {
				this.sector0$lastPushedFilter.put(sound, new float[] {combinedGainHf, wetSendGain});
			} else {
				prev[0] = combinedGainHf;
				prev[1] = wetSendGain;
			}
			final float finalGainHf = combinedGainHf;
			final float finalWetGain = wetSendGain;
			final float finalWetHf = wetSendHf;
			final boolean updateReverb = reverbEligible3d;
			if (applyWorldFilter && drugChangedOrActive) {
				float targetVol = this.calculateVolume(sound);
				float targetPitch = this.calculatePitch(sound);
				handle.execute(channel -> {
					if (channel instanceof LowPassFilterAccess lpf) {
						lpf.sector0$setLowPass(finalGainHf);
					}
					if (updateReverb && channel instanceof ReverbSendAccess rev) {
						rev.sector0$setReverbSend(finalWetGain, finalWetHf);
					}
					channel.setVolume(targetVol);
					channel.setPitch(targetPitch);
				});
			} else {
				handle.execute(channel -> {
					if (channel instanceof LowPassFilterAccess lpf) {
						lpf.sector0$setLowPass(finalGainHf);
					}
					if (updateReverb && channel instanceof ReverbSendAccess rev) {
						rev.sector0$setReverbSend(finalWetGain, finalWetHf);
					}
				});
			}
		}
	}
}
