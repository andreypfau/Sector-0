package com.sector0.client.audio;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.audio.AcousticTrackBuffer.EmissionSolution;
import com.sector0.client.gear.GearClientState.GearFoleyEvent;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ChassisKind;
import com.sector0.client.model.VehicleSpec.EngineKind;
import com.sector0.client.model.VehicleSpec.ModuleDef;
import com.sector0.client.model.VehicleSpec.ModuleKind;
import com.sector0.client.model.VehicleSpec.NationId;
import com.sector0.client.model.VehicleSpec.ShellDef;
import com.sector0.client.model.VehicleSpec.ShellKind;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WeaponRole;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.ArmorImpactEvent;
import com.sector0.client.protocol.Sector0Messages.BlastWaveEvent;
import com.sector0.client.protocol.Sector0Messages.CrewVoiceKind;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.FpvLinkTelemetry;
import com.sector0.client.protocol.Sector0Messages.GrenadeEvent;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.protocol.Sector0Messages.PlayerVocalEvent;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcBatch;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcDespawn;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcEntry;
import com.sector0.client.protocol.Sector0Messages.SeatOccupancy;
import com.sector0.client.protocol.Sector0Messages.ServerMessage;
import com.sector0.client.protocol.Sector0Messages.SmokeCloud;
import com.sector0.client.protocol.Sector0Messages.SpotFeedback;
import com.sector0.client.protocol.Sector0Messages.UavDespawn;
import com.sector0.client.protocol.Sector0Messages.UavDropProjectile;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.UavSpawn;
import com.sector0.client.protocol.Sector0Messages.UavStateBatch;
import com.sector0.client.protocol.Sector0Messages.UavStateEntry;
import com.sector0.client.protocol.Sector0Messages.VehicleCue;
import com.sector0.client.protocol.Sector0Messages.VehicleCueKind;
import com.sector0.client.protocol.Sector0Messages.VehicleDespawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.protocol.Sector0Messages.WeaponBulletBounce;
import com.sector0.client.protocol.Sector0Messages.WeaponBulletImpact;
import com.sector0.client.protocol.Sector0Messages.WeaponShotBroadcast;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.render.MedicalShaderBridge;
import com.sector0.client.render.Sector0WorldRenderer.LevelSolidBlockQuery;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.ActiveProjectile;
import com.sector0.client.state.ClientWorldState.RecordedImpact;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.ClientWorldState.UavClientEntity;
import com.sector0.client.state.ClientWorldState.UavLauncherClientState;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.state.VehicleClientEntity;
import com.sector0.client.uav.UavAssetRegistry;
import com.sector0.client.uav.UavCameraState;
import com.sector0.client.uav.UavSignalShaderBridge;
import com.sector0.client.vfx.ConcussionController;
import com.sector0.client.vfx.ShellCasingPool;
import com.sector0.client.vfx.ShellCasingPool.CasingBounce;
import com.sector0.client.vfx.SupersonicCrackSolver.FlybyOutcome;
import com.sector0.client.vfx.SupersonicCrackSolver.SmallArmsFlybyEvent;
import java.util.ArrayDeque;
import java.util.EnumMap;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.Set;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.resources.sounds.SimpleSoundInstance;
import net.minecraft.client.resources.sounds.SoundInstance;
import net.minecraft.client.resources.sounds.SoundInstance.Attenuation;
import net.minecraft.client.sounds.SoundManager;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.sounds.SoundSource;
import net.minecraft.world.level.levelgen.Heightmap;
import net.minecraft.world.phys.Vec3;

/**
 * Spatial military tank audio engine driving all 16 ElevenLabs Abrams SFX events:
 * speed-of-sound delayed exterior gunfire/impacts, interior cannon/reload/LRF/hatch cues,
 * RPM-crossfaded AGT1500 turbine loops, track clatter, turret traverse servo, and blowout fire.
 */
public final class Sector0AudioEngine {
	/**
	 * Duck interface implemented by {@code ChannelMixin} on {@code com.mojang.blaze3d.audio.Channel}
	 * to control per-source OpenAL EFX low-pass filtering ({@code 1.0f} = bypass).
	 */
	public interface LowPassFilterAccess {
		void sector0$setLowPass(float gainHf);
	}

	/**
	 * Duck interface implemented by {@code ChannelMixin} to route combat sound channels into the
	 * shared listener OpenAL EFX room reverb auxiliary effect slot.
	 */
	public interface ReverbSendAccess {
		void sector0$setReverbSend(float wetGain, float wetGainHf);
	}

	public static final float SPEED_OF_SOUND_MPS = 343.0f;
	public static final float SOUND_DELAY_THRESHOLD_M = 30.0f;
	public static final float TURRET_TRAVERSE_THRESHOLD_RAD_S = 0.06f;
	public static final float TURRET_TRAVERSE_ENGAGE_RAD_S = 0.11f;
	public static final float TURRET_TRAVERSE_SUSTAIN_RAD_S = 0.055f;

	public static final long MG_THROTTLE_MS = 75L;
	public static final long MG_CROWS_THROTTLE_MS = 115L;
	public static final long IMPACT_THROTTLE_MS = 45L;
	public static final long CREW_VOICE_COOLDOWN_MS = 1800L;

	private static final float LOOP_ACTIVE_EPS = 0.012f;
	private static final float TRAVERSE_ATTACK_RATE_PER_S = 5.5f;
	private static final float TRAVERSE_RELEASE_RATE_PER_S = 2.6f;
	private static final float TRAVERSE_PITCH_COAST_MIN = 0.72f;
	private static final float RELOAD_LOCK_THRESHOLD = 0.95f;
	private static final long SMOKE_THROTTLE_MS = 120L;
	private static final float TICK_DT_S = 0.05f;
	private static final long UAV_OCCLUSION_CHECK_INTERVAL_NS = 200_000_000L; // 5 Hz per audible UAV
	private static final int UAV_OCCLUSION_MAX_STEPS = 64;
	private static final int UAV_OCCLUSION_MAX_BLOCKS = 8;
	private static final double UAV_OCCLUSION_ENDPOINT_MARGIN_M = 0.8;
	private static final double UAV_OCCLUSION_NEAR_BAND_M = 46.4;

	public static final SoundEvent CANNON_120MM_EXT = soundEvent("abrams.cannon_120mm_ext");
	public static final SoundEvent CANNON_120MM_INT = soundEvent("abrams.cannon_120mm_int");
	public static final SoundEvent TURBINE_IDLE = soundEvent("abrams.turbine_idle");
	public static final SoundEvent TURBINE_HIGH = soundEvent("abrams.turbine_high");
	public static final SoundEvent TRACKS_ROLL = soundEvent("abrams.tracks_roll");
	public static final SoundEvent TURRET_TRAVERSE = soundEvent("abrams.turret_traverse");
	public static final SoundEvent RELOAD_LOCK = soundEvent("abrams.reload_lock");
	public static final SoundEvent MG_COAX = soundEvent("abrams.mg_coax");
	public static final SoundEvent MG_CROWS = soundEvent("abrams.mg_crows");
	public static final SoundEvent IMPACT_PEN = soundEvent("abrams.impact_pen");
	public static final SoundEvent IMPACT_RICOCHET = soundEvent("abrams.impact_ricochet");
	public static final SoundEvent IMPACT_NONPEN = soundEvent("abrams.impact_nonpen");
	public static final SoundEvent SMOKE_LAUNCH = soundEvent("abrams.smoke_launch");
	public static final SoundEvent BLOWOUT_FIRE = soundEvent("abrams.blowout_fire");
	public static final SoundEvent WRECK_FIRE = soundEvent("abrams.wreck_fire");
	public static final SoundEvent HATCH_CLANK = soundEvent("abrams.hatch_clank");
	public static final SoundEvent LRF_PING = soundEvent("abrams.lrf_ping");
	public static final SoundEvent BARREL_THUD = soundEvent("abrams.barrel_thud");
	public static final SoundEvent TRACK_SNAP = soundEvent("abrams.track_snap");
	public static final SoundEvent FIELD_REPAIR = soundEvent("abrams.field_repair");
	public static final SoundEvent CONCUSSION_RING = soundEvent("abrams.concussion_ring");
	public static final SoundEvent COOKOFF_POP = soundEvent("abrams.cookoff_pop");
	public static final SoundEvent ERA_DETONATE = soundEvent("abrams.era_detonate");
	public static final SoundEvent RELOAD_AUTOLOADER = soundEvent("abrams.reload_autoloader");
	public static final SoundEvent DIESEL_IDLE = soundEvent("diesel.diesel_idle");
	public static final SoundEvent DIESEL_HIGH = soundEvent("diesel.diesel_high");
	public static final SoundEvent HOWITZER_155_EXT = soundEvent("artillery.howitzer_155_ext");
	public static final SoundEvent HOWITZER_155_INT = soundEvent("artillery.howitzer_155_int");
	public static final SoundEvent SHELL_WHISTLE = soundEvent("artillery.shell_whistle");
	public static final SoundEvent IMPACT_HEAVY = soundEvent("artillery.impact_heavy");
	public static final SoundEvent SMOKE_BURST = soundEvent("artillery.smoke_burst");
	public static final SoundEvent CASING_152_CLANG = soundEvent("artillery.casing_152_clang");
	public static final SoundEvent SPADE_HYDRAULICS = soundEvent("artillery.spade_hydraulics");
	public static final SoundEvent GRAD_LAUNCH = soundEvent("mlrs.grad_launch");
	public static final SoundEvent HIMARS_LAUNCH = soundEvent("mlrs.himars_launch");
	public static final SoundEvent ROCKET_FLYBY = soundEvent("mlrs.rocket_flyby");
	public static final SoundEvent IMPACT_GRAD = soundEvent("mlrs.impact_grad");
	public static final SoundEvent CRANE_RELOAD = soundEvent("mlrs.crane_reload");
	public static final SoundEvent TIRES_ROLL = soundEvent("wheeled.tires_roll");
	public static final SoundEvent TIRE_BLOWOUT = soundEvent("wheeled.tire_blowout");
	public static final SoundEvent SPOT_HIT = soundEvent("ui.spot_hit");
	public static final SoundEvent SPOT_MISS = soundEvent("ui.spot_miss");
	public static final SoundEvent SUPERSONIC_CRACK = soundEvent("ballistics.supersonic_crack");
	public static final SoundEvent RADIO_KNOB_TICK = soundEvent("radio.knob_tick");
	public static final SoundEvent RADIO_BUTTON_PRESS = soundEvent("radio.button_press");
	public static final SoundEvent RADIO_TOGGLE_CLUNK = soundEvent("radio.toggle_clunk");
	public static final SoundEvent RADIO_POWER_ON = soundEvent("radio.power_on");
	public static final SoundEvent RADIO_POWER_OFF = soundEvent("radio.power_off");
	public static final SoundEvent RADIO_PTT_CLICK_IN = soundEvent("radio.ptt_click_in");
	public static final SoundEvent RADIO_PTT_CLICK_OUT = soundEvent("radio.ptt_click_out");
	public static final SoundEvent EW_JAMMER_HUM_LOOP = soundEvent("ew.jammer_hum_loop");
	public static final SoundEvent EW_MAG_CLAMP = soundEvent("ew.mag_clamp");
	public static final SoundEvent EW_DESTROYED_SPARKS = soundEvent("ew.destroyed_sparks");
	public static final SoundEvent UI_UAV_LAUNCH_BEEP = soundEvent("ui.uav_launch_beep");
	public static final SoundEvent UAV_SHAHED_ENGINE_LOOP = soundEvent("uav.shahed_engine_loop");
	public static final SoundEvent UAV_SHAHED_DIVE_SCREAM = soundEvent("uav.shahed_dive_scream");
	public static final SoundEvent UAV_RATO_LAUNCH = soundEvent("uav.rato_launch");
	public static final SoundEvent UAV_SHAHED_EXPLOSION = soundEvent("uav.shahed_explosion");
	public static final SoundEvent UAV_PUMA_MOTOR_LOOP = soundEvent("uav.puma_motor_loop");
	public static final SoundEvent UAV_LANCET_DIVE_WHINE = soundEvent("uav.lancet_dive_whine");
	public static final SoundEvent UAV_FPV_SCREAM_LOOP = soundEvent("uav.fpv_scream_loop");
	public static final SoundEvent UAV_MAVIC_BUZZ_LOOP = soundEvent("uav.mavic_buzz_loop");
	public static final SoundEvent UAV_CATAPULT_LAUNCH = soundEvent("uav.catapult_launch");
	public static final SoundEvent UAV_DROP_SERVO_CLICK = soundEvent("uav.drop_servo_click");
	public static final SoundEvent EW_RADIO_STATIC_LOOP = soundEvent("ew.radio_static_loop");
	public static final SoundEvent EW_SIGNAL_LOST_BEEP = soundEvent("ew.signal_lost_beep");
	public static final SoundEvent GRENADE_PIN_PULL = soundEvent("grenade.pin_pull");
	public static final SoundEvent GRENADE_SPOON_POP = soundEvent("grenade.spoon_pop");
	public static final SoundEvent GRENADE_BOUNCE = soundEvent("grenade.bounce");
	public static final SoundEvent GRENADE_FRAG_BLAST = soundEvent("grenade.frag_blast");
	public static final SoundEvent BALLISTICS_SHRAPNEL_WHIZ = soundEvent("ballistics.shrapnel_whiz");
	public static final SoundEvent BALLISTICS_SHRAPNEL_ARMOR_PING = soundEvent("ballistics.shrapnel_armor_ping");

	public static final float OPERATOR_WORLD_DUCK_GAIN = 0.25f;

	// All 52 small-arms weapon.* (43) & tactical posture/voice player.* (9) sound events matching sounds.json 1:1
	public static final SoundEvent WEAPON_AK12_SHOT_1P = soundEvent("weapon.ak12_shot_1p");
	public static final SoundEvent WEAPON_AK12_SHOT_NEAR = soundEvent("weapon.ak12_shot_near");
	public static final SoundEvent WEAPON_AK12_SHOT_MID = soundEvent("weapon.ak12_shot_mid");
	public static final SoundEvent WEAPON_AK12_SHOT_FAR = soundEvent("weapon.ak12_shot_far");
	public static final SoundEvent WEAPON_AK12_SHOT_SUPPRESSED_1P = soundEvent("weapon.ak12_shot_suppressed_1p");
	public static final SoundEvent WEAPON_AK12_SHOT_SUPPRESSED = soundEvent("weapon.ak12_shot_suppressed");
	public static final SoundEvent WEAPON_AK12_SHOT_MUFFLED = soundEvent("weapon.ak12_shot_muffled");
	public static final SoundEvent WEAPON_M4A1_SHOT_1P = soundEvent("weapon.m4a1_shot_1p");
	public static final SoundEvent WEAPON_M4A1_SHOT_NEAR = soundEvent("weapon.m4a1_shot_near");
	public static final SoundEvent WEAPON_M4A1_SHOT_MID = soundEvent("weapon.m4a1_shot_mid");
	public static final SoundEvent WEAPON_M4A1_SHOT_FAR = soundEvent("weapon.m4a1_shot_far");
	public static final SoundEvent WEAPON_M4A1_SHOT_SUPPRESSED_1P = soundEvent("weapon.m4a1_shot_suppressed_1p");
	public static final SoundEvent WEAPON_M4A1_SHOT_SUPPRESSED = soundEvent("weapon.m4a1_shot_suppressed");
	public static final SoundEvent WEAPON_M4A1_SHOT_MUFFLED = soundEvent("weapon.m4a1_shot_muffled");
	public static final SoundEvent WEAPON_AWM_SHOT_1P = soundEvent("weapon.awm_shot_1p");
	public static final SoundEvent WEAPON_AWM_SHOT_NEAR = soundEvent("weapon.awm_shot_near");
	public static final SoundEvent WEAPON_AWM_SHOT_SUPPRESSED_1P = soundEvent("weapon.awm_shot_suppressed_1p");
	public static final SoundEvent WEAPON_AWM_SHOT_SUPPRESSED = soundEvent("weapon.awm_shot_suppressed");
	public static final SoundEvent WEAPON_AWM_BOLT = soundEvent("weapon.awm_bolt");
	public static final SoundEvent WEAPON_AWM_BOLT_BACK = soundEvent("weapon.awm_bolt_back");
	public static final SoundEvent WEAPON_AWM_BOLT_CLOSE = soundEvent("weapon.awm_bolt_close");
	public static final SoundEvent WEAPON_AWM_DRAW = soundEvent("weapon.awm_draw");
	public static final SoundEvent WEAPON_AWM_PUT_AWAY = soundEvent("weapon.awm_put_away");
	public static final SoundEvent WEAPON_AWM_MAG_OUT = soundEvent("weapon.awm_mag_out");
	public static final SoundEvent WEAPON_AWM_MAG_IN = soundEvent("weapon.awm_mag_in");
	public static final SoundEvent WEAPON_AWM_MAG_SLAP = soundEvent("weapon.awm_mag_slap");
	public static final SoundEvent WEAPON_SVDS_SHOT_1P = soundEvent("weapon.svds_shot_1p");
	public static final SoundEvent WEAPON_SVDS_SHOT_NEAR = soundEvent("weapon.svds_shot_near");
	public static final SoundEvent WEAPON_SVDS_SHOT_SUPPRESSED_1P = soundEvent("weapon.svds_shot_suppressed_1p");
	public static final SoundEvent WEAPON_SVDS_SHOT_SUPPRESSED = soundEvent("weapon.svds_shot_suppressed");
	public static final SoundEvent WEAPON_SVDS_CHARGE = soundEvent("weapon.svds_charge");
	public static final SoundEvent WEAPON_SVDS_DRAW = soundEvent("weapon.svds_draw");
	public static final SoundEvent WEAPON_SVDS_MAG_OUT = soundEvent("weapon.svds_mag_out");
	public static final SoundEvent WEAPON_SVDS_MAG_IN = soundEvent("weapon.svds_mag_in");
	public static final SoundEvent WEAPON_GLOCK17_SHOT_1P = soundEvent("weapon.glock17_shot_1p");
	public static final SoundEvent WEAPON_GLOCK17_SHOT_NEAR = soundEvent("weapon.glock17_shot_near");
	public static final SoundEvent WEAPON_GLOCK17_SHOT_SUPPRESSED_1P = soundEvent("weapon.glock17_shot_suppressed_1p");
	public static final SoundEvent WEAPON_GLOCK17_SHOT_SUPPRESSED = soundEvent("weapon.glock17_shot_suppressed");
	public static final SoundEvent WEAPON_GLOCK17_DRAW = soundEvent("weapon.glock17_draw");
	public static final SoundEvent WEAPON_DEAGLE_SHOT_1P = soundEvent("weapon.deagle_shot_1p");
	public static final SoundEvent WEAPON_DEAGLE_SHOT_NEAR = soundEvent("weapon.deagle_shot_near");
	public static final SoundEvent WEAPON_DEAGLE_SHOT_SUPPRESSED_1P = soundEvent("weapon.deagle_shot_suppressed_1p");
	public static final SoundEvent WEAPON_DEAGLE_SHOT_SUPPRESSED = soundEvent("weapon.deagle_shot_suppressed");
	public static final SoundEvent WEAPON_DEAGLE_DRAW = soundEvent("weapon.deagle_draw");
	public static final SoundEvent WEAPON_DEAGLE_PUT_AWAY = soundEvent("weapon.deagle_put_away");
	public static final SoundEvent WEAPON_PISTOL_MAG_OUT = soundEvent("weapon.pistol_mag_out");
	public static final SoundEvent WEAPON_PISTOL_MAG_IN = soundEvent("weapon.pistol_mag_in");
	public static final SoundEvent WEAPON_PISTOL_MAG_SLAP = soundEvent("weapon.pistol_mag_slap");
	public static final SoundEvent WEAPON_PISTOL_SLIDE_PULL = soundEvent("weapon.pistol_slide_pull");
	public static final SoundEvent WEAPON_PISTOL_SLIDE_RELEASE = soundEvent("weapon.pistol_slide_release");
	public static final SoundEvent WEAPON_PISTOL_PUT_AWAY = soundEvent("weapon.pistol_put_away");
	public static final SoundEvent WEAPON_HEAD_POP = soundEvent("weapon.head_pop");
	public static final SoundEvent WEAPON_AK12_DRAW = soundEvent("weapon.ak12_draw");
	public static final SoundEvent WEAPON_M4A1_DRAW = soundEvent("weapon.m4a1_draw");
	public static final SoundEvent WEAPON_PUT_AWAY = soundEvent("weapon.put_away");
	public static final SoundEvent WEAPON_SHOT_TAIL_INDOOR = soundEvent("weapon.shot_tail_indoor");
	public static final SoundEvent WEAPON_SHOT_TAIL_OUTDOOR = soundEvent("weapon.shot_tail_outdoor");
	public static final SoundEvent WEAPON_BULLET_CRACK_NEAR = soundEvent("weapon.bullet_crack_near");
	public static final SoundEvent WEAPON_BULLET_CRACK_MID = soundEvent("weapon.bullet_crack_mid");
	public static final SoundEvent WEAPON_BULLET_WHIZ_SUBSONIC = soundEvent("weapon.bullet_whiz_subsonic");
	public static final SoundEvent WEAPON_RICOCHET_METAL = soundEvent("weapon.ricochet_metal");
	public static final SoundEvent WEAPON_RICOCHET_STONE = soundEvent("weapon.ricochet_stone");
	public static final SoundEvent WEAPON_IMPACT_WOOD = soundEvent("weapon.impact_wood");
	public static final SoundEvent WEAPON_IMPACT_STONE = soundEvent("weapon.impact_stone");
	public static final SoundEvent WEAPON_IMPACT_METAL = soundEvent("weapon.impact_metal");
	public static final SoundEvent WEAPON_IMPACT_FLESH = soundEvent("weapon.impact_flesh");
	public static final SoundEvent WEAPON_IMPACT_DIRT = soundEvent("weapon.impact_dirt");
	public static final SoundEvent WEAPON_IMPACT_GLASS = soundEvent("weapon.impact_glass");
	public static final SoundEvent WEAPON_BOLT_CLACK = soundEvent("weapon.bolt_clack");
	public static final SoundEvent WEAPON_MAG_OUT = soundEvent("weapon.mag_out");
	public static final SoundEvent WEAPON_MAG_IN = soundEvent("weapon.mag_in");
	public static final SoundEvent WEAPON_MAG_CHECK = soundEvent("weapon.mag_check");
	public static final SoundEvent WEAPON_MAG_LOAD_CLICK = soundEvent("weapon.mag_load_click");
	public static final SoundEvent WEAPON_AK_BOLT_RACK = soundEvent("weapon.ak_bolt_rack");
	public static final SoundEvent WEAPON_M4_BOLT_RELEASE = soundEvent("weapon.m4_bolt_release");
	public static final SoundEvent WEAPON_BOLT_LOCK_M4 = soundEvent("weapon.bolt_lock_m4");
	public static final SoundEvent WEAPON_DRY_FIRE = soundEvent("weapon.dry_fire");
	public static final SoundEvent WEAPON_SELECTOR_CLICK = soundEvent("weapon.selector_click");
	public static final SoundEvent WEAPON_ATTACH_DETACH = soundEvent("weapon.attach_detach");
	public static final SoundEvent WEAPON_ATTACH_CLICK = soundEvent("weapon.attach_click");
	public static final SoundEvent WEAPON_AMMO_BOX_OPEN = soundEvent("weapon.ammo_box_open");
	public static final SoundEvent WEAPON_BARREL_BUMP = soundEvent("weapon.barrel_bump");
	public static final SoundEvent WEAPON_BARREL_HOT_TICK = soundEvent("weapon.barrel_hot_tick");
	public static final SoundEvent WEAPON_BARREL_HOT_SIZZLE = soundEvent("weapon.barrel_hot_sizzle");
	public static final SoundEvent WEAPON_REST_TOUCH = soundEvent("weapon.rest_touch");
	public static final SoundEvent WEAPON_TACTICAL_SWITCH = soundEvent("weapon.tactical_switch");
	public static final SoundEvent WEAPON_CASING_545_BOUNCE = soundEvent("weapon.casing_545_bounce");
	public static final SoundEvent WEAPON_CASING_556_BOUNCE = soundEvent("weapon.casing_556_bounce");
	public static final SoundEvent WEAPON_NVG_TOGGLE_ON = soundEvent("weapon.nvg_toggle_on");
	public static final SoundEvent WEAPON_NVG_TOGGLE_OFF = soundEvent("weapon.nvg_toggle_off");
	public static final SoundEvent PLAYER_PRONE_DROP = soundEvent("player.prone_drop");
	public static final SoundEvent PLAYER_CRAWL_GRASS = soundEvent("player.crawl_grass");
	public static final SoundEvent PLAYER_CRAWL_DIRT = soundEvent("player.crawl_dirt");
	public static final SoundEvent PLAYER_CRAWL_STONE = soundEvent("player.crawl_stone");
	public static final SoundEvent PLAYER_CRAWL_WOOD = soundEvent("player.crawl_wood");
	public static final SoundEvent PLAYER_CRAWL_METAL = soundEvent("player.crawl_metal");
	public static final SoundEvent PLAYER_CRAWL_SAND = soundEvent("player.crawl_sand");
	public static final SoundEvent PLAYER_HELMET_BUMP = soundEvent("player.helmet_bump");
	public static final SoundEvent PLAYER_ROLL_WHOOSH = soundEvent("player.roll_whoosh");
	public static final SoundEvent PLAYER_LAND_HEAVY = soundEvent("player.land_heavy");
	public static final SoundEvent PLAYER_MANTLE_GRAB = soundEvent("player.mantle_grab");
	public static final SoundEvent PLAYER_VAULT_WHOOSH = soundEvent("player.vault_whoosh");
	public static final SoundEvent PLAYER_CLIMB_HEAVE = soundEvent("player.climb_heave");
	public static final SoundEvent AUDIO_TINNITUS_MILD = soundEvent("audio.tinnitus_mild");
	public static final SoundEvent MED_VOICE_PAIN_SHARP_HIT = soundEvent("med.voice.pain_sharp_hit");
	public static final SoundEvent MED_VOICE_PAIN_FRACTURE = soundEvent("med.voice.pain_fracture");
	public static final SoundEvent MED_VOICE_PAIN_BLEED_WEAK = soundEvent("med.voice.pain_bleed_weak");
	public static final SoundEvent MED_VOICE_PAIN_BURN = soundEvent("med.voice.pain_burn");
	public static final SoundEvent MED_VOICE_PAIN_STOMACH_NAUSEA = soundEvent("med.voice.pain_stomach_nausea");
	public static final SoundEvent PLAYER_VOICE_EXERTION_BREATH = soundEvent("player.voice.exertion_breath");
	public static final SoundEvent PLAYER_VOICE_JUMP_EFFORT = soundEvent("player.voice.jump_effort");
	public static final SoundEvent PLAYER_VOICE_CLIMB_GRUNT = soundEvent("player.voice.climb_grunt");
	public static final SoundEvent PLAYER_MELEE_PUNCH_AIR = soundEvent("player.melee.punch_air");
	public static final SoundEvent PLAYER_MELEE_PUNCH_HIT = soundEvent("player.melee.punch_hit");
	public static final SoundEvent GEAR_VEST_VELCRO = soundEvent("gear.vest_velcro");
	public static final SoundEvent GEAR_HELMET_BUCKLE = soundEvent("gear.helmet_buckle");
	public static final SoundEvent GEAR_PLATE_SLIDE_CERAMIC = soundEvent("gear.plate_slide_ceramic");
	public static final SoundEvent GEAR_PLATE_SLIDE_STEEL = soundEvent("gear.plate_slide_steel");
	public static final SoundEvent GEAR_PLATE_SLIDE_UHMWPE = soundEvent("gear.plate_slide_uhmwpe");
	public static final SoundEvent GEAR_BACKPACK_ZIP_OPEN = soundEvent("gear.backpack_zip_open");
	public static final SoundEvent GEAR_BACKPACK_ZIP_CLOSE = soundEvent("gear.backpack_zip_close");
	public static final SoundEvent GEAR_RATTLE_HEAVY = soundEvent("gear.rattle_heavy");
	public static final SoundEvent GEAR_RICOCHET_HELMET = soundEvent("gear.ricochet_helmet");
	public static final SoundEvent GEAR_NVG_HUM_LOOP = soundEvent("gear.nvg_hum_loop");

	private long lastNvgHumStartMs;

	private static volatile float externalGearLowPassGainHf = 1.0f;

	/** Sets equipment-driven OpenAL EFX low-pass HF gain (e.g. Block 5 helmets/NVG). */
	public static void setGearLowPassGainHf(float gainHf) {
		externalGearLowPassGainHf = Float.isFinite(gainHf) ? Math.clamp(gainHf, 0.25f, 1.0f) : 1.0f;
	}

	/**
	 * Unified OpenAL EFX world low-pass HF gain combining Adrenaline/Morphine drugs,
	 * Block 4 acoustic tinnitus/concussion ({@code -> 0.28}), and Block 5 helmet/NVG muffling.
	 */
	public static float computeWorldLowPassGainHf() {
		float adren = MedicalShaderBridge.adrenalineIntensity01();
		float morph = MedicalShaderBridge.morphineIntensity01();
		float drugGain = (adren > 0.01f || morph > 0.01f)
			? MedicalAudioController.computeDrugLowPassGainHf(adren, morph)
			: 1.0f;
		float acousticGain = ConcussionController.shared().acousticLowPassGainHf();
		return Math.clamp(Math.min(Math.min(drugGain, acousticGain), externalGearLowPassGainHf), 0.25f, 1.0f);
	}

	/**
	 * OpenAL EFX low-pass HF gain for the shooter's own close rifle crack: keeps a crisp HF floor
	 * ({@link RoomAcousticsSolver#OWN_SHOT_HELMET_LOWPASS_FLOOR}) against helmet muffling while
	 * still letting concussion and drugs muffle normally.
	 */
	public static float computeWorldLowPassGainHfForOwnShot() {
		float adren = MedicalShaderBridge.adrenalineIntensity01();
		float morph = MedicalShaderBridge.morphineIntensity01();
		float drugGain = (adren > 0.01f || morph > 0.01f)
			? MedicalAudioController.computeDrugLowPassGainHf(adren, morph)
			: 1.0f;
		float acousticGain = ConcussionController.shared().acousticLowPassGainHf();
		float relaxedGear = Math.max(externalGearLowPassGainHf, RoomAcousticsSolver.OWN_SHOT_HELMET_LOWPASS_FLOOR);
		return Math.clamp(Math.min(Math.min(drugGain, acousticGain), relaxedGear), 0.25f, 1.0f);
	}

	private static final org.slf4j.Logger LOGGER = org.slf4j.LoggerFactory.getLogger(Sector0AudioEngine.class);
	private final Set<String> missingCustomAudioWarned = new HashSet<>();

	public static final Map<String, SoundEvent> TARKOV_ART09_SOUNDS = buildTarkovArt09SoundMap();

	private static Map<String, SoundEvent> buildTarkovArt09SoundMap() {
		String[] keys = new String[] {
			"weapon.tarkov_art09_aiax_bolt_in", "weapon.tarkov_art09_aiax_bolt_in_chk", "weapon.tarkov_art09_aiax_bolt_out", "weapon.tarkov_art09_aiax_bolt_out_chk",
			"weapon.tarkov_art09_aiax_mag_in", "weapon.tarkov_art09_aiax_mag_in_rattle", "weapon.tarkov_art09_aiax_mag_out", "weapon.tarkov_art09_aiax_mag_out_fast",
			"weapon.tarkov_art09_ak74_mag_hit", "weapon.tarkov_art09_ak74_mag_in", "weapon.tarkov_art09_ak74_mag_out", "weapon.tarkov_art09_ak74_mag_out_tac",
			"weapon.tarkov_art09_ak74_mag_release", "weapon.tarkov_art09_ak74_slider_down", "weapon.tarkov_art09_ak74_slider_up", "weapon.tarkov_art09_ak9a91_mag_in",
			"weapon.tarkov_art09_akms_slider_down", "weapon.tarkov_art09_akms_slider_up", "weapon.tarkov_art09_gen_bolt_catch_btn", "weapon.tarkov_art09_gen_hand_hit",
			"weapon.tarkov_art09_gen_mag_in", "weapon.tarkov_art09_gen_mag_out", "weapon.tarkov_art09_gen_mag_pullout", "weapon.tarkov_art09_gen_mag_release",
			"weapon.tarkov_art09_gen_mag_shaftlock", "weapon.tarkov_art09_m3_bolt_in", "weapon.tarkov_art09_m3_bolt_out", "weapon.tarkov_art09_m3_bolt_release",
			"weapon.tarkov_art09_m3_pump_in", "weapon.tarkov_art09_m3_pump_out", "weapon.tarkov_art09_m3_shell_in_first", "weapon.tarkov_art09_m3_shell_in1",
			"weapon.tarkov_art09_m3_shell_in2", "weapon.tarkov_art09_m3_shell_in3", "weapon.tarkov_art09_m3_sil_1p", "weapon.tarkov_art09_m3_sil_3p",
			"weapon.tarkov_art09_mcx_bolt_hit", "weapon.tarkov_art09_mcx_bolt_release", "weapon.tarkov_art09_mcx_mag_in1", "weapon.tarkov_art09_mcx_mag_in2",
			"weapon.tarkov_art09_mcx_mag_in3", "weapon.tarkov_art09_mcx_mag_out1", "weapon.tarkov_art09_mcx_mag_out2", "weapon.tarkov_art09_mcx_mag_out3",
			"weapon.tarkov_art09_mcx_mag_release", "weapon.tarkov_art09_moss500_pump_in", "weapon.tarkov_art09_moss500_pump_out", "weapon.tarkov_art09_mr133_pump_in",
			"weapon.tarkov_art09_mr133_pump_out", "weapon.tarkov_art09_mr133_shell_in1", "weapon.tarkov_art09_mr133_shell_in2", "weapon.tarkov_art09_mr133_shell_in3",
			"weapon.tarkov_art09_mr153_slider_down", "weapon.tarkov_art09_mr153_slider_up", "weapon.tarkov_art09_mutant_bolt_back", "weapon.tarkov_art09_mutant_bolt_fwd",
			"weapon.tarkov_art09_mutant_mag_release", "weapon.tarkov_art09_saiga_mag_hit", "weapon.tarkov_art09_saiga_mag_in", "weapon.tarkov_art09_saiga_mag_out",
			"weapon.tarkov_art09_saiga_mag_out_tac", "weapon.tarkov_art09_saiga_slider_down", "weapon.tarkov_art09_saiga_slider_up", "weapon.tarkov_art09_scar_mag_in",
			"weapon.tarkov_art09_scar_mag_in_check", "weapon.tarkov_art09_scar_mag_out", "weapon.tarkov_art09_scar_mag_release", "weapon.tarkov_art09_scar_slider_catch",
			"weapon.tarkov_art09_shotgun_shot_1p_1", "weapon.tarkov_art09_shotgun_shot_1p_2", "weapon.tarkov_art09_shotgun_shot_3p", "weapon.tarkov_art09_svd_mag_button",
			"weapon.tarkov_art09_svd_mag_in", "weapon.tarkov_art09_svd_mag_in_fast", "weapon.tarkov_art09_svd_mag_out", "weapon.tarkov_art09_svd_mag_out_quick",
			"weapon.tarkov_art09_svd_slider_chk_in", "weapon.tarkov_art09_svd_slider_chk_out", "weapon.tarkov_art09_svd_slider_in", "weapon.tarkov_art09_svd_slider_out"
		};
		Map<String, SoundEvent> map = new java.util.LinkedHashMap<>(keys.length);
		for (String k : keys) {
			map.put(k, soundEvent(k));
		}
		return java.util.Collections.unmodifiableMap(map);
	}

	public static final List<SoundEvent> WEAPON_AND_PLAYER_SOUNDS = java.util.stream.Stream.concat(
		java.util.stream.Stream.of(
		WEAPON_AK12_SHOT_1P, WEAPON_AK12_SHOT_NEAR, WEAPON_AK12_SHOT_MID, WEAPON_AK12_SHOT_FAR,
		WEAPON_AK12_SHOT_SUPPRESSED_1P, WEAPON_AK12_SHOT_SUPPRESSED, WEAPON_AK12_SHOT_MUFFLED,
		WEAPON_M4A1_SHOT_1P, WEAPON_M4A1_SHOT_NEAR, WEAPON_M4A1_SHOT_MID, WEAPON_M4A1_SHOT_FAR,
		WEAPON_M4A1_SHOT_SUPPRESSED_1P, WEAPON_M4A1_SHOT_SUPPRESSED, WEAPON_M4A1_SHOT_MUFFLED,
		WEAPON_AWM_SHOT_1P, WEAPON_AWM_SHOT_NEAR, WEAPON_AWM_SHOT_SUPPRESSED_1P, WEAPON_AWM_SHOT_SUPPRESSED,
		WEAPON_AWM_BOLT, WEAPON_AWM_BOLT_BACK, WEAPON_AWM_BOLT_CLOSE, WEAPON_AWM_DRAW, WEAPON_AWM_PUT_AWAY,
		WEAPON_AWM_MAG_OUT, WEAPON_AWM_MAG_IN, WEAPON_AWM_MAG_SLAP,
		WEAPON_SVDS_SHOT_1P, WEAPON_SVDS_SHOT_NEAR, WEAPON_SVDS_SHOT_SUPPRESSED_1P, WEAPON_SVDS_SHOT_SUPPRESSED,
		WEAPON_SVDS_CHARGE, WEAPON_SVDS_DRAW, WEAPON_SVDS_MAG_OUT, WEAPON_SVDS_MAG_IN,
		WEAPON_GLOCK17_SHOT_1P, WEAPON_GLOCK17_SHOT_NEAR, WEAPON_GLOCK17_SHOT_SUPPRESSED_1P, WEAPON_GLOCK17_SHOT_SUPPRESSED,
		WEAPON_GLOCK17_DRAW,
		WEAPON_DEAGLE_SHOT_1P, WEAPON_DEAGLE_SHOT_NEAR, WEAPON_DEAGLE_SHOT_SUPPRESSED_1P, WEAPON_DEAGLE_SHOT_SUPPRESSED,
		WEAPON_DEAGLE_DRAW, WEAPON_DEAGLE_PUT_AWAY,
		WEAPON_PISTOL_MAG_OUT, WEAPON_PISTOL_MAG_IN, WEAPON_PISTOL_MAG_SLAP,
		WEAPON_PISTOL_SLIDE_PULL, WEAPON_PISTOL_SLIDE_RELEASE, WEAPON_PISTOL_PUT_AWAY, WEAPON_HEAD_POP,
		WEAPON_AK12_DRAW, WEAPON_M4A1_DRAW, WEAPON_PUT_AWAY,
		WEAPON_SHOT_TAIL_INDOOR, WEAPON_SHOT_TAIL_OUTDOOR,
		WEAPON_BULLET_CRACK_NEAR, WEAPON_BULLET_CRACK_MID, WEAPON_BULLET_WHIZ_SUBSONIC,
		WEAPON_RICOCHET_METAL, WEAPON_RICOCHET_STONE,
		WEAPON_IMPACT_WOOD, WEAPON_IMPACT_STONE, WEAPON_IMPACT_METAL,
		WEAPON_IMPACT_FLESH, WEAPON_IMPACT_DIRT, WEAPON_IMPACT_GLASS,
		WEAPON_BOLT_CLACK, WEAPON_MAG_OUT, WEAPON_MAG_IN, WEAPON_MAG_CHECK, WEAPON_MAG_LOAD_CLICK,
		WEAPON_AK_BOLT_RACK, WEAPON_M4_BOLT_RELEASE, WEAPON_BOLT_LOCK_M4,
		WEAPON_DRY_FIRE, WEAPON_SELECTOR_CLICK, WEAPON_ATTACH_DETACH, WEAPON_ATTACH_CLICK,
		WEAPON_AMMO_BOX_OPEN, WEAPON_BARREL_BUMP, WEAPON_BARREL_HOT_TICK, WEAPON_BARREL_HOT_SIZZLE,
		WEAPON_REST_TOUCH, WEAPON_TACTICAL_SWITCH,
		WEAPON_CASING_545_BOUNCE, WEAPON_CASING_556_BOUNCE,
		WEAPON_NVG_TOGGLE_ON, WEAPON_NVG_TOGGLE_OFF,
		PLAYER_PRONE_DROP, PLAYER_CRAWL_GRASS, PLAYER_CRAWL_DIRT, PLAYER_CRAWL_STONE,
		PLAYER_CRAWL_WOOD, PLAYER_CRAWL_METAL, PLAYER_CRAWL_SAND, PLAYER_HELMET_BUMP,
		PLAYER_ROLL_WHOOSH, PLAYER_LAND_HEAVY,
		PLAYER_MANTLE_GRAB, PLAYER_VAULT_WHOOSH, PLAYER_CLIMB_HEAVE,
		PLAYER_VOICE_EXERTION_BREATH, PLAYER_VOICE_JUMP_EFFORT, PLAYER_VOICE_CLIMB_GRUNT,
		PLAYER_MELEE_PUNCH_AIR, PLAYER_MELEE_PUNCH_HIT,
		GEAR_VEST_VELCRO, GEAR_HELMET_BUCKLE,
		GEAR_PLATE_SLIDE_CERAMIC, GEAR_PLATE_SLIDE_STEEL, GEAR_PLATE_SLIDE_UHMWPE,
		GEAR_BACKPACK_ZIP_OPEN, GEAR_BACKPACK_ZIP_CLOSE,
		GEAR_RATTLE_HEAVY, GEAR_RICOCHET_HELMET, GEAR_NVG_HUM_LOOP
		),
		TARKOV_ART09_SOUNDS.values().stream()
	).toList();

	public static final float WALL_OCCLUSION_PER_BLOCK = 0.55f;
	public static final float DOORWAY_DIFFRACTION_GAIN = 0.72f;
	public static final float INDOOR_ENCLOSURE_THRESHOLD = 0.45f;
	public static final float INDOOR_RINGING_ENCLOSURE_THRESHOLD = 0.70f;
	public static final int INDOOR_RINGING_SHOT_COUNT = 8;
	public static final long INDOOR_RINGING_WINDOW_MS = 1500L;
	public static final float INDOOR_RINGING_MILD_AMOUNT = 0.18f;

	public record DistanceTierWeights(
		float nearWeight,
		float midWeight,
		float farWeight,
		float maxAudibleRangeM,
		boolean boltClackOnly
	) {
		public boolean isAudible() {
			return nearWeight > 0.005f || midWeight > 0.005f || farWeight > 0.005f || boltClackOnly;
		}
	}

	public record OcclusionResult(
		float gainMult,
		boolean muffled,
		int solidBlocksHit,
		boolean diffracted
	) {
		public static final OcclusionResult CLEAR = new OcclusionResult(1.0f, false, 0, false);
	}

	private record QueuedWeaponShot(WeaponShotBroadcast shot, long enqueuedAtMs) {
	}

	private static final int MAX_TRACKED_PROJECTILE_AUDIO = 512;
	private static final int MAX_DELAYED_SOUNDS = 128;
	private static final int MAX_AUDIO_MARKERS = 64;
	static final long PAIR_DEDUP_TTL_NS = 500_000_000L;
	static final long AUDIO_DETONATION_TTL_NS = 250_000_000L;
	private static final long SHRAPNEL_PING_WINDOW_NS = 350_000_000L;
	private static final long SHRAPNEL_PING_MIN_GAP_NS = 18_000_000L;
	private static final int SHRAPNEL_PING_MAX_PER_WINDOW = 5;
	private static final long GRENADE_BOUNCE_MIN_INTERVAL_NS = 60_000_000L;
	private static final float MAX_WAVE_DELAY_S = 8.0f;
	private static final double ROCKET_FLYBY_RANGE_M = 72.0;
	private static final double SHELL_WHISTLE_RANGE_M = 90.0;
	private static final float SHELL_WHISTLE_MIN_DESCENT_VY = -25.0f;

	static final int BLAST_KIND_SHAHED = 1;
	static final int BLAST_KIND_ORDNANCE = 2;
	static final int PAIR_BLAST_WAVE = 1 << 0;
	static final int PAIR_BLAST_FALLBACK = 1 << 1;
	static final int PAIR_BLAST_ALL = PAIR_BLAST_WAVE | PAIR_BLAST_FALLBACK;

	static final int LAUNCH_KIND_RATO = 1;
	static final int LAUNCH_KIND_CATAPULT = 2;
	static final int PAIR_LAUNCH_SPAWN = 1 << 0;
	static final int PAIR_LAUNCH_STATE = 1 << 1;
	static final int PAIR_LAUNCH_RATO = 1 << 2;
	static final int PAIR_LAUNCH_ALL_RATO = PAIR_LAUNCH_SPAWN | PAIR_LAUNCH_STATE | PAIR_LAUNCH_RATO;
	static final int PAIR_LAUNCH_ALL_CATAPULT = PAIR_LAUNCH_SPAWN | PAIR_LAUNCH_STATE;

	enum DetonationSourceKind {
		UAV,
		DROP
	}

	private static final Map<CrewVoiceKind, SoundEvent> CREW_USA_SOUNDS = buildCrewVoiceMap("usa", Integer.MAX_VALUE);
	private static final Map<CrewVoiceKind, SoundEvent> CREW_RU_SOUNDS = buildCrewVoiceMap("ru", Integer.MAX_VALUE);
	private static final Map<CrewVoiceKind, SoundEvent> CREW_DE_SOUNDS = buildCrewVoiceMap("de", Integer.MAX_VALUE);

	private static Map<CrewVoiceKind, SoundEvent> buildCrewVoiceMap(String nationFolder, int maxWireTag) {
		EnumMap<CrewVoiceKind, SoundEvent> map = new EnumMap<>(CrewVoiceKind.class);
		for (CrewVoiceKind kind : CrewVoiceKind.values()) {
			if (kind.wireTag() <= maxWireTag) {
				map.put(kind, soundEvent("crew." + nationFolder + "." + kind.name().toLowerCase(Locale.ROOT)));
			}
		}
		return Map.copyOf(map);
	}

	private record TrackedProjectileAudio(float caliberMm, boolean isRocket, float blastRadiusM) {
	}

	public record VehicleLoopMix(
		float idleVol,
		float idlePitch,
		float highVol,
		float highPitch,
		float tracksVol,
		float tracksPitch,
		float traverseVol,
		float traversePitch,
		float blowoutVol,
		float wreckFireVol
	) {
	}

	public record TraverseEnvelopeState(
		float volume,
		float pitch,
		float smoothedAngSpeed,
		boolean engaged
	) {
		public static final TraverseEnvelopeState SILENT = new TraverseEnvelopeState(0.0f, 0.82f, 0.0f, false);
	}

	private static final class VehicleLoops {
		EngineKind engineKind;
		ChassisKind chassisKind;
		VehicleLoopSound engineIdle;
		VehicleLoopSound engineHigh;
		VehicleLoopSound tracksRoll;
		VehicleLoopSound turretTraverse;
		VehicleLoopSound blowoutFire;
		VehicleLoopSound wreckFire;
		VehicleLoopSound fieldRepair;
		TraverseEnvelopeState traverseEnv = TraverseEnvelopeState.SILENT;
		float lastTurretYawRad;
		float lastTurretPitchRad;
		boolean turretSampled;

		void stopAll(SoundManager soundManager) {
			stopOne(engineIdle, soundManager);
			stopOne(engineHigh, soundManager);
			stopOne(tracksRoll, soundManager);
			stopOne(turretTraverse, soundManager);
			stopOne(blowoutFire, soundManager);
			stopOne(wreckFire, soundManager);
			stopOne(fieldRepair, soundManager);
			engineKind = null;
			chassisKind = null;
			engineIdle = null;
			engineHigh = null;
			tracksRoll = null;
			turretTraverse = null;
			blowoutFire = null;
			wreckFire = null;
			fieldRepair = null;
			traverseEnv = TraverseEnvelopeState.SILENT;
		}
	}

	public enum HeadsetAlertKind {
		NONE,
		LINK_LOST,
		FIBER_SNAPPED,
		OPTICAL_LOCK
	}

	public record HeadsetAlertState(int uavId, boolean linkLost, boolean fiberSnapped, boolean opticalLocked) {
		public static final HeadsetAlertState INACTIVE = new HeadsetAlertState(-1, false, false, false);
	}

	public record HeadsetAlertDecision(HeadsetAlertKind alert, HeadsetAlertState nextState) {
	}

	private record DelayedSound(
		long dueNs,
		SoundEvent event,
		float volume,
		float pitch,
		double x,
		double y,
		double z
	) {
	}

	static final class PairedEventSlot {
		final int kindTag;
		int seenMask;
		final double x;
		final double y;
		final double z;
		final long expiresNs;

		PairedEventSlot(int kindTag, int seenMask, double x, double y, double z, long expiresNs) {
			this.kindTag = kindTag;
			this.seenMask = seenMask;
			this.x = x;
			this.y = y;
			this.z = z;
			this.expiresNs = expiresNs;
		}
	}

	record DetonationMarker(
		DetonationSourceKind sourceKind,
		int id,
		double x,
		double y,
		double z,
		long expiresNs
	) {
	}

	private static final class UavLoops {
		final AcousticTrackBuffer track = new AcousticTrackBuffer();
		UavStateEntry lastRecordedEntry;
		RetardedLoopSound primaryLoop;
		RetardedLoopSound secondaryLoop;
		int cachedOccludingBlocks;
		double cachedGroundY;
		long lastOcclusionCheckNs = Long.MIN_VALUE;

		void stopAll(SoundManager soundManager) {
			stopRetardedOne(primaryLoop, soundManager);
			stopRetardedOne(secondaryLoop, soundManager);
			primaryLoop = null;
			secondaryLoop = null;
		}
	}

	private final ClientWorldState worldState;
	private final VehicleAssetRegistry assetRegistry;
	private final UavCameraState uavCameraState;
	private final Map<Integer, VehicleLoops> loopsByVehicle = new HashMap<>();
	private final Map<Integer, UavLoops> loopsByUav = new HashMap<>();
	private final Map<Integer, Long> lastMgSoundMsByVehicle = new HashMap<>();
	private final Map<Integer, Long> lastSmokeSoundMsByVehicle = new HashMap<>();
	private final Map<Integer, Float> lastReloadByVehicle = new HashMap<>();
	private final Map<Integer, Optional<Float>> lastLrfByVehicle = new HashMap<>();
	private final Map<Integer, Integer> lastExtFlagsByVehicle = new HashMap<>();
	private final Map<Integer, Integer> lastNpcEventSeqById = new HashMap<>();
	private final Map<Integer, Integer> prevAudioLauncherStateById = new HashMap<>();
	private final Map<Integer, Long> lastGrenadeBounceNsById = new HashMap<>();
	private final Map<Integer, TrackedProjectileAudio> trackedProjectiles = new LinkedHashMap<>();
	private final Set<Integer> flybyPlayedProjectiles = new HashSet<>();
	private final Set<Integer> whistlePlayedProjectiles = new HashSet<>();
	private final Map<Integer, VehicleLoopSound> jammerHumLoops = new HashMap<>();
	private final Set<Integer> seenMountedJammerIds = new HashSet<>();
	private final Set<Integer> seenDestroyedJammerIds = new HashSet<>();
	private final ArrayDeque<DelayedSound> delayedSounds = new ArrayDeque<>();
	private final ArrayDeque<PairedEventSlot> recentLaunchSlots = new ArrayDeque<>();
	private final ArrayDeque<PairedEventSlot> recentBlastSlots = new ArrayDeque<>();
	private final ArrayDeque<DetonationMarker> audioDetonationMarkers = new ArrayDeque<>();
	private final ArrayDeque<Long> shrapnelPingTimestampsNs = new ArrayDeque<>();
	private boolean jammerSyncInitialized;
	private final ConcussionAudioMixer concussionAudioMixer = new ConcussionAudioMixer();
	private RetardedLoopSound radioStaticLoop;
	private HeadsetAlertState headsetAlertState = HeadsetAlertState.INACTIVE;
	private double prevListenerX;
	private double prevListenerY;
	private double prevListenerZ;
	private long prevListenerNs;
	private boolean prevListenerCameraActive;
	private boolean hasPrevListener;
	private final MedicalAudioController medicalAudioController = new MedicalAudioController();
	private final DelayedAcousticQueue<QueuedWeaponShot> weaponShotQueue = new DelayedAcousticQueue<>();
	private final ArrayDeque<Long> recentIndoorUnsuppressedShotsMs = new ArrayDeque<>();
	private long earFlinchUntilMs = Long.MIN_VALUE;
	private long lastIndoorRingingTriggerMs = Long.MIN_VALUE;
	private SeatBinding lastLocalSeat;
	private long lastImpactSoundMs = Long.MIN_VALUE;
	private long lastCrewVoiceMs = Long.MIN_VALUE;
	private int lastCrewVoicePriority = Integer.MIN_VALUE;
	private SoundInstance activeCrewVoiceInstance;
	private int pitchJitterCounter;

	public Sector0AudioEngine(ClientWorldState worldState) {
		this(worldState, null, UavCameraState.shared());
	}

	public Sector0AudioEngine(ClientWorldState worldState, VehicleAssetRegistry assetRegistry) {
		this(worldState, assetRegistry, UavCameraState.shared());
	}

	public Sector0AudioEngine(
		ClientWorldState worldState,
		VehicleAssetRegistry assetRegistry,
		UavCameraState uavCameraState
	) {
		this.worldState = Objects.requireNonNull(worldState, "worldState");
		this.assetRegistry = assetRegistry;
		this.uavCameraState = uavCameraState != null ? uavCameraState : UavCameraState.shared();
	}

	/**
	 * Pure-math continuous loop mixer (unit-testable without OpenAL).
	 */
	public static VehicleLoopMix computeLoopMix(
		float rpm,
		float speedMps,
		float trackSlip,
		float turretAngularSpeedRadPerSec,
		boolean isBlowoutVenting,
		boolean isFireActive,
		boolean isInsideVehicle,
		boolean isKnockedOut
	) {
		float safeRpm = finiteOrZero(rpm);
		float safeSpeed = Math.abs(finiteOrZero(speedMps));
		float safeSlip = Math.abs(finiteOrZero(trackSlip));
		float safeTurretAng = Math.abs(finiteOrZero(turretAngularSpeedRadPerSec));

		float blowoutVol = isBlowoutVenting ? (isInsideVehicle ? 0.55f : 0.85f) : 0.0f;
		float wreckFireVol = isFireActive ? (isInsideVehicle ? 0.48f : 0.74f) : 0.0f;
		if (isKnockedOut) {
			return new VehicleLoopMix(0.0f, 1.0f, 0.0f, 1.0f, 0.0f, 1.0f, 0.0f, 1.0f, blowoutVol, wreckFireVol);
		}

		float interiorGain = isInsideVehicle ? 0.55f : 1.0f;
		float rpmNorm = Math.clamp((safeRpm - 750.0f) / (3000.0f - 750.0f), 0.0f, 1.0f);

		float idleVol = (0.85f * (1.0f - 0.72f * rpmNorm)) * interiorGain;
		float idlePitch = 0.88f + 0.34f * rpmNorm;
		float highVol = (0.95f * (rpmNorm * rpmNorm * 0.55f + rpmNorm * 0.45f)) * interiorGain;
		float highPitch = 0.78f + 0.56f * rpmNorm;

		float tracksVol;
		float tracksPitch;
		if (safeSpeed < 0.35f && safeSlip < 0.12f) {
			tracksVol = 0.0f;
			tracksPitch = 0.85f;
		} else {
			float trackNorm = Math.clamp(Math.max(safeSpeed / 14.0f, safeSlip * 0.85f), 0.0f, 1.0f);
			tracksVol = (0.18f + 0.78f * trackNorm) * interiorGain;
			tracksPitch = 0.78f + 0.52f * trackNorm;
		}

		float traverseVol;
		float traversePitch;
		if (safeTurretAng <= TURRET_TRAVERSE_THRESHOLD_RAD_S) {
			traverseVol = 0.0f;
			traversePitch = 0.90f;
		} else {
			float travNorm = Math.clamp((safeTurretAng - TURRET_TRAVERSE_THRESHOLD_RAD_S) / 0.65f, 0.0f, 1.0f);
			float travGain = isInsideVehicle ? 0.46f : 0.34f;
			traverseVol = (0.12f + 0.56f * travNorm) * travGain;
			traversePitch = 0.86f + 0.22f * travNorm;
		}

		return new VehicleLoopMix(
			idleVol, idlePitch,
			highVol, highPitch,
			tracksVol, tracksPitch,
			traverseVol, traversePitch,
			blowoutVol, wreckFireVol
		);
	}

	/**
	 * Smooth hysteresis + attack/coast-down envelope for electro-hydraulic turret traverse audio.
	 * Ignores micro-nudges below {@link #TURRET_TRAVERSE_ENGAGE_RAD_S} and gently fades volume &
	 * coasts motor pitch down on stop so small aim corrections never cut off abruptly.
	 */
	public static TraverseEnvelopeState stepTraverseEnvelope(
		TraverseEnvelopeState prev,
		float rawTurretAngSpeedRadPerSec,
		boolean isInsideVehicle,
		boolean isKnockedOut,
		float dt
	) {
		TraverseEnvelopeState cur = prev != null ? prev : TraverseEnvelopeState.SILENT;
		if (isKnockedOut || !Float.isFinite(dt) || dt <= 0.0f) {
			return TraverseEnvelopeState.SILENT;
		}
		float safeDt = Math.min(dt, 0.25f);
		float safeRaw = Math.abs(finiteOrZero(rawTurretAngSpeedRadPerSec));
		float angRate = safeRaw > cur.smoothedAngSpeed() ? 14.0f : 6.0f;
		float angAlpha = 1.0f - (float) Math.exp(-angRate * safeDt);
		float smoothedAng = cur.smoothedAngSpeed() + (safeRaw - cur.smoothedAngSpeed()) * angAlpha;

		boolean engaged = cur.engaged()
			? smoothedAng > TURRET_TRAVERSE_SUSTAIN_RAD_S
			: smoothedAng >= TURRET_TRAVERSE_ENGAGE_RAD_S;

		float targetVol;
		float targetPitch;
		if (engaged) {
			float travNorm = Math.clamp(
				(smoothedAng - TURRET_TRAVERSE_SUSTAIN_RAD_S) / 0.72f,
				0.0f,
				1.0f
			);
			float travGain = isInsideVehicle ? 0.42f : 0.30f;
			// Smooth curve starting at 0.0 (no sudden step jump when gently traversing).
			float curved = (float) Math.pow(travNorm, 0.76);
			targetVol = curved * travGain;
			targetPitch = 0.86f + 0.22f * travNorm;
		} else {
			targetVol = 0.0f;
			targetPitch = TRAVERSE_PITCH_COAST_MIN;
		}

		float volRate = targetVol > cur.volume() ? TRAVERSE_ATTACK_RATE_PER_S : TRAVERSE_RELEASE_RATE_PER_S;
		float volAlpha = 1.0f - (float) Math.exp(-volRate * safeDt);
		float nextVol = cur.volume() + (targetVol - cur.volume()) * volAlpha;
		if (!engaged && nextVol < LOOP_ACTIVE_EPS * 0.75f) {
			nextVol = 0.0f;
		}

		float pitchRate = engaged ? 7.5f : 3.2f;
		float pitchAlpha = 1.0f - (float) Math.exp(-pitchRate * safeDt);
		float nextPitch = cur.pitch() + (targetPitch - cur.pitch()) * pitchAlpha;

		return new TraverseEnvelopeState(nextVol, nextPitch, smoothedAng, engaged);
	}

	/**
	 * Acoustic propagation delay in seconds: {@code 0 s} at {@code <= 30 m}, {@code dist / 343.0 s} beyond.
	 */
	public static float speedOfSoundDelaySeconds(double distanceM) {
		if (!Double.isFinite(distanceM) || distanceM <= SOUND_DELAY_THRESHOLD_M) {
			return 0.0f;
		}
		return (float) (distanceM / SPEED_OF_SOUND_MPS);
	}

	public static int speedOfSoundDelayTicks(double distanceM) {
		return Math.clamp(Math.round(speedOfSoundDelaySeconds(distanceM) * 20.0f), 0, 120);
	}

	/**
	 * Continuous sub-tick acoustic wave delay without the legacy 30 m deadzone.
	 */
	public static float waveArrivalDelaySeconds(double distanceM) {
		if (!Double.isFinite(distanceM) || distanceM <= 0.0) {
			return 0.0f;
		}
		return Math.clamp((float) (distanceM / SPEED_OF_SOUND_MPS), 0.0f, MAX_WAVE_DELAY_S);
	}

	public static float computeOperatorWorldDuckGain(boolean uavCameraActive) {
		return uavCameraActive ? OPERATOR_WORLD_DUCK_GAIN : 1.0f;
	}

	public static float computeWorldDuckGain(float concussionDuckGain, boolean uavCameraActive) {
		float conc = Float.isFinite(concussionDuckGain) ? Math.clamp(concussionDuckGain, 0.0f, 1.0f) : 1.0f;
		return conc * computeOperatorWorldDuckGain(uavCameraActive);
	}

	public float effectiveWorldDuckGain() {
		float base = computeWorldDuckGain(concussionAudioMixer.worldDuckGain(), uavCameraState.isActive());
		float drugIntensity = Math.max(
			MedicalShaderBridge.adrenalineIntensity01(),
			MedicalShaderBridge.morphineIntensity01()
		);
		if (drugIntensity > 0.01f) {
			base *= (1.0f - 0.15f * drugIntensity);
		}
		long nowMs = System.currentTimeMillis();
		if (earFlinchUntilMs != Long.MIN_VALUE && nowMs < earFlinchUntilMs) {
			return base * 0.55f;
		}
		return base;
	}

	public static boolean isSoundDuckedByOperatorCamera(SoundEvent event) {
		if (event == null) {
			return false;
		}
		// Note: UAV_DROP_SERVO_CLICK ducks when heard acoustically in the world; local operator feed uses playLocalNonPositional.
		return event != EW_RADIO_STATIC_LOOP
			&& event != EW_SIGNAL_LOST_BEEP
			&& event != UI_UAV_LAUNCH_BEEP
			&& event != RADIO_KNOB_TICK
			&& event != RADIO_BUTTON_PRESS
			&& event != RADIO_TOGGLE_CLUNK
			&& event != RADIO_POWER_ON
			&& event != RADIO_POWER_OFF
			&& event != RADIO_PTT_CLICK_IN
			&& event != RADIO_PTT_CLICK_OUT
			&& event != SPOT_HIT
			&& event != SPOT_MISS
			&& event != CONCUSSION_RING;
	}

	/**
	 * Matches {@code sounds.json} {@code attenuation_distance} 1:1 so OpenAL does not retain silent
	 * zero-gain channels outside linear cutoff.
	 */
	public static double uavLoopAttenuationDistanceM(String specId) {
		if (specId == null) {
			return 0.0;
		}
		return switch (specId) {
			case UavAssetRegistry.ID_SHAHED_136 -> 1000.0;
			case UavAssetRegistry.ID_RQ20_PUMA -> 360.0;
			case UavAssetRegistry.ID_LANCET_3 -> 520.0;
			case UavAssetRegistry.ID_FPV_QUAD_10 -> 260.0;
			case UavAssetRegistry.ID_MAVIC_3T -> 180.0;
			default -> 0.0;
		};
	}

	public static Vec3 selectListenerPosition(boolean uavCameraActive, Vec3 cameraPos, Vec3 playerEyePos) {
		if (uavCameraActive && playerEyePos != null) {
			return playerEyePos;
		}
		return cameraPos != null ? cameraPos : playerEyePos;
	}

	public static float computeFpvThrottlePitch(float throttle01) {
		float safe = Float.isFinite(throttle01) ? Math.clamp(throttle01, 0.0f, 1.0f) : 0.0f;
		return 0.80f + 0.65f * safe;
	}

	public static float computeFpvLoopPitch(float dopplerRatio, float throttle01) {
		float safeDoppler = Float.isFinite(dopplerRatio)
			? Math.clamp(dopplerRatio, AcousticTrackBuffer.MIN_DOPPLER, AcousticTrackBuffer.MAX_DOPPLER)
			: 1.0f;
		return Math.clamp(safeDoppler * computeFpvThrottlePitch(throttle01), 0.50f, 2.0f);
	}

	public static float estimateFpvThrottleFromRpm(float propRpm) {
		if (!Float.isFinite(propRpm) || propRpm <= 1.0f) {
			return 0.0f;
		}
		// Matches quad_flight.rs fpv_quad_10 RPM envelope: 1470 RPM Acro idle to 6500 RPM max dive/boost.
		return Math.clamp((propRpm - 1470.0f) / (6500.0f - 1470.0f), 0.0f, 1.0f);
	}

	public static float computeRadioStaticVolume(
		boolean uavCameraActive,
		boolean fiberOptic,
		boolean fiberSnapped,
		float linkQ
	) {
		if (!uavCameraActive) {
			return 0.0f;
		}
		if (fiberOptic && !fiberSnapped) {
			return 0.0f;
		}
		float effectiveLinkQ = (fiberOptic && fiberSnapped)
			? 0.0f
			: (Float.isFinite(linkQ) ? Math.clamp(linkQ, 0.0f, 1.0f) : 1.0f);
		float noise = Math.clamp(1.0f - effectiveLinkQ, 0.0f, 1.0f);
		return noise <= 0.01f ? 0.0f : noise * 0.90f;
	}

	public static HeadsetAlertDecision evaluateHeadsetAlert(
		HeadsetAlertState prev,
		boolean uavCameraActive,
		int uavId,
		float linkQ,
		boolean fiberOptic,
		boolean fiberSnapped,
		boolean opticalLocked
	) {
		if (!uavCameraActive || uavId <= 0) {
			return new HeadsetAlertDecision(HeadsetAlertKind.NONE, HeadsetAlertState.INACTIVE);
		}
		HeadsetAlertState cur = (prev != null && prev.uavId() == uavId)
			? prev
			: new HeadsetAlertState(uavId, false, false, false);
		boolean nowFiberSnapped = fiberOptic && fiberSnapped;
		float safeQ = Float.isFinite(linkQ) ? Math.clamp(linkQ, 0.0f, 1.0f) : 1.0f;
		boolean nowLinkLost = !fiberOptic && (safeQ <= 0.08f || (cur.linkLost() && safeQ < 0.14f));
		HeadsetAlertKind alert = HeadsetAlertKind.NONE;
		if (nowFiberSnapped && !cur.fiberSnapped()) {
			alert = HeadsetAlertKind.FIBER_SNAPPED;
		} else if (nowLinkLost && !cur.linkLost()) {
			alert = HeadsetAlertKind.LINK_LOST;
		} else if (opticalLocked && !cur.opticalLocked()) {
			alert = HeadsetAlertKind.OPTICAL_LOCK;
		}
		return new HeadsetAlertDecision(
			alert,
			new HeadsetAlertState(uavId, nowLinkLost, nowFiberSnapped, opticalLocked)
		);
	}

	public static boolean isShrapnelArmorHit(ProjectileImpact impact, boolean spawnedBallistic) {
		return impact != null
			&& !spawnedBallistic
			&& impact.hitVehicleId().isPresent()
			&& (impact.kind() == ImpactKind.RICOCHET || impact.kind() == ImpactKind.NON_PENETRATION)
			&& (!Float.isFinite(impact.caliberMm()) || impact.caliberMm() <= 0.0f)
			&& (!Float.isFinite(impact.tntEqKg()) || impact.tntEqKg() <= 0.0f);
	}

	public static float selectGrenadeBouncePitch(float jitter01) {
		float safe = Float.isFinite(jitter01) ? Math.clamp(jitter01, 0.0f, 1.0f) : 0.5f;
		return 0.90f + 0.25f * safe;
	}

	public static float computeShrapnelWhizDelaySeconds(double distanceM) {
		if (!Double.isFinite(distanceM) || distanceM <= 0.0) {
			return 0.0f;
		}
		return Math.clamp((float) (distanceM / 950.0), 0.0f, 1.5f);
	}

	public static SoundEvent selectFireSound(float caliberMm, boolean isLocalSeatedVehicle) {
		return selectFireSound(caliberMm, null, false, isLocalSeatedVehicle);
	}

	public static SoundEvent selectFireSound(
		float caliberMm,
		WeaponRole weaponRole,
		boolean isRocket,
		boolean isLocalSeatedVehicle
	) {
		if (weaponRole == WeaponRole.MLRS_LAUNCHER || isRocket) {
			return (Float.isFinite(caliberMm) && caliberMm >= 200.0f) ? HIMARS_LAUNCH : GRAD_LAUNCH;
		}
		if (weaponRole == WeaponRole.ARTILLERY_HOWITZER || (Float.isFinite(caliberMm) && caliberMm >= 145.0f)) {
			return isLocalSeatedVehicle ? HOWITZER_155_INT : HOWITZER_155_EXT;
		}
		if (!Float.isFinite(caliberMm) || caliberMm >= 40.0f) {
			return isLocalSeatedVehicle ? CANNON_120MM_INT : CANNON_120MM_EXT;
		}
		return caliberMm <= 9.0f ? MG_COAX : MG_CROWS;
	}

	public static float cannonCaliberPitchFactor(float caliberMm) {
		if (!Float.isFinite(caliberMm)) {
			return 1.0f;
		}
		return Math.clamp(120.0f / Math.max(40.0f, caliberMm), 0.90f, 1.12f);
	}

	public static SoundEvent selectImpactSound(ImpactKind kind) {
		return selectImpactSound(kind, 0.0f, false, 0.0f);
	}

	public static SoundEvent selectImpactSound(
		ImpactKind kind,
		float caliberMm,
		boolean isRocket,
		float blastRadiusM
	) {
		Objects.requireNonNull(kind, "kind");
		if (kind == ImpactKind.TERRAIN_BLAST || kind == ImpactKind.PENETRATION) {
			if (isRocket) {
				return (Float.isFinite(caliberMm) && caliberMm >= 200.0f) ? IMPACT_HEAVY : IMPACT_GRAD;
			}
			boolean hasKnownRadius = Float.isFinite(blastRadiusM) && blastRadiusM > 0.0f;
			boolean heavyBlast = (hasKnownRadius && blastRadiusM >= 8.0f)
				|| (!hasKnownRadius && Float.isFinite(caliberMm) && caliberMm >= 145.0f);
			if (heavyBlast) {
				return IMPACT_HEAVY;
			}
		}
		return switch (kind) {
			case PENETRATION, BLOWOUT, TURRET_TOSS, TERRAIN_BLAST -> IMPACT_PEN;
			case RICOCHET -> IMPACT_RICOCHET;
			case NON_PENETRATION -> IMPACT_NONPEN;
		};
	}

	public static SoundEvent selectSmokeSound(float radiusM, boolean blocksThermal) {
		if (!blocksThermal) {
			return null;
		}
		return (Float.isFinite(radiusM) && radiusM >= 10.0f) ? SMOKE_BURST : SMOKE_LAUNCH;
	}

	public static SoundEvent selectRollingLoopSound(ChassisKind chassisKind) {
		return chassisKind == ChassisKind.WHEELED ? TIRES_ROLL : TRACKS_ROLL;
	}

	public static SoundEvent selectExtFlagTransitionSound(int prevExtFlags, int currExtFlags) {
		int deployMask = Sector0Flags.EXT_FLAG_DEPLOYING | Sector0Flags.EXT_FLAG_UNDEPLOYING;
		if ((prevExtFlags & deployMask) == 0 && (currExtFlags & deployMask) != 0) {
			return SPADE_HYDRAULICS;
		}
		if ((prevExtFlags & Sector0Flags.EXT_FLAG_POD_RELOADING) == 0
			&& (currExtFlags & Sector0Flags.EXT_FLAG_POD_RELOADING) != 0) {
			return CRANE_RELOAD;
		}
		return null;
	}

	public static SoundEvent selectSpotFeedbackSound(boolean hit) {
		return hit ? SPOT_HIT : SPOT_MISS;
	}

	public static SoundEvent selectIncomingProjectileSound(
		boolean motorBurning,
		float caliberMm,
		float vyMps,
		double distToListenerM
	) {
		if (!Double.isFinite(distToListenerM) || distToListenerM < 0.0) {
			return null;
		}
		if (motorBurning && distToListenerM <= ROCKET_FLYBY_RANGE_M) {
			return ROCKET_FLYBY;
		}
		if (!motorBurning
			&& Float.isFinite(caliberMm) && caliberMm >= 145.0f
			&& Float.isFinite(vyMps) && vyMps < SHELL_WHISTLE_MIN_DESCENT_VY
			&& distToListenerM <= SHELL_WHISTLE_RANGE_M) {
			return SHELL_WHISTLE;
		}
		return null;
	}

	public static SoundEvent selectCasingBounceSound(float caliberMm) {
		return (Float.isFinite(caliberMm) && caliberMm >= 145.0f) ? CASING_152_CLANG : null;
	}

	public static SoundEvent selectSmallArmsCasingBounceSound(float caliberMm) {
		if (!Float.isFinite(caliberMm) || caliberMm <= 0.0f || caliberMm > 15.0f) {
			return null;
		}
		return caliberMm <= 5.50f ? WEAPON_CASING_545_BOUNCE : WEAPON_CASING_556_BOUNCE;
	}

	public static SoundEvent selectWeaponShotSound(int weaponKind, boolean local1P, boolean suppressed) {
		return switch (weaponKind) {
			case 1 -> suppressed
				? (local1P ? WEAPON_M4A1_SHOT_SUPPRESSED_1P : WEAPON_M4A1_SHOT_SUPPRESSED)
				: (local1P ? WEAPON_M4A1_SHOT_1P : WEAPON_M4A1_SHOT_NEAR);
			case 2 -> suppressed
				? (local1P ? WEAPON_AWM_SHOT_SUPPRESSED_1P : WEAPON_AWM_SHOT_SUPPRESSED)
				: (local1P ? WEAPON_AWM_SHOT_1P : WEAPON_AWM_SHOT_NEAR);
			case 3 -> suppressed
				? (local1P ? WEAPON_SVDS_SHOT_SUPPRESSED_1P : WEAPON_SVDS_SHOT_SUPPRESSED)
				: (local1P ? WEAPON_SVDS_SHOT_1P : WEAPON_SVDS_SHOT_NEAR);
			case 4 -> suppressed
				? (local1P ? WEAPON_GLOCK17_SHOT_SUPPRESSED_1P : WEAPON_GLOCK17_SHOT_SUPPRESSED)
				: (local1P ? WEAPON_GLOCK17_SHOT_1P : WEAPON_GLOCK17_SHOT_NEAR);
			case 5 -> suppressed
				? (local1P ? WEAPON_DEAGLE_SHOT_SUPPRESSED_1P : WEAPON_DEAGLE_SHOT_SUPPRESSED)
				: (local1P ? WEAPON_DEAGLE_SHOT_1P : WEAPON_DEAGLE_SHOT_NEAR);
			case 6 -> suppressed
				? (local1P
					? TARKOV_ART09_SOUNDS.get("weapon.tarkov_art09_m3_sil_1p")
					: TARKOV_ART09_SOUNDS.get("weapon.tarkov_art09_m3_sil_3p"))
				: (local1P
					? TARKOV_ART09_SOUNDS.get("weapon.tarkov_art09_shotgun_shot_1p_1")
					: TARKOV_ART09_SOUNDS.get("weapon.tarkov_art09_shotgun_shot_3p"));
			default -> suppressed
				? (local1P ? WEAPON_AK12_SHOT_SUPPRESSED_1P : WEAPON_AK12_SHOT_SUPPRESSED)
				: (local1P ? WEAPON_AK12_SHOT_1P : WEAPON_AK12_SHOT_NEAR);
		};
	}

	public void playHeadPopSound(Minecraft mc, double x, double y, double z) {
		if (mc == null || mc.getSoundManager() == null) {
			return;
		}
		SoundManager sm = mc.getSoundManager();
		double dist = distanceToListener(mc, x, y, z);
		if (dist > 64.0) {
			return;
		}
		float vol = Math.clamp((float) (1.20 - dist * 0.014), 0.18f, 1.25f);
		float pitch = 0.92f + nextJitter01() * 0.16f;
		playPositional(sm, WEAPON_HEAD_POP, vol, pitch, x, y, z);
		playPositional(sm, WEAPON_IMPACT_FLESH, vol * 0.72f, 0.76f + nextJitter01() * 0.10f, x, y, z);
	}

	/**
	 * 3-tier small-arms acoustic crossfade (Spec §7.5B):
	 * Near ({@code 0-35 m}), Mid ({@code 35-160 m}), Far ({@code 160-450 m}), suppressed cutoff {@code 95 m},
	 * and subsonic {@code 5.45 УС + suppressor} bolt-clack cutoff {@code 28 m}.
	 */
	public static DistanceTierWeights computeSmallArmsDistanceMix(
		double distM,
		boolean suppressed,
		boolean subsonic
	) {
		double d = Double.isFinite(distM) ? Math.max(0.0, distM) : 0.0;
		if (suppressed && subsonic) {
			if (d >= 28.0) {
				return new DistanceTierWeights(0.0f, 0.0f, 0.0f, 28.0f, false);
			}
			float fade = (float) Math.clamp(1.0 - d / 28.0, 0.0, 1.0);
			return new DistanceTierWeights(fade, 0.0f, 0.0f, 28.0f, true);
		}
		if (suppressed) {
			if (d >= 95.0) {
				return new DistanceTierWeights(0.0f, 0.0f, 0.0f, 95.0f, false);
			}
			float fade = (float) Math.clamp(1.0 - (d / 95.0) * 0.85, 0.10, 1.0);
			return new DistanceTierWeights(fade, 0.0f, 0.0f, 95.0f, false);
		}
		if (d >= 450.0) {
			return new DistanceTierWeights(0.0f, 0.0f, 0.0f, 450.0f, false);
		}
		float nearW = 1.0f - smoothstep01((float) ((d - 25.0) / 25.0)); // 1.0 up to 25m, fades 25..50m
		float midFadeIn = smoothstep01((float) ((d - 25.0) / 25.0));
		float midFadeOut = 1.0f - smoothstep01((float) ((d - 140.0) / 40.0)); // fades 140..180m
		float midW = midFadeIn * midFadeOut;
		float farFadeIn = smoothstep01((float) ((d - 140.0) / 40.0));
		float farFadeOut = 1.0f - smoothstep01((float) ((d - 340.0) / 110.0));
		float farW = farFadeIn * farFadeOut;
		return new DistanceTierWeights(nearW, midW, farW, 450.0f, false);
	}

	/**
	 * 3-ray voxel wall occlusion &amp; doorway diffraction probe (Spec §7.5B):
	 * <ul>
	 *   <li>Direct path clear: {@code gain = 1.0}, unmuffled.</li>
	 *   <li>Direct blocked, lateral {@code ±1.5 m} ray clear (open doorway/window): {@code gain = 0.72}, unmuffled.</li>
	 *   <li>All 3 paths blocked by {@code N} solid blocks: {@code gain = 0.55^N}, {@code muffled = true} ({@code _muffled}).</li>
	 * </ul>
	 */
	public static OcclusionResult evaluateWallOcclusion(
		double sx, double sy, double sz,
		double lx, double ly, double lz,
		SolidBlockQuery world
	) {
		if (world == null
			|| !Double.isFinite(sx) || !Double.isFinite(sy) || !Double.isFinite(sz)
			|| !Double.isFinite(lx) || !Double.isFinite(ly) || !Double.isFinite(lz)) {
			return OcclusionResult.CLEAR;
		}
		double dx = lx - sx;
		double dy = ly - sy;
		double dz = lz - sz;
		double dist = Math.sqrt(dx * dx + dy * dy + dz * dz);
		if (dist < 1.2) {
			return OcclusionResult.CLEAR;
		}

		int directHits = countSolidBlocksAlongSegment(sx, sy, sz, lx, ly, lz, world, true, true);
		if (directHits == 0) {
			return OcclusionResult.CLEAR;
		}

		// Lateral ±1.5 m diffraction probe perpendicular to horizontal line-of-sight.
		double horiz = Math.hypot(dx, dz);
		double sideX = horiz > 1e-4 ? (-dz / horiz) * 1.5 : 1.5;
		double sideZ = horiz > 1e-4 ? (dx / horiz) * 1.5 : 0.0;
		double midX = (sx + lx) * 0.5;
		double midY = (sy + ly) * 0.5;
		double midZ = (sz + lz) * 0.5;

		// Check waypoint block once on segment 1 (skipEnd=false) and skip it on segment 2 (skipStart=true).
		int leftHits = countSolidBlocksAlongSegment(sx, sy, sz, midX + sideX, midY, midZ + sideZ, world, true, false)
			+ countSolidBlocksAlongSegment(midX + sideX, midY, midZ + sideZ, lx, ly, lz, world, true, true);
		if (leftHits == 0) {
			return new OcclusionResult(DOORWAY_DIFFRACTION_GAIN, false, directHits, true);
		}
		int rightHits = countSolidBlocksAlongSegment(sx, sy, sz, midX - sideX, midY, midZ - sideZ, world, true, false)
			+ countSolidBlocksAlongSegment(midX - sideX, midY, midZ - sideZ, lx, ly, lz, world, true, true);
		if (rightHits == 0) {
			return new OcclusionResult(DOORWAY_DIFFRACTION_GAIN, false, directHits, true);
		}

		int effectiveBlocks = Math.max(1, Math.min(directHits, Math.min(leftHits, rightHits)));
		float gain = (float) Math.pow(WALL_OCCLUSION_PER_BLOCK, effectiveBlocks);
		return new OcclusionResult(gain, true, effectiveBlocks, false);
	}

	private static int countSolidBlocksAlongSegment(
		double ax, double ay, double az,
		double bx, double by, double bz,
		SolidBlockQuery world,
		boolean skipStartVoxel,
		boolean skipEndVoxel
	) {
		double dx = bx - ax;
		double dy = by - ay;
		double dz = bz - az;
		double len = Math.sqrt(dx * dx + dy * dy + dz * dz);
		if (len < 0.8) {
			return 0;
		}
		int steps = Math.max(2, (int) Math.ceil(len / 0.30));
		int startBx = (int) Math.floor(ax);
		int startBy = (int) Math.floor(ay);
		int startBz = (int) Math.floor(az);
		int endBx = (int) Math.floor(bx);
		int endBy = (int) Math.floor(by);
		int endBz = (int) Math.floor(bz);
		int lastBx = Integer.MIN_VALUE;
		int lastBy = Integer.MIN_VALUE;
		int lastBz = Integer.MIN_VALUE;
		int solidCount = 0;

		for (int i = 0; i <= steps; i++) {
			double t = (double) i / (double) steps;
			double px = ax + dx * t;
			double py = ay + dy * t;
			double pz = az + dz * t;
			int cx = (int) Math.floor(px);
			int cy = (int) Math.floor(py);
			int cz = (int) Math.floor(pz);
			if (cx == lastBx && cy == lastBy && cz == lastBz) {
				continue;
			}
			lastBx = cx;
			lastBy = cy;
			lastBz = cz;
			if ((skipStartVoxel && cx == startBx && cy == startBy && cz == startBz)
				|| (skipEndVoxel && cx == endBx && cy == endBy && cz == endBz)) {
				continue;
			}
			if (world.isSolid(cx, cy, cz)) {
				solidCount++;
				if (solidCount >= 8) {
					break;
				}
			}
		}
		return solidCount;
	}

	public static SoundEvent selectWeaponImpactSound(int materialClass) {
		return switch (materialClass) {
			case 0 -> WEAPON_IMPACT_GLASS;
			case 1, 2 -> WEAPON_IMPACT_WOOD;
			case 3, 7 -> WEAPON_IMPACT_DIRT;
			case 4, 5 -> WEAPON_IMPACT_STONE;
			case 6 -> WEAPON_IMPACT_METAL;
			case 8 -> WEAPON_IMPACT_FLESH;
			default -> WEAPON_IMPACT_STONE;
		};
	}

	public static SoundEvent selectWeaponRicochetSound(int materialClass) {
		return materialClass == 6 ? WEAPON_RICOCHET_METAL : WEAPON_RICOCHET_STONE;
	}

	/**
	 * Tracks rapid unsuppressed indoor rifle gunfire ({@code >= 8} shots in {@code 1.5 s} inside
	 * {@code enclosure > 0.75}) and triggers mild temporary ear ringing on {@code concussion}.
	 */
	public boolean recordIndoorUnsuppressedShot(
		long nowMs,
		float enclosure01,
		boolean suppressed,
		boolean seatEnclosed,
		ConcussionController concussion
	) {
		if (suppressed || seatEnclosed || enclosure01 <= INDOOR_RINGING_ENCLOSURE_THRESHOLD) {
			return false;
		}
		recentIndoorUnsuppressedShotsMs.addLast(nowMs);
		while (!recentIndoorUnsuppressedShotsMs.isEmpty()
			&& nowMs - recentIndoorUnsuppressedShotsMs.peekFirst() > INDOOR_RINGING_WINDOW_MS) {
			recentIndoorUnsuppressedShotsMs.pollFirst();
		}
		if (recentIndoorUnsuppressedShotsMs.size() >= INDOOR_RINGING_SHOT_COUNT
			&& (lastIndoorRingingTriggerMs == Long.MIN_VALUE || nowMs - lastIndoorRingingTriggerMs >= 900L)) {
			lastIndoorRingingTriggerMs = nowMs;
			if (concussion != null) {
				concussion.addAcousticMild(INDOOR_RINGING_MILD_AMOUNT, false);
			}
			return true;
		}
		return false;
	}

	private static float smoothstep01(float x) {
		float c = Math.clamp(x, 0.0f, 1.0f);
		return c * c * (3.0f - 2.0f * c);
	}

	public static SoundEvent selectEngineIdleSound(EngineKind engineKind) {
		return engineKind == EngineKind.DIESEL ? DIESEL_IDLE : TURBINE_IDLE;
	}

	public static SoundEvent selectEngineHighSound(EngineKind engineKind) {
		return engineKind == EngineKind.DIESEL ? DIESEL_HIGH : TURBINE_HIGH;
	}

	public static SoundEvent selectReloadSound(boolean hasManualLoader) {
		return hasManualLoader ? RELOAD_LOCK : RELOAD_AUTOLOADER;
	}

	public static boolean vehicleHasManualLoader(VehicleSpec spec) {
		if (spec == null) {
			return true;
		}
		for (ModuleDef module : spec.modules()) {
			if (module.kind() == ModuleKind.LOADER) {
				return true;
			}
		}
		return false;
	}

	public static float computeFieldRepairVolume(boolean isRepairing, boolean isInsideVehicle, boolean isKnockedOut) {
		if (isKnockedOut || !isRepairing) {
			return 0.0f;
		}
		return isInsideVehicle ? 0.62f : 0.72f;
	}

	public static SoundEvent selectVehicleCueSound(VehicleCueKind kind) {
		Objects.requireNonNull(kind, "kind");
		return switch (kind) {
			case BARREL_BLOCK_THUD -> BARREL_THUD;
			case ERA_DETONATE -> ERA_DETONATE;
			case TRACK_SNAP -> TRACK_SNAP;
			case CONCUSSION_NON_PEN -> CONCUSSION_RING;
			case COOKOFF_POP -> COOKOFF_POP;
			case CREW_VOICE -> null;
		};
	}

	public static SoundEvent selectCrewVoiceSound(NationId nation, CrewVoiceKind kind) {
		Objects.requireNonNull(kind, "kind");
		if (nation == NationId.USA) {
			return CREW_USA_SOUNDS.get(kind);
		}
		if (nation == NationId.DE) {
			return CREW_DE_SOUNDS.get(kind);
		}
		return CREW_RU_SOUNDS.get(kind);
	}

	public static int crewVoicePriority(CrewVoiceKind kind) {
		Objects.requireNonNull(kind, "kind");
		return switch (kind) {
			case FIRE_ALERT, TARGET_DESTROYED, BARREL_DAMAGED, TRACK_BROKEN, CAB_HAZARD, TIRE_BLOWN -> 2;
			case REPAIR_STARTED, REPAIR_DONE, PENETRATION, RICOCHET, NON_PEN, SALVO_AWAY, TARGET_BLOCKED, POD_RELOADING -> 1;
			case LOADED, RANGE_MEASURED, DEPLOYING, DEPLOYED -> 0;
		};
	}

	public void onServerMessage(ServerMessage msg) {
		Objects.requireNonNull(msg, "msg");
		long nowNs = System.nanoTime();
		if (msg instanceof UavSpawn spawn) {
			recordUavTrackSample(spawn.uavId(), nowNs * 1.0e-9, spawn.pos(), spawn.vel(), null);
		} else if (msg instanceof UavStateBatch batch) {
			double tSec = nowNs * 1.0e-9;
			for (UavStateEntry entry : batch.entries()) {
				recordUavTrackSample(entry.uavId(), tSec, entry.pos(), entry.vel(), entry);
			}
		}

		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.getSoundManager() == null) {
			return;
		}
		SoundManager soundManager = mc.getSoundManager();
		long nowMs = System.currentTimeMillis();

		switch (msg) {
			case ProjectileSpawn shot -> handleShotSound(mc, soundManager, shot, nowMs);
			case SmokeCloud cloud -> handleSmokeSound(mc, soundManager, cloud, nowMs);
			case SeatOccupancy occ -> checkSeatTransition(soundManager);
			case VehicleState st -> handleVehicleStateCues(mc, soundManager, st);
			case VehicleCue cue -> handleVehicleCue(mc, soundManager, cue, nowMs);
			case SpotFeedback fb -> playLocalNonPositional(soundManager, selectSpotFeedbackSound(fb.hit()), 0.85f, 1.0f);
			case VehicleDespawn despawn -> removeVehicle(despawn.vehicleId(), soundManager);
			case RagdollNpcBatch batch -> handleRagdollNpcAudio(mc, soundManager, batch, nowMs);
			case RagdollNpcDespawn despawn -> lastNpcEventSeqById.remove(despawn.npcId());
			case WeaponShotBroadcast shot -> handleWeaponShotBroadcast(mc, soundManager, shot, nowMs);
			case WeaponBulletImpact impact -> handleWeaponBulletImpact(mc, soundManager, impact, nowMs);
			case WeaponBulletBounce bounce -> handleWeaponBulletBounce(mc, soundManager, bounce, nowMs);
			default -> {
			}
		}
	}

	public void tick(Minecraft client) {
		if (client == null || client.level == null || client.isPaused()) {
			return;
		}
		SoundManager soundManager = client.getSoundManager();
		if (soundManager == null) {
			return;
		}
		medicalAudioController.tick(client, worldState, concussionAudioMixer.worldDuckGain());

		long nowNs = System.nanoTime();
		checkSeatTransition(soundManager);
		tickConcussionAudio(client);
		drainPlayerVocalEvents(client, soundManager);
		float worldDuck = effectiveWorldDuckGain();
		boolean seatEnclosed = ConcussionController.isLocalPlayerEnclosed(worldState, assetRegistry);

		flushDelayedSounds(soundManager, nowNs);
		tickOperatorHeadsetAudio(soundManager);
		processQueuedAudioEvents(client, soundManager, seatEnclosed, nowNs);

		SeatBinding localSeat = worldState.localSeat().orElse(null);
		int localVehicleId = localSeat != null ? localSeat.vehicleId() : Integer.MIN_VALUE;

		Set<Integer> seenIds = new HashSet<>();
		for (VehicleClientEntity entity : worldState.vehicles()) {
			int vid = entity.vehicleId();
			seenIds.add(vid);
			VehicleState curr = entity.currState();
			boolean isInside = vid == localVehicleId;
			double[] pos = curr.pos();
			double sx = pos[0];
			double sy = pos[1] + 1.25;
			double sz = pos[2];

			// Cull non-local vehicle loop sources beyond 130 m where OpenAL attenuation is already ~0.
			if (!isInside && distanceToListener(client, sx, sy, sz) > 130.0) {
				VehicleLoops existing = loopsByVehicle.get(vid);
				if (existing != null) {
					existing.stopAll(soundManager);
					existing.turretSampled = false;
				}
				continue;
			}

			VehicleLoops loops = loopsByVehicle.computeIfAbsent(vid, k -> new VehicleLoops());

			float turretAngSpeed = 0.0f;
			if (loops.turretSampled) {
				float dYaw = wrapAngleRad(curr.turretYawRad() - loops.lastTurretYawRad);
				float dPitch = wrapAngleRad(curr.turretPitchRad() - loops.lastTurretPitchRad);
				turretAngSpeed = (float) Math.hypot(dYaw, dPitch) / TICK_DT_S;
			}
			loops.lastTurretYawRad = curr.turretYawRad();
			loops.lastTurretPitchRad = curr.turretPitchRad();
			loops.turretSampled = true;

			float[] vel = curr.vel();
			float speedMps = (float) Math.hypot(vel[0], vel[2]);
			float slip = Math.max(Math.abs(curr.leftSlip()), Math.abs(curr.rightSlip()));
			boolean blowoutVenting = (curr.flags() & Sector0Flags.FLAG_BLOWOUT_VENTING) != 0;
			boolean fireActive = (curr.flags() & Sector0Flags.FLAG_FIRE_ACTIVE) != 0;
			boolean repairing = (curr.flags() & Sector0Flags.FLAG_REPAIRING) != 0;
			VehicleLoopMix mix = computeLoopMix(
				curr.engineRpm(), speedMps, slip, turretAngSpeed, blowoutVenting, fireActive, isInside, entity.isKnockedOut()
			);

			loops.traverseEnv = stepTraverseEnvelope(
				loops.traverseEnv, turretAngSpeed, isInside, entity.isKnockedOut(), TICK_DT_S
			);

			VehicleSpec spec = resolveSpec(entity.specId());
			EngineKind engineKind = spec != null ? spec.mobility().engineKind() : EngineKind.TURBINE;
			ChassisKind chassisKind = spec != null ? spec.chassisKind() : ChassisKind.TRACKED;
			if (loops.engineKind != engineKind) {
				stopOne(loops.engineIdle, soundManager);
				stopOne(loops.engineHigh, soundManager);
				loops.engineIdle = null;
				loops.engineHigh = null;
				loops.engineKind = engineKind;
			}
			if (loops.chassisKind != chassisKind) {
				stopOne(loops.tracksRoll, soundManager);
				loops.tracksRoll = null;
				loops.chassisKind = chassisKind;
			}
			loops.engineIdle = syncLoop(
				soundManager, loops.engineIdle, selectEngineIdleSound(engineKind), sx, sy, sz, mix.idleVol() * worldDuck, mix.idlePitch()
			);
			loops.engineHigh = syncLoop(
				soundManager, loops.engineHigh, selectEngineHighSound(engineKind), sx, sy, sz, mix.highVol() * worldDuck, mix.highPitch()
			);
			loops.tracksRoll = syncLoop(
				soundManager, loops.tracksRoll, selectRollingLoopSound(chassisKind), sx, sy, sz, mix.tracksVol() * worldDuck, mix.tracksPitch()
			);
			loops.turretTraverse = syncLoop(
				soundManager, loops.turretTraverse, TURRET_TRAVERSE,
				sx, sy + 0.6, sz, loops.traverseEnv.volume() * worldDuck, loops.traverseEnv.pitch()
			);
			loops.blowoutFire = syncLoop(soundManager, loops.blowoutFire, BLOWOUT_FIRE, sx, sy + 1.4, sz, mix.blowoutVol() * worldDuck, 1.0f);
			loops.wreckFire = syncLoop(soundManager, loops.wreckFire, WRECK_FIRE, sx, sy + 1.1, sz, mix.wreckFireVol() * worldDuck, 1.0f);
			float repairVol = computeFieldRepairVolume(repairing, isInside, entity.isKnockedOut()) * worldDuck;
			loops.fieldRepair = syncLoop(soundManager, loops.fieldRepair, FIELD_REPAIR, sx, sy + 0.4, sz, repairVol, 1.0f);
		}

		Iterator<Map.Entry<Integer, VehicleLoops>> it = loopsByVehicle.entrySet().iterator();
		while (it.hasNext()) {
			Map.Entry<Integer, VehicleLoops> entry = it.next();
			if (!seenIds.contains(entry.getKey())) {
				entry.getValue().stopAll(soundManager);
				it.remove();
				cleanupVehicleMaps(entry.getKey());
			}
		}

		tickUavLoops(client, soundManager, seatEnclosed, worldDuck, nowNs);
		tickIncomingProjectileAudio(client, soundManager);
		tickCasingBounceAudio(soundManager);
		tickDelayedWeaponShotQueue(client, soundManager);
		tickWeaponFoleyCues(client, soundManager);
	}

	private void tickWeaponFoleyCues(Minecraft client, SoundManager soundManager) {
		com.sector0.client.weapon.WeaponClientState ws = Sector0ClientMod.weaponClientState();
		if (ws == null) {
			return;
		}
		List<com.sector0.client.weapon.WeaponClientState.WeaponFoleyCue> cues = ws.drainPendingFoleyCues();
		if (cues.isEmpty()) {
			return;
		}
		for (com.sector0.client.weapon.WeaponClientState.WeaponFoleyCue cue : cues) {
			if (cue.customSoundEvent() != null && !cue.customSoundEvent().isEmpty()) {
				SoundEvent customEv = TARKOV_ART09_SOUNDS.get(cue.customSoundEvent());
				if (customEv != null) {
					playLocalNonPositional(soundManager, customEv, 0.88f, 1.0f);
				} else if (missingCustomAudioWarned.add(cue.customSoundEvent())) {
					LOGGER.warn("Missing custom Tarkov foley sound event {}; skipping", cue.customSoundEvent());
				}
				continue;
			}
			int wk = cue.weaponKind();
			SoundEvent ev = switch (cue.kind()) {
				case com.sector0.client.weapon.WeaponClientState.FOLEY_MAG_OUT -> switch (wk) {
					case 2 -> WEAPON_AWM_MAG_OUT;
					case 3 -> WEAPON_SVDS_MAG_OUT;
					case 4, 5 -> WEAPON_PISTOL_MAG_OUT;
					default -> WEAPON_MAG_OUT;
				};
				case com.sector0.client.weapon.WeaponClientState.FOLEY_MAG_IN -> switch (wk) {
					case 2 -> WEAPON_AWM_MAG_IN;
					case 3 -> WEAPON_SVDS_MAG_IN;
					case 4, 5 -> WEAPON_PISTOL_MAG_IN;
					default -> WEAPON_MAG_IN;
				};
				case com.sector0.client.weapon.WeaponClientState.FOLEY_AK_BOLT_RACK ->
					wk == 3 ? WEAPON_SVDS_CHARGE : WEAPON_AK_BOLT_RACK;
				case com.sector0.client.weapon.WeaponClientState.FOLEY_M4_BOLT_RELEASE ->
					(wk == 4 || wk == 5) ? WEAPON_PISTOL_SLIDE_RELEASE : WEAPON_M4_BOLT_RELEASE;
				case com.sector0.client.weapon.WeaponClientState.FOLEY_BOLT_LOCK_M4 -> WEAPON_BOLT_LOCK_M4;
				case com.sector0.client.weapon.WeaponClientState.FOLEY_SELECTOR_CLICK -> WEAPON_SELECTOR_CLICK;
				case com.sector0.client.weapon.WeaponClientState.FOLEY_DRAW -> switch (wk) {
					case 1 -> WEAPON_M4A1_DRAW;
					case 2 -> WEAPON_AWM_DRAW;
					case 3 -> WEAPON_SVDS_DRAW;
					case 4 -> WEAPON_GLOCK17_DRAW;
					case 5 -> WEAPON_DEAGLE_DRAW;
					default -> WEAPON_AK12_DRAW;
				};
				case com.sector0.client.weapon.WeaponClientState.FOLEY_PUT_AWAY -> switch (wk) {
					case 2 -> WEAPON_AWM_PUT_AWAY;
					case 4 -> WEAPON_PISTOL_PUT_AWAY;
					case 5 -> WEAPON_DEAGLE_PUT_AWAY;
					default -> WEAPON_PUT_AWAY;
				};
				case com.sector0.client.weapon.WeaponClientState.FOLEY_MAG_SEAT -> switch (wk) {
					case 2 -> WEAPON_AWM_MAG_SLAP;
					case 4, 5 -> WEAPON_PISTOL_MAG_SLAP;
					default -> WEAPON_MAG_LOAD_CLICK;
				};
				case com.sector0.client.weapon.WeaponClientState.FOLEY_BOLT_BACK ->
					wk == 2 ? WEAPON_AWM_BOLT_BACK : WEAPON_AK_BOLT_RACK;
				case com.sector0.client.weapon.WeaponClientState.FOLEY_BOLT_CLOSE ->
					wk == 2 ? WEAPON_AWM_BOLT_CLOSE : WEAPON_BOLT_CLACK;
				case com.sector0.client.weapon.WeaponClientState.FOLEY_PISTOL_SLIDE_PULL -> WEAPON_PISTOL_SLIDE_PULL;
				case com.sector0.client.weapon.WeaponClientState.FOLEY_PISTOL_SLIDE_RELEASE -> WEAPON_PISTOL_SLIDE_RELEASE;
				default -> WEAPON_TACTICAL_SWITCH;
			};
			float vol = switch (cue.kind()) {
				case com.sector0.client.weapon.WeaponClientState.FOLEY_AK_BOLT_RACK,
					com.sector0.client.weapon.WeaponClientState.FOLEY_M4_BOLT_RELEASE,
					com.sector0.client.weapon.WeaponClientState.FOLEY_BOLT_BACK,
					com.sector0.client.weapon.WeaponClientState.FOLEY_BOLT_CLOSE,
					com.sector0.client.weapon.WeaponClientState.FOLEY_PISTOL_SLIDE_PULL,
					com.sector0.client.weapon.WeaponClientState.FOLEY_PISTOL_SLIDE_RELEASE -> 0.90f;
				case com.sector0.client.weapon.WeaponClientState.FOLEY_MAG_OUT,
					com.sector0.client.weapon.WeaponClientState.FOLEY_MAG_IN -> 0.86f;
				case com.sector0.client.weapon.WeaponClientState.FOLEY_DRAW,
					com.sector0.client.weapon.WeaponClientState.FOLEY_PUT_AWAY -> 0.74f;
				case com.sector0.client.weapon.WeaponClientState.FOLEY_MAG_SEAT -> 0.88f;
				default -> 0.68f;
			};
			float pitch = 0.96f + nextJitter01() * 0.08f;
			playLocalNonPositional(soundManager, ev, vol, pitch);
			if (cue.kind() == com.sector0.client.weapon.WeaponClientState.FOLEY_MAG_SEAT && wk <= 1) {
				// Crisp palm-slap underside thump layered onto mag lock-in click for AK/M4 (AWM/pistols have real mag_slap OGGs!).
				playLocalNonPositional(soundManager, WEAPON_BARREL_BUMP, 0.70f, 1.24f + nextJitter01() * 0.08f);
			}
		}
	}

	private void tickIncomingProjectileAudio(Minecraft client, SoundManager soundManager) {
		Set<Integer> activeIds = new HashSet<>();
		for (ActiveProjectile proj : worldState.projectiles()) {
			int pid = proj.projectileId();
			activeIds.add(pid);
			double dist = distanceToListener(client, proj.x(), proj.y(), proj.z());
			float vy = proj.velocity()[1];
			SoundEvent incoming = selectIncomingProjectileSound(proj.isMotorBurning(), proj.caliberMm(), vy, dist);
			if (incoming == ROCKET_FLYBY) {
				if (proj.ageSeconds() >= 0.20f && flybyPlayedProjectiles.add(pid)) {
					playPositional(soundManager, ROCKET_FLYBY, 1.05f, 0.96f + nextJitter01() * 0.08f, proj.x(), proj.y(), proj.z());
				}
			} else if (incoming == SHELL_WHISTLE) {
				if (whistlePlayedProjectiles.add(pid)) {
					playPositional(soundManager, SHELL_WHISTLE, 1.10f, 0.96f + nextJitter01() * 0.08f, proj.x(), proj.y(), proj.z());
				}
			}
		}
		flybyPlayedProjectiles.retainAll(activeIds);
		whistlePlayedProjectiles.retainAll(activeIds);
	}

	private void tickCasingBounceAudio(SoundManager soundManager) {
		ShellCasingPool pool = Sector0ClientMod.shellCasingPool();
		if (pool == null) {
			return;
		}
		int played = 0;
		for (CasingBounce bounce : pool.drainBounces()) {
			if (played >= 2) {
				break;
			}
			SoundEvent clang = selectSmallArmsCasingBounceSound(bounce.caliberMm());
			if (clang == null) {
				clang = selectCasingBounceSound(bounce.caliberMm());
			}
			if (clang != null) {
				boolean smallArms = bounce.caliberMm() <= 8.0f;
				float vol = smallArms
					? Math.clamp(0.24f + bounce.impactSpeed() * 0.06f, 0.18f, 0.55f)
					: Math.clamp(0.45f + bounce.impactSpeed() * 0.12f, 0.45f, 1.0f);
				playPositional(soundManager, clang, vol, 0.94f + nextJitter01() * 0.14f, bounce.x(), bounce.y(), bounce.z());
				played++;
			}
		}
	}

	public void clear() {
		Minecraft mc = Minecraft.getInstance();
		SoundManager soundManager = mc != null ? mc.getSoundManager() : null;
		for (VehicleLoops loops : loopsByVehicle.values()) {
			loops.stopAll(soundManager);
		}
		loopsByVehicle.clear();
		for (UavLoops uavLoops : loopsByUav.values()) {
			uavLoops.stopAll(soundManager);
		}
		loopsByUav.clear();
		stopRetardedOne(radioStaticLoop, soundManager);
		radioStaticLoop = null;
		headsetAlertState = HeadsetAlertState.INACTIVE;
		delayedSounds.clear();
		recentLaunchSlots.clear();
		recentBlastSlots.clear();
		audioDetonationMarkers.clear();
		shrapnelPingTimestampsNs.clear();
		prevAudioLauncherStateById.clear();
		lastGrenadeBounceNsById.clear();
		hasPrevListener = false;
		lastMgSoundMsByVehicle.clear();
		lastSmokeSoundMsByVehicle.clear();
		medicalAudioController.clear();
		lastReloadByVehicle.clear();
		lastLrfByVehicle.clear();
		lastExtFlagsByVehicle.clear();
		lastNpcEventSeqById.clear();
		trackedProjectiles.clear();
		flybyPlayedProjectiles.clear();
		whistlePlayedProjectiles.clear();
		for (VehicleLoopSound hum : jammerHumLoops.values()) {
			stopOne(hum, soundManager);
		}
		jammerHumLoops.clear();
		seenMountedJammerIds.clear();
		seenDestroyedJammerIds.clear();
		jammerSyncInitialized = false;
		if (activeCrewVoiceInstance != null && soundManager != null) {
			soundManager.stop(activeCrewVoiceInstance);
		}
		concussionAudioMixer.clear(soundManager);
		weaponShotQueue.clear();
		recentIndoorUnsuppressedShotsMs.clear();
		earFlinchUntilMs = Long.MIN_VALUE;
		lastIndoorRingingTriggerMs = Long.MIN_VALUE;
		lastMildTinnitusPlayMs = Long.MIN_VALUE;
		activeCrewVoiceInstance = null;
		lastLocalSeat = null;
		lastImpactSoundMs = Long.MIN_VALUE;
		lastCrewVoiceMs = Long.MIN_VALUE;
		lastCrewVoicePriority = Integer.MIN_VALUE;
	}

	boolean tryAcquireCrewVoiceSlot(CrewVoiceKind kind, long nowMs) {
		int priority = crewVoicePriority(kind);
		if (lastCrewVoiceMs != Long.MIN_VALUE && nowMs - lastCrewVoiceMs < CREW_VOICE_COOLDOWN_MS) {
			if (priority <= lastCrewVoicePriority) {
				return false;
			}
		}
		lastCrewVoiceMs = nowMs;
		lastCrewVoicePriority = priority;
		return true;
	}

	boolean tryAcquireImpactSoundSlot(ImpactKind kind, long nowMs) {
		return tryAcquireImpactSoundSlot(kind, 0.0f, nowMs);
	}

	boolean tryAcquireImpactSoundSlot(ImpactKind kind, float tntEqKg, long nowMs) {
		if (kind == ImpactKind.TERRAIN_BLAST || kind == ImpactKind.BLOWOUT || kind == ImpactKind.TURRET_TOSS
			|| (Float.isFinite(tntEqKg) && tntEqKg > 0.0f && kind != ImpactKind.RICOCHET)) {
			return true;
		}
		if (lastImpactSoundMs != Long.MIN_VALUE && nowMs - lastImpactSoundMs < IMPACT_THROTTLE_MS) {
			return false;
		}
		lastImpactSoundMs = nowMs;
		return true;
	}

	static SoundEvent selectFallbackImpactSound(ImpactKind kind, float caliberMm, float tntEqKg) {
		Objects.requireNonNull(kind, "kind");
		float safeTnt = Float.isFinite(tntEqKg) ? Math.max(0.0f, tntEqKg) : 0.0f;
		float safeCal = Float.isFinite(caliberMm) ? Math.max(0.0f, caliberMm) : 0.0f;
		if (safeTnt > 0.0f && kind != ImpactKind.RICOCHET) {
			ImpactKind effectiveKind = kind == ImpactKind.NON_PENETRATION ? ImpactKind.TERRAIN_BLAST : kind;
			if (safeTnt >= 8.0f) {
				return selectImpactSound(effectiveKind, safeCal, false, 10.0f);
			}
			if (safeTnt >= 5.0f) {
				// 122mm BM-21 Grad (6.4 kg) and medium artillery rockets keep full-range rocket boom if spawn meta evicted.
				return selectImpactSound(effectiveKind, safeCal, true, 8.5f);
			}
			return selectImpactSound(effectiveKind, safeCal, false, 4.0f);
		}
		// Non-explosive shells with known zero TNT must never trigger the legacy >=145mm heavy-blast shortcut.
		float knownNonExplosiveRadius = (safeCal > 0.0f) ? 0.1f : 0.0f;
		return selectImpactSound(kind, safeCal, false, knownNonExplosiveRadius);
	}

	private void handleShotSound(Minecraft mc, SoundManager soundManager, ProjectileSpawn shot, long nowMs) {
		SeatBinding localSeat = worldState.localSeat().orElse(null);
		boolean isLocalVehicle = localSeat != null && localSeat.vehicleId() == shot.ownerVehicleId();
		float caliber = shot.caliberMm();

		VehicleSpec ownerSpec = worldState.vehicle(shot.ownerVehicleId())
			.map(v -> resolveSpec(v.specId()))
			.orElse(null);
		WeaponRole role = null;
		float blastRadiusM = 0.0f;
		boolean shellIsRocket = shot.motorBurnS() > 0.0f;
		if (ownerSpec != null) {
			for (WeaponDef w : ownerSpec.weapons()) {
				if (w.ammoIds().contains(shot.shellId())) {
					role = w.role();
					break;
				}
			}
			ShellDef shell = ownerSpec.findShell(shot.shellId()).orElse(null);
			if (shell != null) {
				blastRadiusM = shell.blastRadiusM();
				if (shell.kind() == ShellKind.ROCKET || shell.kind() == ShellKind.GUIDED_ROCKET) {
					shellIsRocket = true;
				}
			}
		}
		recordTrackedProjectileAudio(shot.projectileId(), new TrackedProjectileAudio(caliber, shellIsRocket, blastRadiusM));

		SoundEvent event = selectFireSound(caliber, role, shellIsRocket, isLocalVehicle);
		double[] origin = shot.origin();

		if (event == GRAD_LAUNCH || event == HIMARS_LAUNCH) {
			float pitch = 0.97f + nextJitter01() * 0.06f;
			if (isLocalVehicle) {
				playLocalWorldSound(soundManager, event, 1.20f, pitch);
			} else {
				double dist = distanceToListener(mc, origin[0], origin[1], origin[2]);
				playPositionalDelayed(soundManager, event, 1.55f, pitch, origin[0], origin[1], origin[2], dist);
			}
			return;
		}
		if (event == HOWITZER_155_INT || event == HOWITZER_155_EXT) {
			float pitch = 0.96f + nextJitter01() * 0.07f;
			if (isLocalVehicle) {
				playLocalWorldSound(soundManager, event, 1.22f, pitch);
			} else {
				double dist = distanceToListener(mc, origin[0], origin[1], origin[2]);
				playPositionalDelayed(soundManager, event, 1.60f, pitch, origin[0], origin[1], origin[2], dist);
			}
			return;
		}

		if (caliber >= 40.0f) {
			float pitch = (0.97f + nextJitter01() * 0.06f) * cannonCaliberPitchFactor(caliber);
			if (isLocalVehicle) {
				playLocalWorldSound(soundManager, event, 1.15f, pitch);
			} else {
				double dist = distanceToListener(mc, origin[0], origin[1], origin[2]);
				playPositionalDelayed(soundManager, event, 1.45f, pitch, origin[0], origin[1], origin[2], dist);
			}
			return;
		}

		long mgThrottleMs = caliber <= 9.0f ? MG_THROTTLE_MS : MG_CROWS_THROTTLE_MS;
		Long prevMs = lastMgSoundMsByVehicle.get(shot.ownerVehicleId());
		if (prevMs != null && nowMs - prevMs < mgThrottleMs) {
			return;
		}
		lastMgSoundMsByVehicle.put(shot.ownerVehicleId(), nowMs);
		float pitch = 0.96f + nextJitter01() * 0.08f;
		if (isLocalVehicle) {
			playLocalWorldSound(soundManager, event, caliber <= 9.0f ? 0.90f : 1.02f, pitch);
		} else {
			double dist = distanceToListener(mc, origin[0], origin[1], origin[2]);
			playPositionalDelayed(soundManager, event, caliber <= 9.0f ? 0.95f : 1.12f, pitch, origin[0], origin[1], origin[2], dist);
		}
	}

	private void recordTrackedProjectileAudio(int projectileId, TrackedProjectileAudio info) {
		if (!trackedProjectiles.containsKey(projectileId)) {
			Iterator<Integer> it = trackedProjectiles.keySet().iterator();
			while (trackedProjectiles.size() >= MAX_TRACKED_PROJECTILE_AUDIO && it.hasNext()) {
				it.next();
				it.remove();
			}
		}
		trackedProjectiles.put(projectileId, info);
	}

	private void handleImpactSound(Minecraft mc, SoundManager soundManager, ProjectileImpact impact, long nowMs) {
		TrackedProjectileAudio meta = trackedProjectiles.remove(impact.projectileId());
		flybyPlayedProjectiles.remove(impact.projectileId());
		whistlePlayedProjectiles.remove(impact.projectileId());
		if (!tryAcquireImpactSoundSlot(impact.kind(), impact.tntEqKg(), nowMs)) {
			return;
		}
		SoundEvent event;
		if (meta != null) {
			ImpactKind effectiveKind = (impact.kind() == ImpactKind.NON_PENETRATION && impact.tntEqKg() > 0.0f)
				? ImpactKind.TERRAIN_BLAST
				: impact.kind();
			event = selectImpactSound(effectiveKind, meta.caliberMm(), meta.isRocket(), meta.blastRadiusM());
		} else if (impact.caliberMm() > 0.0f || impact.tntEqKg() > 0.0f) {
			event = selectFallbackImpactSound(impact.kind(), impact.caliberMm(), impact.tntEqKg());
		} else {
			event = selectImpactSound(impact.kind());
		}
		double[] pos = impact.pos();
		double dist = distanceToListener(mc, pos[0], pos[1], pos[2]);
		float volume = (event == IMPACT_HEAVY || event == IMPACT_GRAD)
			? 1.80f
			: switch (impact.kind()) {
				case TERRAIN_BLAST, BLOWOUT, TURRET_TOSS -> 1.45f;
				case PENETRATION, RICOCHET -> 0.85f;
				case NON_PENETRATION -> 0.72f;
			};
		float pitch = 0.94f + nextJitter01() * 0.12f;
		playPositionalDelayed(soundManager, event, volume, pitch, pos[0], pos[1], pos[2], dist);
	}

	private void handleSmokeSound(Minecraft mc, SoundManager soundManager, SmokeCloud cloud, long nowMs) {
		SoundEvent event = selectSmokeSound(cloud.radiusM(), cloud.blocksThermal());
		if (event == null) {
			return;
		}
		double[] c = cloud.center();
		if (event == SMOKE_BURST) {
			double dist = distanceToListener(mc, c[0], c[1], c[2]);
			playPositionalDelayed(soundManager, SMOKE_BURST, 1.15f, 0.96f + nextJitter01() * 0.08f, c[0], c[1], c[2], dist);
			return;
		}
		long prevMs = lastSmokeSoundMsByVehicle.getOrDefault(cloud.vehicleId(), 0L);
		if (nowMs - prevMs < SMOKE_THROTTLE_MS) {
			return;
		}
		lastSmokeSoundMsByVehicle.put(cloud.vehicleId(), nowMs);
		playPositional(soundManager, SMOKE_LAUNCH, 0.92f, 0.96f + nextJitter01() * 0.08f, c[0], c[1], c[2]);
	}

	private void handleVehicleCue(Minecraft mc, SoundManager soundManager, VehicleCue cue, long nowMs) {
		SeatBinding localSeat = worldState.localSeat().orElse(null);
		boolean isLocalVehicle = localSeat != null && localSeat.vehicleId() == cue.vehicleId();
		double[] pos = cue.pos();
		float intensity = Math.clamp(finiteOrZero(cue.intensity()), 0.25f, 2.0f);

		switch (cue.kind()) {
			case CREW_VOICE -> {
				if (cue.crewVoice().isEmpty()) {
					return;
				}
				CrewVoiceKind voiceKind = cue.crewVoice().get();
				if (voiceKind == CrewVoiceKind.TIRE_BLOWN) {
					float pitch = 0.95f + nextJitter01() * 0.10f;
					if (isLocalVehicle) {
						playLocalWorldSound(soundManager, TIRE_BLOWOUT, 0.98f, pitch);
					} else {
						double dist = distanceToListener(mc, pos[0], pos[1], pos[2]);
						playPositionalDelayed(soundManager, TIRE_BLOWOUT, 1.05f, pitch, pos[0], pos[1], pos[2], dist);
					}
				}
				if (!isLocalVehicle) {
					return;
				}
				if (!tryAcquireCrewVoiceSlot(voiceKind, nowMs)) {
					return;
				}
				NationId nation = resolveNation(cue.vehicleId());
				SoundEvent voiceEvent = selectCrewVoiceSound(nation, voiceKind);
				if (voiceEvent == null) {
					return;
				}
				if (activeCrewVoiceInstance != null) {
					soundManager.stop(activeCrewVoiceInstance);
				}
				activeCrewVoiceInstance = playLocalWorldSound(soundManager, voiceEvent, 1.05f, 1.0f);
			}
			case CONCUSSION_NON_PEN -> {
				if (!isLocalVehicle) {
					return;
				}
				float vol = Math.clamp(0.75f + 0.30f * intensity, 0.70f, 1.15f);
				playLocalWorldSound(soundManager, CONCUSSION_RING, vol, 0.96f + nextJitter01() * 0.08f);
			}
			case BARREL_BLOCK_THUD -> {
				float pitch = 0.92f + nextJitter01() * 0.14f;
				if (isLocalVehicle) {
					playLocalWorldSound(soundManager, BARREL_THUD, 0.95f, pitch);
				} else {
					playPositional(soundManager, BARREL_THUD, 0.90f, pitch, pos[0], pos[1], pos[2]);
				}
			}
			case ERA_DETONATE -> {
				double dist = distanceToListener(mc, pos[0], pos[1], pos[2]);
				playPositionalDelayed(
					soundManager, ERA_DETONATE, 1.18f, 0.95f + nextJitter01() * 0.10f, pos[0], pos[1], pos[2], dist
				);
			}
			case TRACK_SNAP -> {
				float pitch = 0.95f + nextJitter01() * 0.10f;
				if (isLocalVehicle) {
					playLocalWorldSound(soundManager, TRACK_SNAP, 1.02f, pitch);
				} else {
					double dist = distanceToListener(mc, pos[0], pos[1], pos[2]);
					playPositionalDelayed(soundManager, TRACK_SNAP, 1.05f, pitch, pos[0], pos[1], pos[2], dist);
				}
			}
			case COOKOFF_POP -> {
				double dist = distanceToListener(mc, pos[0], pos[1], pos[2]);
				playPositionalDelayed(
					soundManager, COOKOFF_POP, 1.00f, 0.90f + nextJitter01() * 0.20f, pos[0], pos[1], pos[2], dist
				);
			}
		}
	}

	private void handleRagdollNpcAudio(Minecraft mc, SoundManager soundManager, RagdollNpcBatch batch, long nowMs) {
		for (RagdollNpcEntry entry : batch.npcs()) {
			Integer prevSeq = lastNpcEventSeqById.put(entry.npcId(), entry.eventSeq());
			NpcPosture posture = entry.posture();
			if (posture != NpcPosture.DEAD_CRUSHED && posture != NpcPosture.DEAD_TORN_OPEN) {
				continue;
			}
			if (prevSeq != null && prevSeq == entry.eventSeq()) {
				continue;
			}
			if (!tryAcquireImpactSoundSlot(ImpactKind.PENETRATION, nowMs)) {
				continue;
			}
			double[] pos = entry.pos();
			double dist = distanceToListener(mc, pos[0], pos[1], pos[2]);
			boolean crushed = posture == NpcPosture.DEAD_CRUSHED;
			float volume = crushed ? 0.62f : 0.80f;
			float pitch = (crushed ? 0.68f : 0.84f) + nextJitter01() * 0.10f;
			playPositionalDelayed(soundManager, IMPACT_PEN, volume, pitch, pos[0], pos[1], pos[2], dist);
		}
	}

	private void handleVehicleStateCues(Minecraft mc, SoundManager soundManager, VehicleState st) {
		int vid = st.vehicleId();
		SeatBinding localSeat = worldState.localSeat().orElse(null);
		boolean isLocalVehicle = localSeat != null && localSeat.vehicleId() == vid;

		Integer prevExt = lastExtFlagsByVehicle.put(vid, st.extFlags());
		if (prevExt != null) {
			SoundEvent extCue = selectExtFlagTransitionSound(prevExt, st.extFlags());
			if (extCue != null) {
				if (isLocalVehicle) {
					playLocalWorldSound(soundManager, extCue, 0.90f, 1.0f);
				} else {
					double[] pos = st.pos();
					double dist = distanceToListener(mc, pos[0], pos[1], pos[2]);
					playPositionalDelayed(soundManager, extCue, 0.95f, 1.0f, pos[0], pos[1] + 1.2, pos[2], dist);
				}
			}
		}

		if (!isLocalVehicle) {
			return;
		}

		Float prevReload = lastReloadByVehicle.put(vid, st.reloadProgress());
		if (prevReload != null && prevReload < RELOAD_LOCK_THRESHOLD && st.reloadProgress() >= RELOAD_LOCK_THRESHOLD) {
			VehicleSpec spec = worldState.vehicle(vid).map(v -> resolveSpec(v.specId())).orElse(null);
			playLocalWorldSound(soundManager, selectReloadSound(vehicleHasManualLoader(spec)), 0.88f, 1.0f);
		}

		Optional<Float> prevLrf = lastLrfByVehicle.put(vid, st.lrfDistanceM());
		if (st.lrfDistanceM().isPresent()) {
			float currRange = st.lrfDistanceM().get();
			boolean changed = prevLrf == null || prevLrf.isEmpty() || Math.abs(currRange - prevLrf.get()) > 0.05f;
			if (Float.isFinite(currRange) && currRange > 0.0f && changed && prevLrf != null) {
				playLocalWorldSound(soundManager, LRF_PING, 0.75f, 1.0f);
			}
		}
	}

	private void checkSeatTransition(SoundManager soundManager) {
		SeatBinding current = worldState.localSeat().orElse(null);
		if (!Objects.equals(current, lastLocalSeat)) {
			boolean enteredOrExited = (current == null) != (lastLocalSeat == null)
				|| (current != null && lastLocalSeat != null && current.vehicleId() != lastLocalSeat.vehicleId());
			lastLocalSeat = current;
			if (enteredOrExited) {
				playLocalWorldSound(soundManager, HATCH_CLANK, 0.90f, 0.97f + nextJitter01() * 0.06f);
			}
		}
	}

	public void playCabDoorClank(Minecraft mc) {
		if (mc == null) {
			return;
		}
		SoundManager soundManager = mc.getSoundManager();
		if (soundManager != null) {
			playLocalWorldSound(soundManager, HATCH_CLANK, 0.85f, 0.96f + nextJitter01() * 0.08f);
		}
	}

	public static void playRadioUiSound(SoundEvent event) {
		playRadioUiSound(event, 0.85f, 1.0f);
	}

	public static void playRadioUiSound(SoundEvent event, float volume, float pitch) {
		if (event == null) {
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		SoundManager soundManager = mc != null ? mc.getSoundManager() : null;
		if (soundManager == null) {
			return;
		}
		float safeVol = Math.clamp(finiteOrZero(volume), 0.05f, 1.4f);
		float safePitch = Math.clamp(Float.isFinite(pitch) ? pitch : 1.0f, 0.5f, 2.0f);
		playLocalNonPositional(soundManager, event, safeVol, safePitch);
	}

	public void playEwMagClamp(double x, double y, double z) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) {
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		SoundManager soundManager = mc != null ? mc.getSoundManager() : null;
		if (soundManager != null) {
			playPositional(soundManager, EW_MAG_CLAMP, 0.95f, 0.96f + nextJitter01() * 0.08f, x, y, z);
		}
	}

	public void tickEwJammers(Minecraft client, RadioClientState radioState) {
		if (client == null || client.level == null || client.isPaused() || radioState == null) {
			return;
		}
		SoundManager soundManager = client.getSoundManager();
		boolean receivedSync = radioState.hasReceivedEwSync();
		if (soundManager == null || !receivedSync) {
			return;
		}
		float worldDuck = effectiveWorldDuckGain();
		int localPlayerId = worldState.localPlayerEntityId();
		Set<Integer> activeHumIds = new HashSet<>();
		Set<Integer> liveJammerIds = new HashSet<>();

		for (EwJammerEntry j : radioState.jammers()) {
			int jid = j.jammerId();
			liveJammerIds.add(jid);
			double[] pos = j.pos();
			double jx = pos[0];
			double jy = pos[1];
			double jz = pos[2];

			if (j.justDestroyed() && seenDestroyedJammerIds.add(jid)) {
				double dist = distanceToListener(client, jx, jy, jz);
				playPositionalDelayed(soundManager, EW_DESTROYED_SPARKS, 1.15f, 0.96f + nextJitter01() * 0.08f, jx, jy, jz, dist);
			}
			if (j.placementMode() == RadioClientState.PLACEMENT_VEHICLE_MOUNTED
				&& shouldPlayMountedJammerClamp(jid, receivedSync)) {
				playPositional(soundManager, EW_MAG_CLAMP, 0.95f, 0.96f + nextJitter01() * 0.08f, jx, jy, jz);
			}

			if (j.active() && j.hpRatio() > 0.0f && !j.justDestroyed()) {
				activeHumIds.add(jid);
				boolean localCarried = j.placementMode() == RadioClientState.PLACEMENT_CARRIED
					&& j.ownerEntityId() == localPlayerId;
				float targetVol = (localCarried ? 0.28f : 0.60f) * worldDuck;
				float targetPitch = j.jamMode() == RadioClientState.JAM_MODE_RADIO_WIDE ? 1.06f : 1.0f;
				VehicleLoopSound cur = jammerHumLoops.get(jid);
				if (targetVol <= LOOP_ACTIVE_EPS) {
					stopOne(cur, soundManager);
					jammerHumLoops.remove(jid);
				} else if (cur == null || cur.isStopped() || !soundManager.isActive(cur)) {
					VehicleLoopSound created = new VehicleLoopSound(
						EW_JAMMER_HUM_LOOP, SoundSource.PLAYERS,
						localCarried ? 0.0 : jx, localCarried ? 0.0 : jy, localCarried ? 0.0 : jz,
						Math.min(targetVol, 0.05f), targetPitch, localCarried
					);
					created.updateTarget(
						localCarried ? 0.0 : jx, localCarried ? 0.0 : jy, localCarried ? 0.0 : jz,
						targetVol, targetPitch, localCarried
					);
					soundManager.play(created);
					jammerHumLoops.put(jid, created);
				} else {
					cur.updateTarget(
						localCarried ? 0.0 : jx, localCarried ? 0.0 : jy, localCarried ? 0.0 : jz,
						targetVol, targetPitch, localCarried
					);
				}
			}
		}

		finishEwJammerSyncTick(receivedSync, liveJammerIds);

		Iterator<Map.Entry<Integer, VehicleLoopSound>> humIt = jammerHumLoops.entrySet().iterator();
		while (humIt.hasNext()) {
			Map.Entry<Integer, VehicleLoopSound> entry = humIt.next();
			if (!activeHumIds.contains(entry.getKey())) {
				stopOne(entry.getValue(), soundManager);
				humIt.remove();
			}
		}
	}

	public boolean isJammerSyncInitialized() {
		return jammerSyncInitialized;
	}

	public boolean shouldPlayMountedJammerClamp(int jammerId, boolean hasReceivedEwSync) {
		if (!hasReceivedEwSync) {
			return false;
		}
		boolean firstAppearance = seenMountedJammerIds.add(jammerId);
		return jammerSyncInitialized && firstAppearance;
	}

	public void finishEwJammerSyncTick(boolean hasReceivedEwSync, Set<Integer> liveJammerIds) {
		if (!hasReceivedEwSync) {
			return;
		}
		jammerSyncInitialized = true;
		seenMountedJammerIds.retainAll(liveJammerIds);
		seenDestroyedJammerIds.retainAll(liveJammerIds);
	}

	public ConcussionAudioMixer concussionAudioMixer() {
		return concussionAudioMixer;
	}

	public void playSupersonicCrack(Minecraft client, double x, double y, double z, float volume, float pitch) {
		if (client == null || !Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) {
			return;
		}
		SoundManager soundManager = client.getSoundManager();
		if (soundManager == null) {
			return;
		}
		float safeVol = Math.clamp(finiteOrZero(volume), 0.05f, 1.4f);
		float safePitch = Math.clamp(Float.isFinite(pitch) ? pitch : 1.0f, 0.5f, 2.0f);
		playPositional(soundManager, SUPERSONIC_CRACK, safeVol, safePitch, x, y, z);
	}

	/**
	 * Plays small-arms supersonic crack ({@code bullet_crack_near/mid}) or subsonic Doppler whiz
	 * ({@code bullet_whiz_subsonic}) at the physical Mach-cone / closest-approach emission point.
	 */
	public void playSmallArmsFlyby(Minecraft client, SmallArmsFlybyEvent event) {
		if (client == null || event == null) {
			return;
		}
		SoundManager soundManager = client.getSoundManager();
		if (soundManager == null) {
			return;
		}
		SoundEvent sound = event.outcome() == FlybyOutcome.SUBSONIC_WHIZ
			? WEAPON_BULLET_WHIZ_SUBSONIC
			: (event.nearCrack() ? WEAPON_BULLET_CRACK_NEAR : WEAPON_BULLET_CRACK_MID);
		if (event.earFlinch()) {
			earFlinchUntilMs = Math.max(earFlinchUntilMs, System.currentTimeMillis() + 340L);
			boolean seatEnclosed = ConcussionController.isLocalPlayerEnclosed(worldState, assetRegistry);
			float prox = Math.clamp(1.0f - (event.closestDistanceM() / 1.35f), 0.25f, 1.0f);
			ConcussionController.shared().addAcousticMild(0.14f + 0.14f * prox, seatEnclosed);
		}
		float vol = Math.clamp(finiteOrZero(event.volume()), 0.08f, 1.35f);
		float pitch = Math.clamp(Float.isFinite(event.pitch()) ? event.pitch() : 1.0f, 0.55f, 1.80f);
		playPositional(soundManager, sound, vol, pitch, event.emitX(), event.emitY(), event.emitZ());
	}

	public void playWeaponFoley(Minecraft client, SoundEvent event, float volume, float pitch) {
		if (client == null || event == null || client.getSoundManager() == null) {
			return;
		}
		playLocalNonPositional(
			client.getSoundManager(),
			event,
			Math.clamp(finiteOrZero(volume), 0.05f, 1.25f),
			Math.clamp(Float.isFinite(pitch) ? pitch : 1.0f, 0.65f, 1.50f)
		);
	}

	private void handleWeaponShotBroadcast(Minecraft mc, SoundManager soundManager, WeaponShotBroadcast shot, long nowMs) {
		double[] muzzle = shot.muzzleWorld();
		double dist = distanceToListener(mc, muzzle[0], muzzle[1], muzzle[2]);
		double delayS = weaponShotQueue.enqueueByDistance(dist, new QueuedWeaponShot(shot, nowMs));
		if (delayS <= 0.0) {
			for (QueuedWeaponShot due : weaponShotQueue.drainDue(0.0f)) {
				emitWeaponShotAudio(mc, soundManager, due.shot(), nowMs);
			}
		}
	}

	private void tickDelayedWeaponShotQueue(Minecraft client, SoundManager soundManager) {
		List<QueuedWeaponShot> due = weaponShotQueue.drainDue(TICK_DT_S);
		if (due.isEmpty()) {
			return;
		}
		long nowMs = System.currentTimeMillis();
		for (QueuedWeaponShot q : due) {
			emitWeaponShotAudio(client, soundManager, q.shot(), nowMs);
		}
	}

	private void emitWeaponShotAudio(Minecraft mc, SoundManager soundManager, WeaponShotBroadcast shot, long nowMs) {
		double[] muzzle = shot.muzzleWorld();
		double dist = distanceToListener(mc, muzzle[0], muzzle[1], muzzle[2]);
		int wk = shot.weaponKind();
		boolean isM4 = wk == 1 || (wk == 0 && shot.ammoId() >= 5 && shot.ammoId() <= 7);
		boolean isBoltAction = wk == 2;
		boolean subsonic = shot.ammoId() == 4; // 5.45 US
		boolean suppressed = shot.suppressed() || shot.muzzleKind() == 3;
		float enclosure01 = Math.clamp(shot.enclosureQ() / 255.0f, 0.0f, 1.0f);

		DistanceTierWeights mix = computeSmallArmsDistanceMix(dist, suppressed, subsonic);
		if (!mix.isAudible()) {
			return;
		}

		int localPlayerId = (mc != null && mc.player != null) ? mc.player.getId() : worldState.localPlayerEntityId();
		boolean isLocalShooter = localPlayerId != Integer.MIN_VALUE && shot.shooterEntityId() == localPlayerId;
		boolean seatEnclosed = ConcussionController.isLocalPlayerEnclosed(worldState, assetRegistry);

		// Rapid unsuppressed indoor fire (>0.70 enclosure) or ultra-close (<1.8m) ally muzzle blast triggers mild acoustic tinnitus.
		if (!suppressed && (isLocalShooter || dist <= 3.5)) {
			recordIndoorUnsuppressedShot(nowMs, enclosure01, false, seatEnclosed, ConcussionController.shared());
			if (!isLocalShooter && dist < 1.8 && !seatEnclosed) {
				ConcussionController.shared().addAcousticMild(0.16f, false);
			}
		}

		OcclusionResult occ = OcclusionResult.CLEAR;
		if (!isLocalShooter && dist >= 2.0 && mc.level != null) {
			Vec3 listener = resolveListenerVec(mc);
			if (listener != null) {
				occ = evaluateWallOcclusion(
					muzzle[0], muzzle[1], muzzle[2],
					listener.x, listener.y, listener.z,
					new LevelSolidBlockQuery(mc.level)
				);
			}
		}

		float earFlinchMult = (earFlinchUntilMs != Long.MIN_VALUE && nowMs < earFlinchUntilMs) ? 0.58f : 1.0f;
		float baseGain = occ.gainMult() * (seatEnclosed ? 0.42f : 1.0f) * earFlinchMult;
		float pitch = 0.945f + nextJitter01() * 0.11f; // +-5.5% natural shot-to-shot timbre randomization across 4 ElevenLabs takes

		if (mix.boltClackOnly()) {
			float v = Math.clamp(0.72f * mix.nearWeight() * baseGain, 0.04f, 1.10f);
			if (isLocalShooter) {
				playLocalNonPositional(soundManager, WEAPON_BOLT_CLACK, v, pitch);
			} else {
				playPositional(soundManager, WEAPON_BOLT_CLACK, v, pitch, muzzle[0], muzzle[1], muzzle[2]);
			}
			return;
		}

		if (occ.muffled()) {
			SoundEvent muffledEv = wk >= 2
				? selectWeaponShotSound(wk, false, false)
				: (isM4 ? WEAPON_M4A1_SHOT_MUFFLED : WEAPON_AK12_SHOT_MUFFLED);
			float weight = Math.max(mix.nearWeight(), Math.max(mix.midWeight(), mix.farWeight()));
			float v = Math.clamp((wk >= 2 ? 0.68f : 1.05f) * weight * baseGain, 0.04f, 1.20f);
			playPositional(soundManager, muffledEv, v, pitch * (wk >= 2 ? 0.80f : 0.94f), muzzle[0], muzzle[1], muzzle[2]);
			return;
		}

		boolean localPointBlank = isLocalShooter && dist < 3.0;
		if (suppressed) {
			SoundEvent suppEv = selectWeaponShotSound(wk, localPointBlank, true);
			float v = Math.clamp(0.92f * mix.nearWeight() * baseGain, 0.04f, 1.15f);
			if (localPointBlank) {
				playLocalNonPositional(soundManager, suppEv, v, pitch);
			} else {
				playPositional(soundManager, suppEv, v, pitch, muzzle[0], muzzle[1], muzzle[2]);
			}
			if (enclosure01 > INDOOR_ENCLOSURE_THRESHOLD && !OpenAlEfxReverb.isLiveIndoorReverbActive()) {
				float tailVol = Math.clamp(0.28f * enclosure01 * mix.nearWeight() * baseGain, 0.02f, 0.55f);
				if (localPointBlank) {
					playLocalNonPositional(soundManager, WEAPON_SHOT_TAIL_INDOOR, tailVol, pitch);
				} else {
					playPositional(soundManager, WEAPON_SHOT_TAIL_INDOOR, tailVol, pitch, muzzle[0], muzzle[1], muzzle[2]);
				}
			}
			return;
		}
		if (mix.nearWeight() > 0.02f) {
			SoundEvent nearEv = selectWeaponShotSound(wk, localPointBlank, false);
			float magnumBoost = (wk == 2 || wk == 5) ? 1.10f : (wk == 3 ? 1.05f : 1.0f);
			float v = Math.clamp((localPointBlank ? 1.24f : 1.12f) * magnumBoost * mix.nearWeight() * baseGain, 0.04f, 1.40f);
			if (localPointBlank) {
				float gainVar = 0.96f + nextJitter01() * 0.08f;
				float crispPitch = 0.975f + nextJitter01() * 0.055f;
				playLocalNonPositional(soundManager, nearEv, Math.clamp(v * gainVar, 0.04f, 1.40f), crispPitch);
				// Crisp close-ear steel bolt/slide snap on semi/auto firearms (skip on manual bolt-action AWM!).
				if (!isBoltAction) {
					playLocalNonPositional(
						soundManager,
						WEAPON_BOLT_CLACK,
						Math.clamp((0.32f + nextJitter01() * 0.10f) * baseGain, 0.04f, 0.48f),
						(wk == 4 ? 1.18f : 0.97f) + nextJitter01() * 0.08f
					);
				}
			} else {
				playPositional(soundManager, nearEv, v, pitch, muzzle[0], muzzle[1], muzzle[2]);
			}
		}
		if (mix.midWeight() > 0.02f) {
			SoundEvent midEv = wk >= 2
				? selectWeaponShotSound(wk, false, false)
				: (isM4 ? WEAPON_M4A1_SHOT_MID : WEAPON_AK12_SHOT_MID);
			float gainScale = wk == 2 ? 1.12f : (wk == 5 ? 1.05f : (wk == 4 ? 0.78f : (wk == 3 ? 1.02f : 1.05f)));
			float v = Math.clamp(gainScale * mix.midWeight() * baseGain, 0.04f, 1.25f);
			playPositional(soundManager, midEv, v, pitch * (wk >= 2 ? 0.94f : 1.0f), muzzle[0], muzzle[1], muzzle[2]);
		}
		if (mix.farWeight() > 0.02f) {
			SoundEvent farEv = wk >= 2
				? selectWeaponShotSound(wk, false, false)
				: (isM4 ? WEAPON_M4A1_SHOT_FAR : WEAPON_AK12_SHOT_FAR);
			float gainScale = wk == 2 ? 0.98f : (wk == 5 ? 0.88f : (wk == 4 ? 0.58f : (wk == 3 ? 0.90f : 0.95f)));
			float v = Math.clamp(gainScale * mix.farWeight() * baseGain, 0.04f, 1.15f);
			playPositional(soundManager, farEv, v, pitch * (wk >= 2 ? 0.86f : 0.96f), muzzle[0], muzzle[1], muzzle[2]);
		}

		// Indoor concrete reverb tail vs open-field tail; skip redundant static indoor tail when live EFX reverb is active indoors.
		boolean indoorShot = enclosure01 > INDOOR_ENCLOSURE_THRESHOLD;
		if (!indoorShot || !OpenAlEfxReverb.isLiveIndoorReverbActive()) {
			SoundEvent tailEv = indoorShot ? WEAPON_SHOT_TAIL_INDOOR : WEAPON_SHOT_TAIL_OUTDOOR;
			// Keep local outdoor tail subtle & non-positional so it wraps around the ears instead of sounding ahead of you!
			float tailScale = indoorShot
				? (0.45f + 0.45f * enclosure01)
				: (localPointBlank ? 0.16f : 0.44f);
			float tierMax = Math.max(mix.nearWeight(), Math.max(mix.midWeight(), mix.farWeight()));
			float tailVol = Math.clamp(tailScale * tierMax * baseGain, 0.02f, 0.95f);
			if (localPointBlank) {
				playLocalNonPositional(soundManager, tailEv, tailVol, 0.97f + nextJitter01() * 0.06f);
			} else {
				playPositional(soundManager, tailEv, tailVol, 0.95f + nextJitter01() * 0.10f, muzzle[0], muzzle[1], muzzle[2]);
			}
		}
	}

	private void handleWeaponBulletImpact(Minecraft mc, SoundManager soundManager, WeaponBulletImpact impact, long nowMs) {
		if (!tryAcquireImpactSoundSlot(ImpactKind.NON_PENETRATION, 0.0f, nowMs)) {
			return;
		}
		double[] pos = impact.pos();
		double dist = distanceToListener(mc, pos[0], pos[1], pos[2]);
		if (dist > 64.0) {
			return;
		}
		SoundEvent ev = selectWeaponImpactSound(impact.materialClass());
		float vol = impact.materialClass() == 0 ? 0.95f : 0.78f;
		float pitch = 0.92f + nextJitter01() * 0.18f;
		playPositionalDelayed(soundManager, ev, vol, pitch, pos[0], pos[1], pos[2], dist);
	}

	private void handleWeaponBulletBounce(Minecraft mc, SoundManager soundManager, WeaponBulletBounce bounce, long nowMs) {
		double[] pos = bounce.pos();
		double dist = distanceToListener(mc, pos[0], pos[1], pos[2]);
		if (dist > 72.0) {
			return;
		}
		SoundEvent ev = selectWeaponRicochetSound(bounce.materialClass());
		// Distinct Doppler-pitched whine dropping slightly on consecutive bounces.
		float pitch = Math.clamp(1.06f - bounce.bounceIndex() * 0.09f - nextJitter01() * 0.12f, 0.72f, 1.15f);
		playPositionalDelayed(soundManager, ev, 0.92f, pitch, pos[0], pos[1], pos[2], dist);
	}

	private Vec3 resolveListenerVec(Minecraft mc) {
		return resolveListenerPosVecOrNull(mc);
	}

	private void recordUavTrackSample(
		int uavId,
		double tSec,
		double[] pos,
		float[] vel,
		UavStateEntry entryRef
	) {
		if (uavId <= 0 || pos == null || pos.length < 3 || vel == null || vel.length < 3) {
			return;
		}
		UavLoops loops = loopsByUav.computeIfAbsent(uavId, k -> new UavLoops());
		loops.track.recordSample(tSec, pos[0], pos[1], pos[2], vel[0], vel[1], vel[2]);
		if (entryRef != null) {
			loops.lastRecordedEntry = entryRef;
		}
	}

	private void tickUavLoops(
		Minecraft client,
		SoundManager soundManager,
		boolean seatEnclosed,
		float worldDuck,
		long nowNs
	) {
		Vec3 listener = resolveListenerPosVec(client);
		double nowSec = nowNs * 1.0e-9;
		double lvx = 0.0;
		double lvy = 0.0;
		double lvz = 0.0;
		boolean camActive = uavCameraState.isActive();
		if (hasPrevListener && camActive == prevListenerCameraActive) {
			double dt = (nowNs - prevListenerNs) * 1.0e-9;
			if (dt > 0.005 && dt < 0.25) {
				double dx = listener.x - prevListenerX;
				double dy = listener.y - prevListenerY;
				double dz = listener.z - prevListenerZ;
				if (dx * dx + dy * dy + dz * dz < 64.0) {
					lvx = dx / dt;
					lvy = dy / dt;
					lvz = dz / dt;
				}
			}
		}
		prevListenerX = listener.x;
		prevListenerY = listener.y;
		prevListenerZ = listener.z;
		prevListenerNs = nowNs;
		prevListenerCameraActive = camActive;
		hasPrevListener = true;

		Set<Integer> liveIds = new HashSet<>();
		ClientLevel level = client != null ? client.level : null;
		for (UavClientEntity uav : worldState.activeUavs()) {
			int uavId = uav.uavId();
			liveIds.add(uavId);
			UavStateEntry curr = uav.currEntry();
			double[] pos = curr.pos();
			float[] vel = curr.vel();

			UavLoops loops = loopsByUav.computeIfAbsent(uavId, k -> new UavLoops());
			if (loops.lastRecordedEntry != curr) {
				loops.track.recordSample(nowSec, pos[0], pos[1], pos[2], vel[0], vel[1], vel[2]);
				loops.lastRecordedEntry = curr;
			}

			EmissionSolution sol = loops.track.solveRetardedEmission(
				nowSec, listener.x, listener.y, listener.z, lvx, lvy, lvz
			);
			double sx = sol.valid() ? sol.x() : pos[0];
			double sy = sol.valid() ? sol.y() : pos[1];
			double sz = sol.valid() ? sol.z() : pos[2];
			float doppler = sol.valid() ? sol.dopplerRatio() : 1.0f;
			double dxToListener = listener.x - sx;
			double dyToListener = listener.y - sy;
			double dzToListener = listener.z - sz;
			double d = sol.valid()
				? sol.distanceM()
				: Math.sqrt(dxToListener * dxToListener + dyToListener * dyToListener + dzToListener * dzToListener);

			double maxRange = uavLoopAttenuationDistanceM(uav.specId());
			if (maxRange <= 0.0 || d >= maxRange) {
				loops.stopAll(soundManager);
				continue;
			}

			if (loops.lastOcclusionCheckNs == Long.MIN_VALUE
				|| nowNs < loops.lastOcclusionCheckNs
				|| nowNs - loops.lastOcclusionCheckNs >= UAV_OCCLUSION_CHECK_INTERVAL_NS) {
				loops.cachedOccludingBlocks = sampleAcousticOcclusionBlocks(
					level, listener.x, listener.y, listener.z, sx, sy, sz
				);
				loops.cachedGroundY = sampleGroundYOrFallback(level, sx, sz, listener.y);
				loops.lastOcclusionCheckNs = nowNs;
			}

			double aglM = Math.max(0.0, sy - loops.cachedGroundY);
			UavAcousticPhysics.AcousticPropagationResult prop = UavAcousticPhysics.computeSample(
				uav.specId(),
				d,
				maxRange,
				dxToListener,
				dyToListener,
				dzToListener,
				curr.yawRad(),
				curr.pitchRad(),
				aglM,
				loops.cachedOccludingBlocks,
				seatEnclosed,
				uavId,
				nowSec
			);
			float commonGain = Math.clamp(prop.compensatedVolume() * worldDuck, 0.0f, 1.0f);
			float lowPassGainHf = prop.lowPassGainHf();
			float speed = (float) Math.sqrt(vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]);

			switch (uav.specId()) {
				case UavAssetRegistry.ID_SHAHED_136 -> {
					boolean engineAlive = (curr.flags() & Sector0Flags.UAV_FLAG_ENGINE_DAMAGED) == 0 && curr.propRpm() > 1.0f;
					boolean diveOrSpiral = curr.flightPhase() == UavFlightPhase.TERMINAL_DIVE
						|| curr.flightPhase() == UavFlightPhase.BURNING_SPIRAL;
					float diveFrac = diveOrSpiral ? Math.clamp((speed - 48.0f) / 30.0f, 0.25f, 1.0f) : 0.0f;
					float engineVol = engineAlive
						? Math.clamp(0.96f * (1.0f - 0.55f * diveFrac) * commonGain, 0.0f, 1.0f)
						: 0.0f;
					float enginePitch = Math.clamp(doppler * (1.0f + 0.16f * diveFrac), 0.50f, 2.0f);
					float screamVol = diveOrSpiral
						? Math.clamp((0.35f + 0.65f * diveFrac) * commonGain, 0.0f, 1.0f)
						: 0.0f;
					float screamPitch = Math.clamp(doppler * (0.94f + 0.24f * diveFrac), 0.50f, 2.0f);
					loops.primaryLoop = syncRetardedLoop(
						soundManager, loops.primaryLoop, UAV_SHAHED_ENGINE_LOOP,
						sx, sy, sz, engineVol, enginePitch, false, lowPassGainHf
					);
					loops.secondaryLoop = syncRetardedLoop(
						soundManager, loops.secondaryLoop, UAV_SHAHED_DIVE_SCREAM,
						sx, sy, sz, screamVol, screamPitch, false, lowPassGainHf
					);
				}
				case UavAssetRegistry.ID_RQ20_PUMA -> {
					if (curr.propRpm() <= 1.0f || (curr.flags() & Sector0Flags.UAV_FLAG_ENGINE_DAMAGED) != 0) {
						loops.stopAll(soundManager);
						continue;
					}
					float vol = Math.clamp(0.78f * commonGain, 0.0f, 1.0f);
					float rpmScale = Math.clamp(0.88f + 0.16f * (curr.propRpm() / 2800.0f), 0.80f, 1.15f);
					float pitch = Math.clamp(doppler * rpmScale, 0.50f, 2.0f);
					loops.primaryLoop = syncRetardedLoop(
						soundManager, loops.primaryLoop, UAV_PUMA_MOTOR_LOOP,
						sx, sy, sz, vol, pitch, false, lowPassGainHf
					);
				}
				case UavAssetRegistry.ID_LANCET_3 -> {
					boolean engineAlive = (curr.flags() & Sector0Flags.UAV_FLAG_ENGINE_DAMAGED) == 0 && curr.propRpm() > 1.0f;
					boolean divingPhase = curr.flightPhase() == UavFlightPhase.TERMINAL_DIVE
						|| curr.flightPhase() == UavFlightPhase.OPTICAL_TERMINAL_LOCK;
					boolean aerodynamicWhine = speed >= 26.0f && divingPhase;
					if (!engineAlive && !aerodynamicWhine) {
						loops.stopAll(soundManager);
						continue;
					}
					float diveBoost = Math.clamp((speed - 24.0f) / 56.0f, 0.0f, 1.0f);
					float vol = Math.clamp((0.68f + 0.32f * diveBoost) * commonGain, 0.0f, 1.0f);
					float pitch = Math.clamp(doppler * (0.86f + 0.38f * diveBoost), 0.50f, 2.0f);
					loops.primaryLoop = syncRetardedLoop(
						soundManager, loops.primaryLoop, UAV_LANCET_DIVE_WHINE,
						sx, sy, sz, vol, pitch, false, lowPassGainHf
					);
				}
				case UavAssetRegistry.ID_FPV_QUAD_10 -> {
					if (curr.propRpm() <= 1.0f || (curr.flags() & Sector0Flags.UAV_FLAG_ENGINE_DAMAGED) != 0) {
						loops.stopAll(soundManager);
						continue;
					}
					float throttle01 = estimateFpvThrottleFromRpm(curr.propRpm());
					float vol = Math.clamp((0.64f + 0.36f * throttle01) * commonGain, 0.0f, 1.0f);
					float pitch = computeFpvLoopPitch(doppler, throttle01);
					loops.primaryLoop = syncRetardedLoop(
						soundManager, loops.primaryLoop, UAV_FPV_SCREAM_LOOP,
						sx, sy, sz, vol, pitch, false, lowPassGainHf
					);
				}
				case UavAssetRegistry.ID_MAVIC_3T -> {
					if (curr.propRpm() <= 1.0f || (curr.flags() & Sector0Flags.UAV_FLAG_ENGINE_DAMAGED) != 0) {
						loops.stopAll(soundManager);
						continue;
					}
					float loadScale = Math.clamp((curr.propRpm() - 1200.0f) / 3600.0f, 0.15f, 1.0f);
					float vol = Math.clamp(0.58f * commonGain, 0.0f, 1.0f);
					float pitch = Math.clamp(
						doppler * (0.88f + 0.24f * loadScale + 0.06f * Math.min(speed / 20.0f, 1.0f)),
						0.50f,
						2.0f
					);
					loops.primaryLoop = syncRetardedLoop(
						soundManager, loops.primaryLoop, UAV_MAVIC_BUZZ_LOOP,
						sx, sy, sz, vol, pitch, false, lowPassGainHf
					);
				}
				default -> loops.stopAll(soundManager);
			}
		}

		Iterator<Map.Entry<Integer, UavLoops>> uavIt = loopsByUav.entrySet().iterator();
		while (uavIt.hasNext()) {
			Map.Entry<Integer, UavLoops> entry = uavIt.next();
			if (!liveIds.contains(entry.getKey())) {
				entry.getValue().stopAll(soundManager);
				uavIt.remove();
			}
		}
	}

	private void tickOperatorHeadsetAudio(SoundManager soundManager) {
		boolean camActive = uavCameraState.isActive();
		int activeId = uavCameraState.activeUavId();
		FpvLinkTelemetry tel = activeId > 0
			? uavCameraState.latestTelemetry()
				.filter(t -> t.uavId() == activeId)
				.orElseGet(() -> worldState.latestFpvTelemetry().filter(t -> t.uavId() == activeId).orElse(null))
			: null;
		UavClientEntity activeUav = activeId > 0 ? worldState.activeUav(activeId).orElse(null) : null;

		boolean fiberOptic = tel != null
			? tel.fiberOptic()
			: (activeUav != null && (activeUav.currEntry().flags() & Sector0Flags.UAV_FLAG_FIBER_OPTIC) != 0);
		boolean fiberSnapped = UavSignalShaderBridge.isFiberSnapped(worldState, activeId, tel);
		float linkQ = tel != null
			? tel.linkQ()
			: ((activeUav != null && (activeUav.currEntry().flags() & Sector0Flags.UAV_FLAG_EW_LOST_LINK) != 0) ? 0.0f : 1.0f);
		boolean opticalLocked = (tel != null && tel.opticalLockVehicleId() > 0)
			|| (activeUav != null && (activeUav.currEntry().flags() & Sector0Flags.UAV_FLAG_OPTICAL_LOCK) != 0);

		float staticVol = computeRadioStaticVolume(camActive, fiberOptic, fiberSnapped, linkQ);
		radioStaticLoop = syncRetardedLoop(
			soundManager, radioStaticLoop, EW_RADIO_STATIC_LOOP, 0.0, 0.0, 0.0, staticVol, 1.0f, true
		);

		HeadsetAlertDecision decision = evaluateHeadsetAlert(
			headsetAlertState, camActive, activeId, linkQ, fiberOptic, fiberSnapped, opticalLocked
		);
		headsetAlertState = decision.nextState();
		switch (decision.alert()) {
			case LINK_LOST -> playLocalNonPositional(soundManager, EW_SIGNAL_LOST_BEEP, 0.78f, 0.94f);
			case FIBER_SNAPPED -> playLocalNonPositional(soundManager, EW_SIGNAL_LOST_BEEP, 0.86f, 0.82f);
			case OPTICAL_LOCK -> playLocalNonPositional(soundManager, EW_SIGNAL_LOST_BEEP, 0.72f, 1.32f);
			case NONE -> {
			}
		}
	}

	private void processQueuedAudioEvents(
		Minecraft client,
		SoundManager soundManager,
		boolean seatEnclosed,
		long nowNs
	) {
		pruneExpiredSlots(recentLaunchSlots, nowNs);
		pruneExpiredSlots(recentBlastSlots, nowNs);
		pruneExpiredDetonationMarkers(audioDetonationMarkers, nowNs);

		Vec3 listener = resolveListenerPosVec(client);

		// 1. UAV launches (RATO booster vs Lancet catapult) with paired cross-source consumption.
		for (UavSpawn spawn : worldState.drainPendingAudioUavSpawns()) {
			double[] pos = spawn.pos();
			double dist = Math.sqrt(distSq(listener, pos[0], pos[1], pos[2]));
			boolean isRato = (spawn.flags() & Sector0Flags.UAV_FLAG_RATO_ATTACHED) != 0
				|| (UavAssetRegistry.ID_SHAHED_136.equals(spawn.specId()) && spawn.ownerLauncherId() > 0);
			if (isRato) {
				maybePlayLaunchSound(
					soundManager, UAV_RATO_LAUNCH, 1.60f, LAUNCH_KIND_RATO, PAIR_LAUNCH_SPAWN, PAIR_LAUNCH_ALL_RATO,
					pos[0], pos[1], pos[2], dist, nowNs
				);
			} else if (UavAssetRegistry.ID_LANCET_3.equals(spawn.specId()) && spawn.ownerLauncherId() > 0) {
				maybePlayLaunchSound(
					soundManager, UAV_CATAPULT_LAUNCH, 1.15f, LAUNCH_KIND_CATAPULT, PAIR_LAUNCH_SPAWN, PAIR_LAUNCH_ALL_CATAPULT,
					pos[0], pos[1], pos[2], dist, nowNs
				);
			}
		}

		for (UavLauncherClientState launcher : worldState.uavLaunchers()) {
			int curState = launcher.state();
			Integer prevState = prevAudioLauncherStateById.put(launcher.launcherId(), curState);
			if ((prevState == null || prevState != UavLauncherClientState.STATE_FIRING)
				&& curState == UavLauncherClientState.STATE_FIRING) {
				double[] pos = launcher.pos();
				double dist = Math.sqrt(distSq(listener, pos[0], pos[1], pos[2]));
				if (UavAssetRegistry.ID_LANCET_3_CATAPULT.equals(launcher.specId())) {
					maybePlayLaunchSound(
						soundManager, UAV_CATAPULT_LAUNCH, 1.15f, LAUNCH_KIND_CATAPULT, PAIR_LAUNCH_STATE, PAIR_LAUNCH_ALL_CATAPULT,
						pos[0], pos[1], pos[2], dist, nowNs
					);
				} else if (UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL.equals(launcher.specId())) {
					maybePlayLaunchSound(
						soundManager, UAV_RATO_LAUNCH, 1.60f, LAUNCH_KIND_RATO, PAIR_LAUNCH_STATE, PAIR_LAUNCH_ALL_RATO,
						pos[0], pos[1], pos[2], dist, nowNs
					);
				}
			}
		}
		prevAudioLauncherStateById.keySet().removeIf(id -> worldState.uavLauncher(id).isEmpty());

		// 2. Blast waves (full 1400m/320m wave-delayed detonation blasts & local shrapnel whiz).
		for (BlastWaveEvent bw : worldState.drainPendingAudioBlastWaveEvents()) {
			double[] origin = bw.origin();
			double dist = Math.sqrt(distSq(listener, origin[0], origin[1], origin[2]));
			int kind = bw.sourceKind();
			if (kind == BlastWaveEvent.SOURCE_SHAHED_DETONATION) {
				if (claimOrConsumePairedSlot(
					recentBlastSlots, BLAST_KIND_SHAHED, PAIR_BLAST_WAVE, PAIR_BLAST_ALL,
					origin[0], origin[1], origin[2], 8.0, nowNs, PAIR_DEDUP_TTL_NS
				)) {
					enqueueWaveSound(soundManager, UAV_SHAHED_EXPLOSION, 1.70f, 0.95f + nextJitter01() * 0.10f, origin[0], origin[1], origin[2], dist, nowNs);
				}
			} else if (kind == BlastWaveEvent.SOURCE_GRENADE_BLAST) {
				if (claimOrConsumePairedSlot(
					recentBlastSlots, BLAST_KIND_ORDNANCE, PAIR_BLAST_WAVE, PAIR_BLAST_ALL,
					origin[0], origin[1], origin[2], 8.0, nowNs, PAIR_DEDUP_TTL_NS
				)) {
					enqueueWaveSound(soundManager, GRENADE_FRAG_BLAST, 1.35f, 0.94f + nextJitter01() * 0.12f, origin[0], origin[1], origin[2], dist, nowNs);
				}
			} else if (kind == BlastWaveEvent.SOURCE_RATO_LAUNCH) {
				maybePlayLaunchSound(
					soundManager, UAV_RATO_LAUNCH, 1.60f, LAUNCH_KIND_RATO, PAIR_LAUNCH_RATO, PAIR_LAUNCH_ALL_RATO,
					origin[0], origin[1], origin[2], dist, nowNs
				);
			}

			boolean explosiveFragments = kind == BlastWaveEvent.SOURCE_EXPLOSION
				|| kind == BlastWaveEvent.SOURCE_SHAHED_DETONATION
				|| kind == BlastWaveEvent.SOURCE_GRENADE_BLAST;
			if (!seatEnclosed && explosiveFragments && bw.tntEqKg() >= 0.05f && dist >= 6.0 && dist <= 55.0) {
				double frac = Math.min(6.0, dist * 0.5) / dist;
				double wx = listener.x + (origin[0] - listener.x) * frac;
				double wy = listener.y + (origin[1] - listener.y) * frac;
				double wz = listener.z + (origin[2] - listener.z) * frac;
				float whizVol = Math.clamp(0.85f * (float) (1.0 - (dist - 6.0) / 55.0 * 0.45), 0.35f, 0.95f);
				enqueueDelayedSound(
					soundManager,
					BALLISTICS_SHRAPNEL_WHIZ,
					whizVol,
					0.92f + nextJitter01() * 0.16f,
					wx, wy, wz,
					computeShrapnelWhizDelaySeconds(dist),
					nowNs
				);
			}
		}

		// 3. UAV despawns (stop retarded loop + warhead detonation fallback & impact dedup).
		for (UavDespawn despawn : worldState.drainPendingAudioUavDespawns()) {
			UavLoops removed = loopsByUav.remove(despawn.uavId());
			if (removed != null) {
				removed.stopAll(soundManager);
			}
			if (!despawn.warheadDetonated()) {
				continue;
			}
			double[] pos = despawn.pos();
			recordAudioDetonation(audioDetonationMarkers, DetonationSourceKind.UAV, despawn.uavId(), pos, nowNs);
			double dist = Math.sqrt(distSq(listener, pos[0], pos[1], pos[2]));
			String specId = worldState.uavSpecIdOrEmpty(despawn.uavId());
			String payloadId = worldState.uavPayloadIdOrEmpty(despawn.uavId());
			if (UavAssetRegistry.ID_SHAHED_136.equals(specId)) {
				if (claimOrConsumePairedSlot(
					recentBlastSlots, BLAST_KIND_SHAHED, PAIR_BLAST_FALLBACK, PAIR_BLAST_ALL,
					pos[0], pos[1], pos[2], 8.0, nowNs, PAIR_DEDUP_TTL_NS
				)) {
					enqueueWaveSound(soundManager, UAV_SHAHED_EXPLOSION, 1.70f, 0.95f + nextJitter01() * 0.10f, pos[0], pos[1], pos[2], dist, nowNs);
				}
			} else if ("og7v_warhead".equals(payloadId)) {
				enqueueWaveSound(soundManager, GRENADE_FRAG_BLAST, 1.40f, 0.94f + nextJitter01() * 0.12f, pos[0], pos[1], pos[2], dist, nowNs);
			} else {
				enqueueWaveSound(soundManager, IMPACT_PEN, 1.45f, 0.95f + nextJitter01() * 0.10f, pos[0], pos[1], pos[2], dist, nowNs);
			}
		}

		// 4. Infantry grenades (pin pull, spoon pop, ground/armor bounces, frag blast fallback).
		for (GrenadeEvent ge : worldState.drainPendingAudioGrenadeEvents()) {
			double[] pos = ge.pos();
			double dist = Math.sqrt(distSq(listener, pos[0], pos[1], pos[2]));
			switch (ge.eventKind()) {
				case 0 -> enqueueWaveSound(soundManager, GRENADE_PIN_PULL, 0.72f, 0.96f + nextJitter01() * 0.08f, pos[0], pos[1], pos[2], dist, nowNs);
				case 1 -> enqueueWaveSound(soundManager, GRENADE_SPOON_POP, 0.85f, 0.96f + nextJitter01() * 0.08f, pos[0], pos[1], pos[2], dist, nowNs);
				case 3 -> {
					Long prevBounce = lastGrenadeBounceNsById.get(ge.grenadeEntityId());
					if (prevBounce == null || nowNs - prevBounce >= GRENADE_BOUNCE_MIN_INTERVAL_NS) {
						lastGrenadeBounceNsById.put(ge.grenadeEntityId(), nowNs);
						enqueueWaveSound(soundManager, GRENADE_BOUNCE, 0.78f, selectGrenadeBouncePitch(nextJitter01()), pos[0], pos[1], pos[2], dist, nowNs);
					}
				}
				case 4 -> {
					lastGrenadeBounceNsById.remove(ge.grenadeEntityId());
					if (claimOrConsumePairedSlot(
						recentBlastSlots, BLAST_KIND_ORDNANCE, PAIR_BLAST_FALLBACK, PAIR_BLAST_ALL,
						pos[0], pos[1], pos[2], 8.0, nowNs, PAIR_DEDUP_TTL_NS
					)) {
						enqueueWaveSound(soundManager, GRENADE_FRAG_BLAST, 1.35f, 0.94f + nextJitter01() * 0.12f, pos[0], pos[1], pos[2], dist, nowNs);
					}
				}
				case 5 -> lastGrenadeBounceNsById.remove(ge.grenadeEntityId());
				default -> {
				}
			}
		}

		// 5. Mavic UAV drop servo release & ordnance detonations.
		for (UavDropProjectile drop : worldState.drainPendingAudioUavDropEvents()) {
			double[] pos = drop.pos();
			double dist = Math.sqrt(distSq(listener, pos[0], pos[1], pos[2]));
			if (drop.eventKind() == 0) {
				if (uavCameraState.isCameraAttachedTo(drop.sourceUavId())) {
					playLocalNonPositional(soundManager, UAV_DROP_SERVO_CLICK, 0.88f, 1.0f);
				} else {
					enqueueWaveSound(soundManager, UAV_DROP_SERVO_CLICK, 0.82f, 1.0f, pos[0], pos[1], pos[2], dist, nowNs);
				}
			} else if (drop.eventKind() == 1 || drop.eventKind() == 2) {
				recordAudioDetonation(audioDetonationMarkers, DetonationSourceKind.DROP, drop.dropId(), pos, nowNs);
				if ("hedp_drop_mun".equals(drop.ordnanceId())) {
					enqueueWaveSound(soundManager, IMPACT_PEN, 1.25f, 0.94f + nextJitter01() * 0.12f, pos[0], pos[1], pos[2], dist, nowNs);
				} else if (claimOrConsumePairedSlot(
					recentBlastSlots, BLAST_KIND_ORDNANCE, PAIR_BLAST_FALLBACK, PAIR_BLAST_ALL,
					pos[0], pos[1], pos[2], 8.0, nowNs, PAIR_DEDUP_TTL_NS
				)) {
					enqueueWaveSound(soundManager, GRENADE_FRAG_BLAST, 1.35f, 0.94f + nextJitter01() * 0.12f, pos[0], pos[1], pos[2], dist, nowNs);
				}
			}
		}

		// 6. Projectile impacts drained last so UAV/drop detonation dedup & shrapnel armor pings work cleanly.
		for (RecordedImpact recorded : worldState.drainPendingAudioImpactRecords()) {
			ProjectileImpact impact = recorded.event();
			if (isShrapnelArmorHit(impact, recorded.spawnedBallistic())) {
				trackedProjectiles.remove(impact.projectileId());
				flybyPlayedProjectiles.remove(impact.projectileId());
				whistlePlayedProjectiles.remove(impact.projectileId());
				if (tryAcquireShrapnelPingSlot(nowNs)) {
					double[] pos = impact.pos();
					double dist = Math.sqrt(distSq(listener, pos[0], pos[1], pos[2]));
					enqueueWaveSound(
						soundManager,
						BALLISTICS_SHRAPNEL_ARMOR_PING,
						0.88f,
						0.90f + nextJitter01() * 0.22f,
						pos[0], pos[1], pos[2],
						dist,
						nowNs
					);
				}
				continue;
			}
			if (tryConsumeAudioDetonation(audioDetonationMarkers, recorded, nowNs)) {
				continue;
			}
			handleImpactSound(client, soundManager, impact, recorded.arrivalMs());
		}
	}

	private void maybePlayLaunchSound(
		SoundManager soundManager,
		SoundEvent event,
		float volume,
		int launchKind,
		int producerBit,
		int allBitsMask,
		double x,
		double y,
		double z,
		double distM,
		long nowNs
	) {
		if (claimOrConsumePairedSlot(
			recentLaunchSlots, launchKind, producerBit, allBitsMask, x, y, z, 12.0, nowNs, PAIR_DEDUP_TTL_NS
		)) {
			enqueueWaveSound(soundManager, event, volume, 0.97f + nextJitter01() * 0.06f, x, y, z, distM, nowNs);
		}
	}

	private boolean tryAcquireShrapnelPingSlot(long nowNs) {
		while (!shrapnelPingTimestampsNs.isEmpty() && nowNs - shrapnelPingTimestampsNs.peekFirst() > SHRAPNEL_PING_WINDOW_NS) {
			shrapnelPingTimestampsNs.pollFirst();
		}
		if (shrapnelPingTimestampsNs.size() >= SHRAPNEL_PING_MAX_PER_WINDOW) {
			return false;
		}
		if (!shrapnelPingTimestampsNs.isEmpty() && nowNs - shrapnelPingTimestampsNs.peekLast() < SHRAPNEL_PING_MIN_GAP_NS) {
			return false;
		}
		shrapnelPingTimestampsNs.addLast(nowNs);
		return true;
	}

	static void recordAudioDetonation(
		ArrayDeque<DetonationMarker> markers,
		DetonationSourceKind sourceKind,
		int id,
		double[] pos,
		long nowNs
	) {
		if (pos == null || pos.length < 3) {
			return;
		}
		while (markers.size() >= MAX_AUDIO_MARKERS) {
			markers.pollFirst();
		}
		markers.addLast(new DetonationMarker(sourceKind, id, pos[0], pos[1], pos[2], nowNs + AUDIO_DETONATION_TTL_NS));
	}

	static boolean tryConsumeAudioDetonation(
		ArrayDeque<DetonationMarker> markers,
		RecordedImpact recorded,
		long nowNs
	) {
		if (recorded == null || recorded.spawnedBallistic()) {
			return false;
		}
		ProjectileImpact impact = recorded.event();
		if (impact.tntEqKg() <= 0.0f || impact.hitVehicleId().isEmpty()) {
			return false;
		}
		double[] pos = impact.pos();
		DetonationSourceKind preferred = impact.caliberMm() <= 45.0f ? DetonationSourceKind.DROP : DetonationSourceKind.UAV;
		DetonationMarker bestFallback = null;
		Iterator<DetonationMarker> it = markers.iterator();
		while (it.hasNext()) {
			DetonationMarker marker = it.next();
			if (marker.expiresNs() <= nowNs) {
				it.remove();
				continue;
			}
			if (marker.id() != impact.projectileId()) {
				continue;
			}
			double dx = pos[0] - marker.x();
			double dy = pos[1] - marker.y();
			double dz = pos[2] - marker.z();
			if (dx * dx + dy * dy + dz * dz <= 64.0) {
				if (marker.sourceKind() == preferred) {
					it.remove();
					return true;
				}
				if (bestFallback == null) {
					bestFallback = marker;
				}
			}
		}
		if (bestFallback != null) {
			markers.remove(bestFallback);
			return true;
		}
		return false;
	}

	static boolean claimOrConsumePairedSlot(
		ArrayDeque<PairedEventSlot> slots,
		int kindTag,
		int producerBit,
		int allBitsMask,
		double x,
		double y,
		double z,
		double radiusM,
		long nowNs,
		long ttlNs
	) {
		pruneExpiredSlots(slots, nowNs);
		double rSq = radiusM * radiusM;
		Iterator<PairedEventSlot> it = slots.iterator();
		while (it.hasNext()) {
			PairedEventSlot slot = it.next();
			if (slot.kindTag != kindTag || (slot.seenMask & producerBit) != 0) {
				continue;
			}
			double dx = x - slot.x;
			double dy = y - slot.y;
			double dz = z - slot.z;
			if (dx * dx + dy * dy + dz * dz <= rSq) {
				slot.seenMask |= producerBit;
				if ((slot.seenMask & allBitsMask) == allBitsMask) {
					it.remove();
				}
				return false;
			}
		}
		while (slots.size() >= MAX_AUDIO_MARKERS) {
			slots.pollFirst();
		}
		slots.addLast(new PairedEventSlot(kindTag, producerBit, x, y, z, nowNs + ttlNs));
		return true;
	}

	private static void pruneExpiredSlots(ArrayDeque<PairedEventSlot> slots, long nowNs) {
		Iterator<PairedEventSlot> it = slots.iterator();
		while (it.hasNext()) {
			if (it.next().expiresNs <= nowNs) {
				it.remove();
			}
		}
	}

	private static void pruneExpiredDetonationMarkers(ArrayDeque<DetonationMarker> markers, long nowNs) {
		Iterator<DetonationMarker> it = markers.iterator();
		while (it.hasNext()) {
			if (it.next().expiresNs() <= nowNs) {
				it.remove();
			}
		}
	}

	private static int sampleAcousticOcclusionBlocks(
		ClientLevel level,
		double lx, double ly, double lz,
		double sx, double sy, double sz
	) {
		if (level == null) {
			return 0;
		}
		BlockPos.MutableBlockPos cursor = new BlockPos.MutableBlockPos();
		return countAcousticOcclusionBlocks(
			(x, y, z) -> {
				if (!level.hasChunk(x >> 4, z >> 4)) {
					return false;
				}
				cursor.set(x, y, z);
				return !level.getBlockState(cursor).getCollisionShape(level, cursor).isEmpty();
			},
			lx, ly, lz, sx, sy, sz
		);
	}

	static int countAcousticOcclusionBlocks(
		SolidBlockQuery world,
		double lx, double ly, double lz,
		double sx, double sy, double sz
	) {
		if (world == null
			|| !Double.isFinite(lx) || !Double.isFinite(ly) || !Double.isFinite(lz)
			|| !Double.isFinite(sx) || !Double.isFinite(sy) || !Double.isFinite(sz)) {
			return 0;
		}
		double dx = sx - lx;
		double dy = sy - ly;
		double dz = sz - lz;
		double len = Math.sqrt(dx * dx + dy * dy + dz * dz);
		if (len <= 2.0 * UAV_OCCLUSION_ENDPOINT_MARGIN_M) {
			return 0;
		}
		double startS = UAV_OCCLUSION_ENDPOINT_MARGIN_M;
		double endS = len - UAV_OCCLUSION_ENDPOINT_MARGIN_M;
		double invLen = 1.0 / len;
		double dirX = dx * invLen;
		double dirY = dy * invLen;
		double dirZ = dz * invLen;

		int lastBx = Integer.MIN_VALUE;
		int lastBy = Integer.MIN_VALUE;
		int lastBz = Integer.MIN_VALUE;
		int solidCount = 0;

		double span = endS - startS;
		if (span <= UAV_OCCLUSION_NEAR_BAND_M) {
			int steps = Math.clamp((int) Math.ceil(span / 0.75), 2, UAV_OCCLUSION_MAX_STEPS - 1);
			for (int i = 0; i <= steps; i++) {
				double s = startS + (span * i) / steps;
				int bx = (int) Math.floor(lx + dirX * s);
				int by = (int) Math.floor(ly + dirY * s);
				int bz = (int) Math.floor(lz + dirZ * s);
				if (bx == lastBx && by == lastBy && bz == lastBz) {
					continue;
				}
				lastBx = bx;
				lastBy = by;
				lastBz = bz;
				if (world.isSolid(bx, by, bz) && ++solidCount >= UAV_OCCLUSION_MAX_BLOCKS) {
					return UAV_OCCLUSION_MAX_BLOCKS;
				}
			}
			return solidCount;
		}

		// Hybrid 2-band O(1) raymarch (<= 64 queries): dense 0.75 m near listener catches 1-block walls/roofs,
		// then uniform far steps catch hills/buildings across the rest of the segment.
		double splitS = startS + 18.0;
		int nearSteps = 24;
		for (int i = 0; i <= nearSteps; i++) {
			double s = startS + ((splitS - startS) * i) / nearSteps;
			int bx = (int) Math.floor(lx + dirX * s);
			int by = (int) Math.floor(ly + dirY * s);
			int bz = (int) Math.floor(lz + dirZ * s);
			if (bx == lastBx && by == lastBy && bz == lastBz) {
				continue;
			}
			lastBx = bx;
			lastBy = by;
			lastBz = bz;
			if (world.isSolid(bx, by, bz) && ++solidCount >= UAV_OCCLUSION_MAX_BLOCKS) {
				return UAV_OCCLUSION_MAX_BLOCKS;
			}
		}
		int farSteps = UAV_OCCLUSION_MAX_STEPS - nearSteps - 1;
		double farSpan = endS - splitS;
		for (int i = 1; i <= farSteps; i++) {
			double s = splitS + (farSpan * i) / farSteps;
			int bx = (int) Math.floor(lx + dirX * s);
			int by = (int) Math.floor(ly + dirY * s);
			int bz = (int) Math.floor(lz + dirZ * s);
			if (bx == lastBx && by == lastBy && bz == lastBz) {
				continue;
			}
			lastBx = bx;
			lastBy = by;
			lastBz = bz;
			if (world.isSolid(bx, by, bz) && ++solidCount >= UAV_OCCLUSION_MAX_BLOCKS) {
				return UAV_OCCLUSION_MAX_BLOCKS;
			}
		}
		return solidCount;
	}

	private static double sampleGroundYOrFallback(
		ClientLevel level,
		double sx,
		double sz,
		double fallbackY
	) {
		if (level == null || !Double.isFinite(sx) || !Double.isFinite(sz)) {
			return fallbackY;
		}
		int bx = (int) Math.floor(sx);
		int bz = (int) Math.floor(sz);
		if (!level.hasChunk(bx >> 4, bz >> 4)) {
			return fallbackY;
		}
		int surfaceY = level.getHeight(Heightmap.Types.MOTION_BLOCKING_NO_LEAVES, bx, bz);
		return surfaceY > level.getMinY() ? surfaceY : fallbackY;
	}

	private RetardedLoopSound syncRetardedLoop(
		SoundManager soundManager,
		RetardedLoopSound current,
		SoundEvent event,
		double x, double y, double z,
		float targetVol,
		float targetPitch,
		boolean relative
	) {
		return syncRetardedLoop(
			soundManager, current, event, x, y, z, targetVol, targetPitch, relative,
			UavAcousticPhysics.MAX_LOWPASS_GAIN_HF
		);
	}

	private RetardedLoopSound syncRetardedLoop(
		SoundManager soundManager,
		RetardedLoopSound current,
		SoundEvent event,
		double x, double y, double z,
		float targetVol,
		float targetPitch,
		boolean relative,
		float targetLowPassGainHf
	) {
		if (targetVol <= LOOP_ACTIVE_EPS) {
			stopRetardedOne(current, soundManager);
			return null;
		}
		if (current == null || current.isRelative() != relative || current.isStopped() || !soundManager.isActive(current)) {
			stopRetardedOne(current, soundManager);
			float startVol = relative ? targetVol : Math.min(targetVol, 0.04f);
			RetardedLoopSound created = new RetardedLoopSound(
				event, SoundSource.PLAYERS, x, y, z, startVol, targetPitch, relative, targetLowPassGainHf
			);
			created.updateTarget(x, y, z, targetVol, targetPitch, targetLowPassGainHf);
			soundManager.play(created);
			return created;
		}
		current.updateTarget(x, y, z, targetVol, targetPitch, targetLowPassGainHf);
		return current;
	}

	private static void stopRetardedOne(RetardedLoopSound loop, SoundManager soundManager) {
		if (loop != null) {
			loop.stopLoop();
			if (soundManager != null) {
				soundManager.stop(loop);
			}
		}
	}

	private void flushDelayedSounds(SoundManager soundManager, long nowNs) {
		if (delayedSounds.isEmpty()) {
			return;
		}
		Iterator<DelayedSound> it = delayedSounds.iterator();
		while (it.hasNext()) {
			DelayedSound ds = it.next();
			if (ds.dueNs() <= nowNs) {
				it.remove();
				playPositional(soundManager, ds.event(), ds.volume(), ds.pitch(), ds.x(), ds.y(), ds.z());
			}
		}
	}

	private void enqueueWaveSound(
		SoundManager soundManager,
		SoundEvent event,
		float volume,
		float pitch,
		double x, double y, double z,
		double distM,
		long nowNs
	) {
		enqueueDelayedSound(soundManager, event, volume, pitch, x, y, z, waveArrivalDelaySeconds(distM), nowNs);
	}

	private void enqueueDelayedSound(
		SoundManager soundManager,
		SoundEvent event,
		float volume,
		float pitch,
		double x, double y, double z,
		float delayS,
		long nowNs
	) {
		if (event == null || soundManager == null) {
			return;
		}
		if (!Float.isFinite(delayS) || delayS <= 0.01f) {
			playPositional(soundManager, event, volume, pitch, x, y, z);
			return;
		}
		while (delayedSounds.size() >= MAX_DELAYED_SOUNDS) {
			delayedSounds.pollFirst();
		}
		long delayNs = Math.round(Math.clamp(delayS, 0.0f, MAX_WAVE_DELAY_S) * 1_000_000_000.0);
		delayedSounds.addLast(new DelayedSound(nowNs + delayNs, event, volume, pitch, x, y, z));
	}

	public void tickConcussionAudio(Minecraft client) {
		boolean enclosed = ConcussionController.isLocalPlayerEnclosed(worldState, assetRegistry);
		tickConcussionAudio(client, ConcussionController.shared(), enclosed);
	}

	private long lastMildTinnitusPlayMs = Long.MIN_VALUE;

	public void tickConcussionAudio(Minecraft client, ConcussionController concussion, boolean seatEnclosed) {
		SoundManager soundManager = client != null ? client.getSoundManager() : null;
		long nowMs = System.currentTimeMillis();
		concussionAudioMixer.tick(soundManager, concussion, seatEnclosed, nowMs);
		if (soundManager != null && concussion != null && !seatEnclosed) {
			float mildRingGain = concussion.consumePendingAcousticRingGain();
			if (mildRingGain > 0.04f
				&& (lastMildTinnitusPlayMs == Long.MIN_VALUE || nowMs - lastMildTinnitusPlayMs >= 1800L)) {
				lastMildTinnitusPlayMs = nowMs;
				playLocalNonPositional(soundManager, AUDIO_TINNITUS_MILD, mildRingGain, 0.98f + nextJitter01() * 0.04f);
			}
		}
	}

	public static SoundEvent selectPlayerVocalSound(int vocalKind) {
		return switch (vocalKind) {
			case com.sector0.client.protocol.Sector0Messages.VOCAL_PAIN_SHARP_HIT -> MED_VOICE_PAIN_SHARP_HIT;
			case com.sector0.client.protocol.Sector0Messages.VOCAL_PAIN_FRACTURE -> MED_VOICE_PAIN_FRACTURE;
			case com.sector0.client.protocol.Sector0Messages.VOCAL_PAIN_BLEED_WEAK -> MED_VOICE_PAIN_BLEED_WEAK;
			case com.sector0.client.protocol.Sector0Messages.VOCAL_PAIN_BURN -> MED_VOICE_PAIN_BURN;
			case com.sector0.client.protocol.Sector0Messages.VOCAL_PAIN_STOMACH_NAUSEA -> MED_VOICE_PAIN_STOMACH_NAUSEA;
			case com.sector0.client.protocol.Sector0Messages.VOCAL_EXERTION_BREATH -> PLAYER_VOICE_EXERTION_BREATH;
			case com.sector0.client.protocol.Sector0Messages.VOCAL_JUMP_EFFORT -> PLAYER_VOICE_JUMP_EFFORT;
			default -> MED_VOICE_PAIN_SHARP_HIT;
		};
	}

	private void drainPlayerVocalEvents(Minecraft mc, SoundManager soundManager) {
		List<PlayerVocalEvent> events = worldState.drainPendingVocalEvents();
		if (events.isEmpty()) {
			return;
		}
		int localId = worldState.localPlayerEntityId();
		boolean seatEnclosed = ConcussionController.isLocalPlayerEnclosed(worldState, assetRegistry);
		Vec3 listener = resolveListenerVec(mc);
		for (PlayerVocalEvent ev : events) {
			boolean isLocal = localId != Integer.MIN_VALUE && ev.entityId() == localId;
			int kind = ev.vocalKind();
			float intensity = Math.clamp(ev.intensityQ() / 255.0f, 0.20f, 1.0f);
			com.sector0.client.vfx.ColdBreathController.shared().requestVocalExhale(ev.entityId(), intensity);
			// Avoid overlapping local playback for vocal cues already driven locally by Sector0ClientMod / MedicalAudioController,
			// while still playing all 7 pools spatially in 3D for remote peers within 18 m.
			if (isLocal) {
				long nowMs = System.currentTimeMillis();
				if (kind == com.sector0.client.protocol.Sector0Messages.VOCAL_JUMP_EFFORT
					|| kind == com.sector0.client.protocol.Sector0Messages.VOCAL_PAIN_STOMACH_NAUSEA
					|| kind == com.sector0.client.protocol.Sector0Messages.VOCAL_PAIN_FRACTURE
					|| kind == com.sector0.client.protocol.Sector0Messages.VOCAL_PAIN_BLEED_WEAK) {
					continue;
				}
				if (kind == com.sector0.client.protocol.Sector0Messages.VOCAL_EXERTION_BREATH) {
					var detMed = worldState.localDetailedMedical().orElse(null);
					if (MedicalAudioController.isLocalVocalBusy(nowMs)
						|| (detMed != null && (detMed.effectivePain01() >= 0.20f || detMed.limpMode() > 0))) {
						continue;
					}
				} else if (MedicalAudioController.isLocalVocalBusy(nowMs)) {
					continue;
				}
				SoundEvent sound = selectPlayerVocalSound(kind);
				float pitch = 0.95f + nextJitter01() * 0.10f;
				float vol = Math.clamp((0.28f + 0.44f * intensity), 0.18f, 0.78f);
				playLocalNonPositional(soundManager, sound, vol, pitch);
				MedicalAudioController.markLocalVocalPlayed(nowMs, 2400L);
				continue;
			}
			SoundEvent sound = selectPlayerVocalSound(kind);
			float pitch = 0.95f + nextJitter01() * 0.10f;
			{
				double[] pos = ev.pos();
				double dist = distanceToListener(mc, pos[0], pos[1], pos[2]);
				if (dist > 18.5) {
					continue;
				}
				OcclusionResult occ = OcclusionResult.CLEAR;
				if (dist >= 1.5 && mc.level != null && listener != null) {
					occ = evaluateWallOcclusion(
						pos[0], pos[1], pos[2],
						listener.x, listener.y, listener.z,
						new LevelSolidBlockQuery(mc.level)
					);
				}
				float distAtten = Math.clamp(1.0f - (float) (dist / 18.5), 0.0f, 1.0f);
				float vol = Math.clamp((0.35f + 0.65f * intensity) * distAtten * occ.gainMult() * (seatEnclosed ? 0.35f : 1.0f), 0.04f, 0.95f);
				playPositional(soundManager, sound, vol, occ.muffled() ? pitch * 0.93f : pitch, pos[0], pos[1], pos[2]);
			}
		}
	}

	private VehicleLoopSound syncLoop(
		SoundManager soundManager,
		VehicleLoopSound current,
		SoundEvent event,
		double x, double y, double z,
		float targetVol,
		float targetPitch
	) {
		if (targetVol <= LOOP_ACTIVE_EPS) {
			stopOne(current, soundManager);
			return null;
		}
		if (current == null || current.isStopped() || !soundManager.isActive(current)) {
			float startVol = Math.min(targetVol, 0.04f);
			VehicleLoopSound created = new VehicleLoopSound(
				event, SoundSource.PLAYERS, x, y, z, startVol, targetPitch, false
			);
			created.updateTarget(x, y, z, targetVol, targetPitch, false);
			soundManager.play(created);
			return created;
		}
		current.updateTarget(x, y, z, targetVol, targetPitch, false);
		return current;
	}

	private void removeVehicle(int vehicleId, SoundManager soundManager) {
		VehicleLoops loops = loopsByVehicle.remove(vehicleId);
		if (loops != null) {
			loops.stopAll(soundManager);
		}
		cleanupVehicleMaps(vehicleId);
	}

	private void cleanupVehicleMaps(int vehicleId) {
		lastMgSoundMsByVehicle.remove(vehicleId);
		lastSmokeSoundMsByVehicle.remove(vehicleId);
		lastReloadByVehicle.remove(vehicleId);
		lastLrfByVehicle.remove(vehicleId);
		lastExtFlagsByVehicle.remove(vehicleId);
	}

	private static void stopOne(VehicleLoopSound loop, SoundManager soundManager) {
		if (loop != null) {
			loop.stopLoop();
			if (soundManager != null) {
				soundManager.stop(loop);
			}
		}
	}

	private SoundInstance playLocalWorldSound(SoundManager soundManager, SoundEvent event, float volume, float pitch) {
		float duck = isSoundDuckedByOperatorCamera(event) ? computeOperatorWorldDuckGain(uavCameraState.isActive()) : 1.0f;
		return playLocalNonPositional(soundManager, event, volume * duck, pitch);
	}

	private static SoundInstance playLocalNonPositional(SoundManager soundManager, SoundEvent event, float volume, float pitch) {
		SimpleSoundInstance inst = new SimpleSoundInstance(
			event.location(),
			SoundSource.PLAYERS,
			volume,
			pitch,
			SoundInstance.createUnseededRandom(),
			false,
			0,
			Attenuation.NONE,
			0.0, 0.0, 0.0,
			true
		);
		soundManager.play(inst);
		return inst;
	}

	private VehicleSpec resolveSpec(String specId) {
		if (assetRegistry == null || specId == null) {
			return null;
		}
		try {
			return assetRegistry.get(specId).spec();
		} catch (RuntimeException ignored) {
			return null;
		}
	}

	private NationId resolveNation(int vehicleId) {
		VehicleSpec spec = worldState.vehicle(vehicleId).map(v -> resolveSpec(v.specId())).orElse(null);
		return spec != null ? spec.nation() : NationId.USA;
	}

	private void playPositional(
		SoundManager soundManager,
		SoundEvent event,
		float volume,
		float pitch,
		double x, double y, double z
	) {
		float duck = concussionAudioMixer.worldDuckGain()
			* (isSoundDuckedByOperatorCamera(event) ? computeOperatorWorldDuckGain(uavCameraState.isActive()) : 1.0f);
		float ducked = volume * duck;
		SimpleSoundInstance inst = new SimpleSoundInstance(
			event, SoundSource.PLAYERS, ducked, pitch, SoundInstance.createUnseededRandom(), x, y, z
		);
		soundManager.play(inst);
	}

	private void playPositionalDelayed(
		SoundManager soundManager,
		SoundEvent event,
		float volume,
		float pitch,
		double x, double y, double z,
		double distM
	) {
		enqueueDelayedSound(
			soundManager, event, volume, pitch, x, y, z, waveArrivalDelaySeconds(distM), System.nanoTime()
		);
	}

	private Vec3 resolveListenerPosVec(Minecraft mc) {
		Vec3 v = resolveListenerPosVecOrNull(mc);
		return v != null ? v : Vec3.ZERO;
	}

	private Vec3 resolveListenerPosVecOrNull(Minecraft mc) {
		if (mc == null) {
			return null;
		}
		Vec3 playerEyePos = mc.player != null ? mc.player.getEyePosition() : null;
		Vec3 cameraPos = null;
		if (mc.gameRenderer != null) {
			Camera cam = mc.gameRenderer.mainCamera();
			if (cam != null && cam.isInitialized()) {
				cameraPos = cam.position();
			}
		}
		return selectListenerPosition(uavCameraState.isActive(), cameraPos, playerEyePos);
	}

	private static double distSq(Vec3 a, double x, double y, double z) {
		double dx = x - a.x;
		double dy = y - a.y;
		double dz = z - a.z;
		return dx * dx + dy * dy + dz * dz;
	}

	private double distanceToListener(Minecraft mc, double x, double y, double z) {
		Vec3 listener = resolveListenerPosVecOrNull(mc);
		return listener == null ? 0.0 : Math.sqrt(distSq(listener, x, y, z));
	}

	private float nextJitter01() {
		int h = (++pitchJitterCounter) * 1664525 + 1013904223;
		return ((h >>> 16) & 0xFF) / 255.0f;
	}

	private static SoundEvent soundEvent(String path) {
		return SoundEvent.createVariableRangeEvent(Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, path));
	}

	private static float wrapAngleRad(float a) {
		if (!Float.isFinite(a)) {
			return 0.0f;
		}
		return (float) Math.atan2(Math.sin(a), Math.cos(a));
	}

	/** Plays spatial 3D Block 5 tactical gear foley (Velcro, buckle, plate slide, backpack zip, heavy kit rattle). */
	public void playGearFoley(Minecraft mc, GearFoleyEvent ev) {
		if (mc == null || mc.level == null || ev == null) {
			return;
		}
		SoundManager sm = mc.getSoundManager();
		if (sm == null) {
			return;
		}
		SoundEvent se = switch (ev.kind()) {
			case VEST_VELCRO -> GEAR_VEST_VELCRO;
			case HELMET_BUCKLE -> GEAR_HELMET_BUCKLE;
			case PLATE_SLIDE_CERAMIC -> GEAR_PLATE_SLIDE_CERAMIC;
			case PLATE_SLIDE_STEEL -> GEAR_PLATE_SLIDE_STEEL;
			case PLATE_SLIDE_UHMWPE -> GEAR_PLATE_SLIDE_UHMWPE;
			case BACKPACK_ZIP_OPEN -> GEAR_BACKPACK_ZIP_OPEN;
			case BACKPACK_ZIP_CLOSE -> GEAR_BACKPACK_ZIP_CLOSE;
			case RATTLE_HEAVY -> GEAR_RATTLE_HEAVY;
		};
		if (mc.player != null && ev.entityId() == mc.player.getId()) {
			sm.play(SimpleSoundInstance.forUI(se, ev.pitch(), Math.clamp(ev.gain(), 0.05f, 1.0f)));
			return;
		}
		var ent = mc.level.getEntity(ev.entityId());
		if (ent != null) {
			playPositional(sm, se, Math.clamp(ev.gain(), 0.05f, 1.0f), ev.pitch(),
				ent.getX(), ent.getY() + 1.25, ent.getZ());
		}
	}

	private long lastArmorBreathSoundMs;

	/**
	 * Resolves the primary sound event for an armor impact or helmet ricochet by
	 * {@code (bodyZone, outcome, material)} for both 1P victim and 3P observers.
	 */
	public static SoundEvent selectArmorImpactPrimarySound(int bodyZone, int outcome, int material) {
		if (outcome == 2) { // Ricochet
			return bodyZone == 0 ? GEAR_RICOCHET_HELMET : WEAPON_RICOCHET_METAL;
		}
		if (bodyZone == 0) { // Helmet non-ricochet stop/pen
			return PLAYER_HELMET_BUMP;
		}
		if (material == 3) { // Steel plate
			return WEAPON_IMPACT_METAL;
		}
		if (material == 2) { // Ceramic plate
			return WEAPON_IMPACT_STONE;
		}
		return PLAYER_HELMET_BUMP; // Aramid / UHMWPE soft vest or poly plate
	}

	/**
	 * Plays crisp non-muffled 1P layered armor/helmet impact audio for the local victim
	 * (UI channel bypasses own-helmet low-pass filter) and material-specific 3D positional audio for 3P observers.
	 */
	public void playArmorImpact(Minecraft mc, ArmorImpactEvent ev) {
		if (mc == null || ev == null) {
			return;
		}
		SoundManager sm = mc.getSoundManager();
		if (sm == null) {
			return;
		}
		int localId = mc.player != null ? mc.player.getId() : Integer.MIN_VALUE;
		boolean isLocalVictim = localId != Integer.MIN_VALUE && ev.targetEntityId() == localId;
		int zone = ev.bodyZone();
		int outcome = ev.outcome();
		int mat = ev.material();

		if (isLocalVictim) {
			float j = nextJitter01();
			if (outcome == 2 && zone == 0) {
				// 1P Helmet ricochet: bright metallic helmet bell-clang + cranial shell thwack (tinnitus handled by ConcussionController).
				sm.play(SimpleSoundInstance.forUI(GEAR_RICOCHET_HELMET, 0.96f + j * 0.12f, 1.0f));
				sm.play(SimpleSoundInstance.forUI(PLAYER_HELMET_BUMP, 1.12f + j * 0.08f, 0.76f));
			} else if (outcome == 2) {
				// 1P Steel chest plate ricochet: sharp steel deflection + armor ping + light chest punch.
				sm.play(SimpleSoundInstance.forUI(WEAPON_RICOCHET_METAL, 0.98f + j * 0.12f, 0.90f));
				sm.play(SimpleSoundInstance.forUI(BALLISTICS_SHRAPNEL_ARMOR_PING, 1.04f + j * 0.10f, 0.65f));
				sm.play(SimpleSoundInstance.forUI(PLAYER_MELEE_PUNCH_HIT, 0.88f + j * 0.06f, 0.48f));
			} else if (zone == 0 && outcome == 0) {
				// 1P Helmet direct stop (blunt trauma): heavy skull-ringing shell thwack + dull cranial punch.
				sm.play(SimpleSoundInstance.forUI(PLAYER_HELMET_BUMP, 0.80f + j * 0.08f, 0.98f));
				sm.play(SimpleSoundInstance.forUI(PLAYER_MELEE_PUNCH_HIT, 0.82f + j * 0.08f, 0.72f));
				sm.play(SimpleSoundInstance.forUI(BALLISTICS_SHRAPNEL_ARMOR_PING, 0.86f + j * 0.08f, 0.44f));
			} else if (outcome == 0) {
				// 1P Vest / plate bullet absorption: heavy blunt chest thump + plate material signature + wind-knocked gasp.
				sm.play(SimpleSoundInstance.forUI(PLAYER_MELEE_PUNCH_HIT, 0.74f + j * 0.08f, 0.86f));
				if (mat == 3) { // Steel BR5 plate
					sm.play(SimpleSoundInstance.forUI(WEAPON_IMPACT_METAL, 0.92f + j * 0.10f, 0.76f));
					sm.play(SimpleSoundInstance.forUI(BALLISTICS_SHRAPNEL_ARMOR_PING, 1.04f + j * 0.10f, 0.48f));
				} else if (mat == 2) { // Ceramic BR4 plate crack
					sm.play(SimpleSoundInstance.forUI(WEAPON_IMPACT_STONE, 1.16f + j * 0.12f, 0.82f));
				} else { // Aramid / UHMWPE tight Kevlar slap
					sm.play(SimpleSoundInstance.forUI(PLAYER_HELMET_BUMP, 0.76f + j * 0.08f, 0.72f));
				}
				long nowMs = System.currentTimeMillis();
				if (nowMs - lastArmorBreathSoundMs >= 900L) {
					lastArmorBreathSoundMs = nowMs;
					sm.play(SimpleSoundInstance.forUI(PLAYER_VOICE_EXERTION_BREATH, 0.90f + j * 0.08f, 0.50f));
				}
			} else {
				// 1P Armor penetrated: brief material crack before flesh impact.
				SoundEvent se = selectArmorImpactPrimarySound(zone, outcome, mat);
				sm.play(SimpleSoundInstance.forUI(se, 0.96f + j * 0.10f, 0.62f));
			}
			return;
		}

		double[] p = ev.pos();
		SoundEvent se = selectArmorImpactPrimarySound(zone, outcome, mat);
		float vol;
		float pitch;
		if (outcome == 2) {
			vol = 0.92f;
			pitch = 0.95f + nextJitter01() * 0.14f;
		} else if (mat == 3) {
			vol = 0.78f;
			pitch = 0.92f + nextJitter01() * 0.12f;
		} else if (mat == 2) {
			vol = 0.72f;
			pitch = 1.08f + nextJitter01() * 0.12f;
		} else {
			vol = 0.66f;
			pitch = 0.82f + nextJitter01() * 0.10f;
		}
		playPositional(sm, se, vol, pitch, p[0], p[1], p[2]);
	}

	public void playLocalNvgToggle(Minecraft mc, boolean on) {
		if (mc == null) {
			return;
		}
		SoundManager sm = mc.getSoundManager();
		if (sm != null) {
			sm.play(SimpleSoundInstance.forUI(on ? WEAPON_NVG_TOGGLE_ON : WEAPON_NVG_TOGGLE_OFF, 1.0f, 0.85f));
		}
		if (!on) {
			lastNvgHumStartMs = 0L;
		}
	}

	/** Sustains a subtle Gen3 EOP power-supply hum while infantry NVG is active. */
	public void tickNvgHumLoop(Minecraft mc, boolean nvgActive) {
		if (!nvgActive || mc == null) {
			lastNvgHumStartMs = 0L;
			return;
		}
		long now = System.currentTimeMillis();
		if (lastNvgHumStartMs == 0L || (now - lastNvgHumStartMs) >= 3550L) {
			SoundManager sm = mc.getSoundManager();
			if (sm != null) {
				sm.play(SimpleSoundInstance.forUI(GEAR_NVG_HUM_LOOP, 1.0f, 0.12f));
				lastNvgHumStartMs = now;
			}
		}
	}

	private static float finiteOrZero(float v) {
		return Float.isFinite(v) ? v : 0.0f;
	}
}
