package com.sector0.client.audio;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.render.MedicalShaderBridge;
import com.sector0.client.state.ClientWorldState;
import java.util.List;
import net.minecraft.client.Minecraft;
import net.minecraft.client.resources.sounds.SimpleSoundInstance;
import net.minecraft.client.sounds.SoundManager;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundEvent;

/**
 * Physiological &amp; tactile medical audio controller: scales heartbeat cadence ({@code 65..145 BPM}),
 * triggers Russian groans, stomach coughs, nausea/vomit retches, limp step grunts, heavy breathing,
 * and plays all 19 tactile procedure &amp; provision SFX cues.
 */
public final class MedicalAudioController {
	public static final SoundEvent VOICE_PAIN_GROAN = soundEvent("med.voice.pain_groan");
	public static final SoundEvent VOICE_COUGH_STOMACH = soundEvent("med.voice.cough_stomach");
	public static final SoundEvent VOICE_VOMIT_RETCH = soundEvent("med.voice.vomit_retch");
	public static final SoundEvent VOICE_LIMP_GRUNT = soundEvent("med.voice.limp_step_grunt");
	public static final SoundEvent VOICE_HEARTBEAT = soundEvent("med.voice.heartbeat_loop");
	public static final SoundEvent VOICE_HEAVY_BREATH = soundEvent("med.voice.heavy_breath_loop");

	public static final SoundEvent FX_PLASTER_PEEL = soundEvent("med.fx.plaster_peel");
	public static final SoundEvent FX_PLASTER_STICK = soundEvent("med.fx.plaster_stick");
	public static final SoundEvent FX_BANDAGE_TEAR = soundEvent("med.fx.bandage_tear");
	public static final SoundEvent FX_BANDAGE_WRAP = soundEvent("med.fx.bandage_wrap_step");
	public static final SoundEvent FX_TOURNIQUET_RATCHET = soundEvent("med.fx.tourniquet_ratchet");
	public static final SoundEvent FX_TOURNIQUET_LOCK = soundEvent("med.fx.tourniquet_lock");
	public static final SoundEvent FX_SPLINT_VELCRO = soundEvent("med.fx.splint_velcro");
	public static final SoundEvent FX_IFAK_ZIP = soundEvent("med.fx.ifak_zip");
	public static final SoundEvent FX_CMS_FORCEPS = soundEvent("med.fx.cms_forceps_pull");
	public static final SoundEvent FX_CMS_STAPLE = soundEvent("med.fx.cms_staple_click");
	public static final SoundEvent FX_BLISTER_POP = soundEvent("med.fx.blister_pop");
	public static final SoundEvent FX_PILL_SWALLOW = soundEvent("med.fx.pill_swallow");
	public static final SoundEvent FX_SYRINGE_DIAL = soundEvent("med.fx.syringe_dial_tick");
	public static final SoundEvent FX_SYRINGE_CAP_POP = soundEvent("med.fx.syringe_cap_pop");
	public static final SoundEvent FX_SYRINGE_INJECT = soundEvent("med.fx.syringe_inject");
	public static final SoundEvent FX_CANTEEN_OPEN = soundEvent("med.fx.canteen_open");
	public static final SoundEvent FX_DRINK_SIP = soundEvent("med.fx.drink_sip");
	public static final SoundEvent FX_MRE_TEAR = soundEvent("med.fx.mre_tear");
	public static final SoundEvent FX_CAN_POP = soundEvent("med.fx.can_pop");
	public static final SoundEvent FX_EAT_BITE = soundEvent("med.fx.eat_bite");

	public static final List<String> ALL_MED_SOUND_EVENT_KEYS = List.of(
		"med.voice.pain_groan",
		"med.voice.cough_stomach",
		"med.voice.vomit_retch",
		"med.voice.limp_step_grunt",
		"med.voice.heartbeat_loop",
		"med.voice.heavy_breath_loop",
		"med.fx.plaster_peel",
		"med.fx.plaster_stick",
		"med.fx.bandage_tear",
		"med.fx.bandage_wrap_step",
		"med.fx.tourniquet_ratchet",
		"med.fx.tourniquet_lock",
		"med.fx.splint_velcro",
		"med.fx.ifak_zip",
		"med.fx.cms_forceps_pull",
		"med.fx.cms_staple_click",
		"med.fx.blister_pop",
		"med.fx.pill_swallow",
		"med.fx.syringe_dial_tick",
		"med.fx.syringe_cap_pop",
		"med.fx.syringe_inject",
		"med.fx.canteen_open",
		"med.fx.drink_sip",
		"med.fx.mre_tear",
		"med.fx.can_pop",
		"med.fx.eat_bite"
	);

	private int lastVomitSeq;
	private int lastCoughSeq;
	private float heartbeatTimerS;
	private float breathTimerS;
	private float groanTimerS;
	private float groanCooldownS;
	private float prevEffectivePain01;
	private float limpGruntTimerS;
	private int groanVariationSeq;
	// Shared single-voice lockout so breathing, pain groans, limp grunts, and server 0x3A vocals never overlap.
	private static volatile long localVocalBusyUntilMs;

	public static boolean isLocalVocalBusy(long nowMs) {
		return nowMs < localVocalBusyUntilMs;
	}

	public static void markLocalVocalPlayed(long nowMs, long lockDurationMs) {
		long until = nowMs + Math.max(0L, lockDurationMs);
		if (until > localVocalBusyUntilMs) {
			localVocalBusyUntilMs = until;
		}
	}

	public static float computeHeartbeatBpm(float totalHp, float maxHp, float pain01, float adrenalineS) {
		float safeMax = (Float.isFinite(maxHp) && maxHp > 1.0f) ? maxHp : 440.0f;
		float safeHp = Float.isFinite(totalHp) ? Math.clamp(totalHp, 0.0f, safeMax) : safeMax;
		float safePain = Float.isFinite(pain01) ? Math.clamp(pain01, 0.0f, 1.0f) : 0.0f;
		float safeAdren = Float.isFinite(adrenalineS) ? Math.max(0.0f, adrenalineS) : 0.0f;

		float missingFrac = 1.0f - (safeHp / safeMax);
		float bpm = 65.0f + missingFrac * 52.0f + safePain * 18.0f;
		if (safeAdren > 0.0f) {
			float adrenBpm = 116.0f + missingFrac * 20.0f + safePain * 10.0f;
			bpm = Math.max(bpm + 28.0f, adrenBpm);
		}
		return Math.clamp(bpm, 65.0f, 145.0f);
	}

	/**
	 * World sound volume gain under Adrenaline ({@code 1.0 -> 0.70}) and Morphine ({@code 1.0 -> 0.72}).
	 */
	public static float computeDrugVolumeMultiplier(float adren01, float morph01) {
		float a = Float.isFinite(adren01) ? Math.clamp(adren01, 0.0f, 1.0f) : 0.0f;
		float m = Float.isFinite(morph01) ? Math.clamp(morph01, 0.0f, 1.0f) : 0.0f;
		if (a <= 0.01f && m <= 0.01f) {
			return 1.0f;
		}
		return Math.clamp((1.0f - 0.30f * a) * (1.0f - 0.28f * m), 0.45f, 1.0f);
	}

	/**
	 * World sound pitch warp: slow woozy downward drift under Morphine, taut micro-shift under Adrenaline.
	 */
	public static float computeDrugPitchMultiplier(float adren01, float morph01, float timeSec) {
		float a = Float.isFinite(adren01) ? Math.clamp(adren01, 0.0f, 1.0f) : 0.0f;
		float m = Float.isFinite(morph01) ? Math.clamp(morph01, 0.0f, 1.0f) : 0.0f;
		float safeT = Float.isFinite(timeSec) ? timeSec : 0.0f;
		if (m > 0.05f) {
			float drift = (float) Math.sin(safeT * 1.35) * 0.045f * m;
			return Math.clamp(1.0f - 0.16f * m + drift, 0.5f, 2.0f);
		}
		if (a > 0.05f) {
			return Math.clamp(1.0f - 0.03f * a, 0.5f, 2.0f);
		}
		return 1.0f;
	}

	/**
	 * OpenAL EFX {@code AL_LOWPASS_GAINHF} target: {@code 1.0 -> 0.44} under Adrenaline,
	 * {@code 1.0 -> 0.22} under Morphine, returning {@code 1.0} when inactive.
	 */
	public static float computeDrugLowPassGainHf(float adren01, float morph01) {
		float a = Float.isFinite(adren01) ? Math.clamp(adren01, 0.0f, 1.0f) : 0.0f;
		float m = Float.isFinite(morph01) ? Math.clamp(morph01, 0.0f, 1.0f) : 0.0f;
		if (a <= 0.01f && m <= 0.01f) {
			return 1.0f;
		}
		float adrenHf = 1.0f - 0.56f * a;
		float morphHf = 1.0f - 0.78f * m;
		return Math.clamp(Math.min(adrenHf, morphHf), 0.15f, 1.0f);
	}

	public static void playTactileFx(SoundEvent event, float volume, float pitch) {
		if (event == null) {
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		if (mc == null) {
			return;
		}
		SoundManager sm = mc.getSoundManager();
		if (sm != null) {
			sm.play(SimpleSoundInstance.forUI(event, Math.clamp(pitch, 0.6f, 1.5f), Math.clamp(volume, 0.05f, 1.0f)));
		}
	}

	public void tick(Minecraft client, ClientWorldState worldState, float worldDuckGain) {
		if (client == null || client.player == null || worldState == null) {
			return;
		}
		MedicalDetailedState det = worldState.localDetailedMedical().orElse(null);
		MedicalShaderBridge.stepDrugRampsIfStale(det, 0.05f);
		if (det == null || det.lifeState() == LifeStateKind.DEAD) {
			return;
		}
		float dt = 0.05f;
		float duck = Math.clamp(Float.isFinite(worldDuckGain) ? worldDuckGain : 1.0f, 0.25f, 1.0f);
		long nowMs = System.currentTimeMillis();

		// 1) Discrete server-driven cough & vomit episodes (highest vocal priority; locks shared local voice channel)
		if (det.vomitEventSeq() != lastVomitSeq) {
			if (lastVomitSeq != 0) {
				playTactileFx(VOICE_VOMIT_RETCH, 0.85f * duck, 1.0f);
				markLocalVocalPlayed(nowMs, 2400L);
				breathTimerS = 0.0f;
				groanTimerS = 0.0f;
				limpGruntTimerS = 0.0f;
			}
			lastVomitSeq = det.vomitEventSeq();
		}
		if (det.coughEventSeq() != lastCoughSeq) {
			if (lastCoughSeq != 0 && !isLocalVocalBusy(nowMs)) {
				playTactileFx(VOICE_COUGH_STOMACH, 0.72f * duck, 1.0f);
				markLocalVocalPlayed(nowMs, 2200L);
				breathTimerS = 0.0f;
				groanTimerS = 0.0f;
				limpGruntTimerS = 0.0f;
			}
			lastCoughSeq = det.coughEventSeq();
		}

		// 2) Heartbeat cadence when total HP < 70%, sharp pain, adrenaline active, or Downed
		float totalHp = MedicalClientState.totalHp(det.zones());
		float maxHp = MedicalClientState.totalMaxHp(det.zones());
		float hpFrac = totalHp / Math.max(1.0f, maxHp);
		float pain = Float.isFinite(det.effectivePain01()) ? Math.clamp(det.effectivePain01(), 0.0f, 1.0f) : 0.0f;
		boolean adrenActive = det.adrenalineS() > 0.0f;
		boolean morphineActive = det.painkillerS() > 0.0f
			&& det.painkillerStrength() >= MedicalShaderBridge.MORPHINE_STRENGTH_THRESHOLD;
		if (hpFrac < 0.70f || pain >= 0.38f || adrenActive || det.lifeState() == LifeStateKind.DOWNED) {
			float bpm = computeHeartbeatBpm(totalHp, maxHp, pain, det.adrenalineS());
			float intervalS = adrenActive
				? Math.max(0.46f, 60.0f / bpm)
				: Math.max(0.42f, 60.0f / bpm * 2.0f);
			heartbeatTimerS += dt;
			if (heartbeatTimerS >= intervalS) {
				heartbeatTimerS = 0.0f;
				float vol = adrenActive
					? Math.clamp(0.72f + (1.0f - hpFrac) * 0.14f + pain * 0.08f, 0.72f, 0.90f)
					: Math.clamp((1.0f - hpFrac) * 0.72f + pain * 0.34f, 0.22f, 0.88f);
				float pitch = Math.clamp(0.85f + (bpm - 65.0f) / 160.0f, 0.85f, 1.35f);
				playTactileFx(VOICE_HEARTBEAT, vol, pitch);
			}
		} else {
			heartbeatTimerS = 0.0f;
		}

		// 3) Single-voice local vocal arbitration: pain spike > limp step > periodic pain groan > heavy breathing.
		// Strictly ONE vocal stream may sound at a time (never breathing + groaning or two overlapping voices).
		var ws = Sector0ClientMod.weaponClientState();
		boolean serverExertionActive = ws != null && !ws.isStaminaCreativeExempt()
			&& (ws.isLegExhausted() || ws.legStamina01() < 0.38f);
		boolean pkSuppressed = det.painkillerStrength() >= 0.70f || det.adrenalineS() > 0.0f;
		boolean walkingOnBrokenLeg = det.limpMode() > 0 && !pkSuppressed
			&& client.player.walkAnimation.speed(1.0f) > 0.15f;

		groanCooldownS = Math.max(0.0f, groanCooldownS - dt);
		boolean painSpiked = pain >= 0.18f && (pain - prevEffectivePain01) >= 0.12f;
		boolean vocalPlayedThisTick = false;

		if (painSpiked && groanCooldownS <= 0.0f && !isLocalVocalBusy(nowMs)) {
			groanCooldownS = 2.6f;
			groanTimerS = 0.0f;
			breathTimerS = 0.0f;
			limpGruntTimerS = 0.0f;
			float pitch = 0.96f + ((groanVariationSeq++ % 3) * 0.04f);
			float vol = Math.clamp((0.72f + pain * 0.28f) * duck, 0.62f, 1.0f);
			playTactileFx(VOICE_PAIN_GROAN, vol, pitch);
			markLocalVocalPlayed(nowMs, 2500L);
			vocalPlayedThisTick = true;
		} else if (walkingOnBrokenLeg) {
			// Walking on a broken leg uses limp grunts exclusively (suppressing simultaneous pain groan & heavy breath).
			groanTimerS = 0.0f;
			breathTimerS = 0.0f;
			limpGruntTimerS += dt;
			if (limpGruntTimerS >= 2.6f && !isLocalVocalBusy(nowMs)) {
				limpGruntTimerS = 0.0f;
				playTactileFx(VOICE_LIMP_GRUNT, 0.74f * duck, 1.0f);
				markLocalVocalPlayed(nowMs, 2400L);
				vocalPlayedThisTick = true;
			}
		} else {
			limpGruntTimerS = 0.0f;
			if (pain >= 0.20f) {
				float interval = Math.clamp(7.2f - pain * 3.4f, 3.6f, 6.4f);
				if (prevEffectivePain01 < 0.20f && groanCooldownS <= 0.0f) {
					groanTimerS = Math.max(groanTimerS, interval - 1.4f);
				}
				groanTimerS += dt;
				if (groanTimerS >= interval && groanCooldownS <= 0.0f && !isLocalVocalBusy(nowMs)) {
					groanTimerS = 0.0f;
					groanCooldownS = 2.6f;
					breathTimerS = 0.0f;
					float pitch = 0.96f + ((groanVariationSeq++ % 3) * 0.04f);
					float vol = Math.clamp((0.64f + pain * 0.34f) * duck, 0.56f, 0.98f);
					playTactileFx(VOICE_PAIN_GROAN, vol, pitch);
					markLocalVocalPlayed(nowMs, 2600L);
					vocalPlayedThisTick = true;
				}
			} else {
				groanTimerS = 0.0f;
			}
		}
		prevEffectivePain01 = pain;

		if (!vocalPlayedThisTick && !walkingOnBrokenLeg && !isLocalVocalBusy(nowMs)) {
			if (!serverExertionActive && (hpFrac < 0.65f || pain >= 0.35f || det.energy() < 25.0f || det.hydration() < 25.0f)) {
				breathTimerS += dt;
				float breathInterval = Math.clamp(3.6f - pain * 0.6f, 2.8f, 3.6f);
				if (breathTimerS >= breathInterval) {
					breathTimerS = 0.0f;
					float bVol = Math.clamp((0.46f + pain * 0.24f + (1.0f - hpFrac) * 0.20f) * duck, 0.42f, 0.84f);
					playTactileFx(VOICE_HEAVY_BREATH, bVol, morphineActive && !adrenActive ? 0.86f : 1.0f);
					markLocalVocalPlayed(nowMs, 2500L);
				}
			} else if (morphineActive && !adrenActive) {
				breathTimerS += dt;
				if (breathTimerS >= 5.2f) {
					breathTimerS = 0.0f;
					playTactileFx(VOICE_HEAVY_BREATH, 0.26f * duck, 0.78f);
					markLocalVocalPlayed(nowMs, 2500L);
				}
			} else {
				breathTimerS = 0.0f;
			}
		}
	}

	public void clear() {
		lastVomitSeq = 0;
		lastCoughSeq = 0;
		heartbeatTimerS = 0.0f;
		breathTimerS = 0.0f;
		groanTimerS = 0.0f;
		groanCooldownS = 0.0f;
		prevEffectivePain01 = 0.0f;
		limpGruntTimerS = 0.0f;
		groanVariationSeq = 0;
		localVocalBusyUntilMs = 0L;
	}

	private static SoundEvent soundEvent(String path) {
		return SoundEvent.createVariableRangeEvent(Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, path));
	}
}
