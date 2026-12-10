package com.sector0.client.audio;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.audio.Sector0AudioEngine.VehicleLoopMix;
import com.sector0.client.model.VehicleSpec.ChassisKind;
import com.sector0.client.model.VehicleSpec.EngineKind;
import com.sector0.client.model.VehicleSpec.NationId;
import com.sector0.client.model.VehicleSpec.WeaponRole;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.CrewVoiceKind;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.VehicleCueKind;
import com.sector0.client.state.ClientWorldState;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Map;
import net.minecraft.sounds.SoundEvent;
import org.junit.jupiter.api.Test;

final class Sector0AudioEngineTest {

	@Test
	void turbineLoopsCrossfadeFromIdleToHighAcross750To3000Rpm() {
		VehicleLoopMix idle = Sector0AudioEngine.computeLoopMix(750.0f, 0.0f, 0.0f, 0.0f, false, false, false, false);
		VehicleLoopMix mid = Sector0AudioEngine.computeLoopMix(1875.0f, 6.0f, 0.0f, 0.0f, false, false, false, false);
		VehicleLoopMix high = Sector0AudioEngine.computeLoopMix(3000.0f, 16.0f, 0.0f, 0.0f, false, false, false, false);

		assertTrue(idle.idleVol() > 0.75f, "expected strong idle rumble at 750 RPM");
		assertEquals(0.0f, idle.highVol(), 1e-5f, "high turbine whine should be silent at 750 RPM");

		assertTrue(mid.idleVol() > 0.25f && mid.highVol() > 0.25f, "expected crossfade at mid RPM");
		assertTrue(high.highVol() > high.idleVol(), "high turbine should dominate at 3000 RPM");
		assertTrue(high.highPitch() > idle.highPitch(), "turbine pitch should rise with RPM");
		assertTrue(high.idlePitch() > idle.idlePitch());
	}

	@Test
	void tracksAndTurretTraverseScaleAboveActivationThresholds() {
		VehicleLoopMix parked = Sector0AudioEngine.computeLoopMix(800.0f, 0.0f, 0.0f, 0.02f, false, false, false, false);
		assertEquals(0.0f, parked.tracksVol(), 1e-5f);
		assertEquals(0.0f, parked.traverseVol(), 1e-5f, "micro-jitter below threshold must stay silent");

		VehicleLoopMix moving = Sector0AudioEngine.computeLoopMix(2200.0f, 12.0f, 0.05f, 0.55f, false, false, false, false);
		assertTrue(moving.tracksVol() > 0.70f, "moving tank must have loud track clatter");
		assertTrue(moving.tracksPitch() > parked.tracksPitch());
		assertTrue(moving.traverseVol() > 0.15f, "active turret slew must drive traverse loop");

		VehicleLoopMix slipping = Sector0AudioEngine.computeLoopMix(1800.0f, 0.2f, 0.65f, 0.0f, false, false, false, false);
		assertTrue(slipping.tracksVol() > 0.45f, "neutral steer track slip must drive track clatter");
	}

	@Test
	void interiorMufflingAttenuatesExteriorLoopsAndKnockoutKeepsBlowoutFireAlive() {
		VehicleLoopMix ext = Sector0AudioEngine.computeLoopMix(2000.0f, 10.0f, 0.1f, 0.4f, false, false, false, false);
		VehicleLoopMix interior = Sector0AudioEngine.computeLoopMix(2000.0f, 10.0f, 0.1f, 0.4f, false, false, true, false);

		assertTrue(interior.idleVol() < ext.idleVol(), "interior must attenuate idle loop");
		assertTrue(interior.highVol() < ext.highVol(), "interior must attenuate high turbine loop");
		assertTrue(interior.tracksVol() < ext.tracksVol(), "interior must attenuate tracks loop");

		VehicleLoopMix knockedOutBurn = Sector0AudioEngine.computeLoopMix(2500.0f, 5.0f, 0.3f, 0.5f, false, true, false, true);
		assertEquals(0.0f, knockedOutBurn.idleVol(), 1e-5f);
		assertEquals(0.0f, knockedOutBurn.highVol(), 1e-5f);
		assertEquals(0.0f, knockedOutBurn.tracksVol(), 1e-5f);
		assertEquals(0.0f, knockedOutBurn.traverseVol(), 1e-5f);
		assertEquals(0.0f, knockedOutBurn.blowoutVol(), 1e-5f, "destroyed burning wreck without blowout must not blast blowout roar");
		assertTrue(knockedOutBurn.wreckFireVol() >= 0.65f, "wreck fire loop must crackle on knocked-out burning tank");

		VehicleLoopMix activeBlowout = Sector0AudioEngine.computeLoopMix(1200.0f, 0.0f, 0.0f, 0.0f, true, false, false, false);
		assertTrue(activeBlowout.blowoutVol() >= 0.80f, "blowout venting must play blowout roar");
		assertEquals(0.0f, activeBlowout.wreckFireVol(), 1e-5f);
	}

	@Test
	void speedOfSoundDelayMatchesAcousticPropagation() {
		assertEquals(0.0f, Sector0AudioEngine.speedOfSoundDelaySeconds(0.0), 1e-6f);
		assertEquals(0.0f, Sector0AudioEngine.speedOfSoundDelaySeconds(30.0), 1e-6f);
		assertEquals(0, Sector0AudioEngine.speedOfSoundDelayTicks(29.5));
		assertEquals(1.0f, Sector0AudioEngine.speedOfSoundDelaySeconds(343.0), 1e-5f);
		assertEquals(20, Sector0AudioEngine.speedOfSoundDelayTicks(343.0));
		assertEquals(0.0f, Sector0AudioEngine.speedOfSoundDelaySeconds(Double.NaN), 1e-6f);
	}

	@Test
	void soundSelectionCoversAll16AbramsEvents() {
		assertEquals(Sector0AudioEngine.CANNON_120MM_INT, Sector0AudioEngine.selectFireSound(120.0f, true));
		assertEquals(Sector0AudioEngine.CANNON_120MM_EXT, Sector0AudioEngine.selectFireSound(120.0f, false));
		assertEquals(Sector0AudioEngine.MG_COAX, Sector0AudioEngine.selectFireSound(7.62f, false));
		assertEquals(Sector0AudioEngine.MG_CROWS, Sector0AudioEngine.selectFireSound(12.7f, false));

		assertEquals(Sector0AudioEngine.IMPACT_PEN, Sector0AudioEngine.selectImpactSound(ImpactKind.PENETRATION));
		assertEquals(Sector0AudioEngine.IMPACT_RICOCHET, Sector0AudioEngine.selectImpactSound(ImpactKind.RICOCHET));
		assertEquals(Sector0AudioEngine.IMPACT_NONPEN, Sector0AudioEngine.selectImpactSound(ImpactKind.NON_PENETRATION));

		SoundEvent[] allEvents = {
			Sector0AudioEngine.CANNON_120MM_EXT,
			Sector0AudioEngine.CANNON_120MM_INT,
			Sector0AudioEngine.TURBINE_IDLE,
			Sector0AudioEngine.TURBINE_HIGH,
			Sector0AudioEngine.TRACKS_ROLL,
			Sector0AudioEngine.TURRET_TRAVERSE,
			Sector0AudioEngine.RELOAD_LOCK,
			Sector0AudioEngine.MG_COAX,
			Sector0AudioEngine.MG_CROWS,
			Sector0AudioEngine.IMPACT_PEN,
			Sector0AudioEngine.IMPACT_RICOCHET,
			Sector0AudioEngine.IMPACT_NONPEN,
			Sector0AudioEngine.SMOKE_LAUNCH,
			Sector0AudioEngine.BLOWOUT_FIRE,
			Sector0AudioEngine.WRECK_FIRE,
			Sector0AudioEngine.HATCH_CLANK,
			Sector0AudioEngine.LRF_PING
		};
		for (SoundEvent ev : allEvents) {
			assertNotNull(ev);
			assertEquals("sector0", ev.location().getNamespace());
			assertTrue(ev.location().getPath().startsWith("abrams."), "unexpected sound path: " + ev.location());
		}
	}

	@Test
	void throttlesRapidBulletImpactsWhileKeepingExplosionsImmediate() {
		assertEquals(75L, Sector0AudioEngine.MG_THROTTLE_MS);
		assertEquals(45L, Sector0AudioEngine.IMPACT_THROTTLE_MS);

		Sector0AudioEngine engine = new Sector0AudioEngine(new ClientWorldState());
		assertTrue(engine.tryAcquireImpactSoundSlot(ImpactKind.NON_PENETRATION, 1000L));
		assertFalse(engine.tryAcquireImpactSoundSlot(ImpactKind.NON_PENETRATION, 1020L));
		assertFalse(engine.tryAcquireImpactSoundSlot(ImpactKind.RICOCHET, 1044L));
		assertTrue(engine.tryAcquireImpactSoundSlot(ImpactKind.PENETRATION, 1045L));

		// Heavy explosive impacts bypass the rapid bullet throttle.
		assertTrue(engine.tryAcquireImpactSoundSlot(ImpactKind.TERRAIN_BLAST, 1050L));
		assertTrue(engine.tryAcquireImpactSoundSlot(ImpactKind.BLOWOUT, 1052L));
		assertTrue(engine.tryAcquireImpactSoundSlot(ImpactKind.TURRET_TOSS, 1055L));
	}

	@Test
	void smoothTraverseEnvelopeIgnoresMicroNudgesAndCoastsDownWithoutCutoff() {
		// Micro-nudges below TURRET_TRAVERSE_ENGAGE_RAD_S (0.11 rad/s) must never trigger traverse buzz.
		Sector0AudioEngine.TraverseEnvelopeState env = Sector0AudioEngine.TraverseEnvelopeState.SILENT;
		for (int i = 0; i < 10; i++) {
			env = Sector0AudioEngine.stepTraverseEnvelope(env, 0.08f, true, false, 0.05f);
			assertFalse(env.engaged(), "micro-nudge below engage threshold must stay disengaged");
			assertEquals(0.0f, env.volume(), 1e-5f, "micro-nudge must stay completely silent");
		}

		// Sustained slew ramps smoothly upward over multiple ticks (zero instantaneous spike).
		env = Sector0AudioEngine.stepTraverseEnvelope(env, 0.65f, true, false, 0.05f);
		float firstActiveVol = env.volume();
		for (int i = 0; i < 12; i++) {
			env = Sector0AudioEngine.stepTraverseEnvelope(env, 0.65f, true, false, 0.05f);
		}
		float steadyVol = env.volume();
		float steadyPitch = env.pitch();
		assertTrue(env.engaged());
		assertTrue(steadyVol > 0.20f && steadyVol < 0.50f, "expected smooth subtle interior servo volume, got " + steadyVol);
		assertTrue(firstActiveVol < steadyVol * 0.45f,
			"attack ramp must start softly instead of jumping straight to steady volume: first=" + firstActiveVol + " steady=" + steadyVol);

		// Stopping turret abruptly must coast both volume AND pitch smoothly downward (never hard-cut in 1 tick!).
		env = Sector0AudioEngine.stepTraverseEnvelope(env, 0.0f, true, false, 0.05f);
		assertTrue(env.volume() > steadyVol * 0.55f,
			"first tick after stop must still be smoothly coasting down, got " + env.volume());
		float prevVol = env.volume();
		int coastTicks = 0;
		for (int i = 0; i < 40; i++) {
			env = Sector0AudioEngine.stepTraverseEnvelope(env, 0.0f, true, false, 0.05f);
			assertTrue(env.volume() <= prevVol + 1e-5f, "coast-down must decrease monotonically");
			prevVol = env.volume();
			if (env.volume() > 0.0f) {
				coastTicks++;
			}
		}
		assertTrue(coastTicks >= 6, "coast-down fade must last multiple ticks to prevent abrupt cut-off, got " + coastTicks);
		assertEquals(0.0f, env.volume(), 1e-5f, "envelope must cleanly reach 0 after coast-down");
		assertTrue(env.pitch() < steadyPitch - 0.12f,
			"motor pitch must drop smoothly during coast-down: steady=" + steadyPitch + " end=" + env.pitch());

		// Knocked-out tank silences traverse immediately.
		Sector0AudioEngine.TraverseEnvelopeState ko = Sector0AudioEngine.stepTraverseEnvelope(
			new Sector0AudioEngine.TraverseEnvelopeState(0.45f, 1.05f, 0.6f, true),
			0.65f, true, true, 0.05f
		);
		assertEquals(0.0f, ko.volume(), 1e-5f);
		assertFalse(ko.engaged());
	}

	@Test
	void selectsDieselVsTurbineEngineLoopsAutoloaderReloadAndRepairLoop() {
		assertEquals(Sector0AudioEngine.TURBINE_IDLE, Sector0AudioEngine.selectEngineIdleSound(EngineKind.TURBINE));
		assertEquals(Sector0AudioEngine.TURBINE_HIGH, Sector0AudioEngine.selectEngineHighSound(EngineKind.TURBINE));
		assertEquals(Sector0AudioEngine.DIESEL_IDLE, Sector0AudioEngine.selectEngineIdleSound(EngineKind.DIESEL));
		assertEquals(Sector0AudioEngine.DIESEL_HIGH, Sector0AudioEngine.selectEngineHighSound(EngineKind.DIESEL));

		assertEquals(Sector0AudioEngine.RELOAD_LOCK, Sector0AudioEngine.selectReloadSound(true));
		assertEquals(Sector0AudioEngine.RELOAD_AUTOLOADER, Sector0AudioEngine.selectReloadSound(false));

		assertEquals(0.0f, Sector0AudioEngine.computeFieldRepairVolume(false, true, false), 1e-5f);
		assertTrue(Sector0AudioEngine.computeFieldRepairVolume(true, true, false) > 0.5f);
		assertTrue(Sector0AudioEngine.computeFieldRepairVolume(true, false, false) > 0.5f);
		assertEquals(0.0f, Sector0AudioEngine.computeFieldRepairVolume(true, true, true), 1e-5f);
	}

	@Test
	void mapsAllVehicleCuesAndUsaCrewVoicesAndAllAssetsExistOnDisk() {
		assertEquals(Sector0AudioEngine.BARREL_THUD, Sector0AudioEngine.selectVehicleCueSound(VehicleCueKind.BARREL_BLOCK_THUD));
		assertEquals(Sector0AudioEngine.ERA_DETONATE, Sector0AudioEngine.selectVehicleCueSound(VehicleCueKind.ERA_DETONATE));
		assertEquals(Sector0AudioEngine.TRACK_SNAP, Sector0AudioEngine.selectVehicleCueSound(VehicleCueKind.TRACK_SNAP));
		assertEquals(Sector0AudioEngine.CONCUSSION_RING, Sector0AudioEngine.selectVehicleCueSound(VehicleCueKind.CONCUSSION_NON_PEN));
		assertEquals(Sector0AudioEngine.COOKOFF_POP, Sector0AudioEngine.selectVehicleCueSound(VehicleCueKind.COOKOFF_POP));

		Path soundsRoot = Path.of("src/main/resources/assets/sector0/sounds");
		Path soundsJsonPath = Path.of("src/main/resources/assets/sector0/sounds.json");
		byte[] rawBytes;
		String soundsJson;
		try {
			rawBytes = Files.readAllBytes(soundsJsonPath);
			soundsJson = new String(rawBytes, StandardCharsets.UTF_8);
		} catch (java.io.IOException e) {
			throw new AssertionError("failed to read sounds.json", e);
		}
		assertFalse(
			rawBytes.length >= 3 && (rawBytes[0] & 0xFF) == 0xEF && (rawBytes[1] & 0xFF) == 0xBB && (rawBytes[2] & 0xFF) == 0xBF,
			"sounds.json MUST be UTF-8 without BOM"
		);
		JsonObject root = JsonParser.parseString(soundsJson).getAsJsonObject();

		// Every single entry in sounds.json must resolve to an existing .ogg file and never reference raw German or raw English crew lines.
		for (Map.Entry<String, JsonElement> entry : root.entrySet()) {
			String eventKey = entry.getKey();
			assertFalse(eventKey.startsWith("crew.de."), "raw-German crew.de.* event must not be in sounds.json: " + eventKey);
			JsonArray soundsArr = entry.getValue().getAsJsonObject().getAsJsonArray("sounds");
			assertNotNull(soundsArr, "missing sounds array for " + eventKey);
			assertTrue(soundsArr.size() > 0, "empty sounds array for " + eventKey);
			for (JsonElement elem : soundsArr) {
				String name = elem.isJsonPrimitive() ? elem.getAsString() : elem.getAsJsonObject().get("name").getAsString();
				assertTrue(name.startsWith("sector0:"), "sound must be in sector0 namespace: " + name);
				String rel = name.substring("sector0:".length());
				assertFalse(rel.startsWith("crew/de/"), "raw-German asset must not be referenced in sounds.json: " + rel);
				if (rel.startsWith("crew/usa/")) {
					assertFalse(
						rel.endsWith("_1") || rel.endsWith("_2") || rel.endsWith("_3"),
						"raw-English crew/usa variant must not be referenced in sounds.json: " + rel
					);
				}
				assertTrue(Files.exists(soundsRoot.resolve(rel + ".ogg")),
					"missing OGG file referenced by sounds.json (" + eventKey + "): " + rel + ".ogg");
			}
		}

		for (CrewVoiceKind kind : CrewVoiceKind.values()) {
			String suffix = kind.name().toLowerCase();
			boolean usaCompliantOnDisk = kind.wireTag() <= 10;
			SoundEvent usa = Sector0AudioEngine.selectCrewVoiceSound(NationId.USA, kind);
			SoundEvent ru = Sector0AudioEngine.selectCrewVoiceSound(NationId.RU, kind);
			SoundEvent de = Sector0AudioEngine.selectCrewVoiceSound(NationId.DE, kind);
			assertNotNull(usa, "missing USA crew voice SoundEvent for " + kind);
			assertNotNull(ru, "missing RU crew voice SoundEvent for " + kind);
			assertNotNull(de, "missing DE crew voice SoundEvent for " + kind);
			assertEquals("sector0", usa.location().getNamespace());
			assertEquals("sector0", ru.location().getNamespace());
			assertEquals("sector0", de.location().getNamespace());
			assertEquals("crew.ru." + suffix, ru.location().getPath());
			assertTrue(root.has(ru.location().getPath()), "missing sounds.json key: " + ru.location().getPath());
			assertTrue(root.has(usa.location().getPath()), "missing sounds.json key: " + usa.location().getPath());
			assertTrue(root.has(de.location().getPath()), "missing sounds.json key: " + de.location().getPath());
			if (usaCompliantOnDisk) {
				assertEquals("crew.usa." + suffix, usa.location().getPath());
				assertEquals("crew.usa." + suffix, de.location().getPath());
				assertNotEquals(usa.location(), ru.location());
				assertTrue(Files.exists(soundsRoot.resolve("crew/usa/" + suffix + ".ogg")),
					"missing compliant USA OGG file for " + suffix);
			} else {
				// 11..17 crew/usa/*_1..3 are raw English -> must route cleanly to compliant Russian crew.ru.*
				assertEquals("crew.ru." + suffix, usa.location().getPath());
				assertEquals("crew.ru." + suffix, de.location().getPath());
				assertFalse(root.has("crew.usa." + suffix),
					"raw-English crew.usa." + suffix + " must NOT be registered in sounds.json");
			}
			assertFalse(de.location().getPath().startsWith("crew.de."),
				"DE must not route to raw-German crew.de.* assets");
			for (int variant = 1; variant <= 3; variant++) {
				assertTrue(Files.exists(soundsRoot.resolve("crew/ru/" + suffix + "_" + variant + ".ogg")),
					"missing RU OGG file for " + suffix + "_" + variant);
			}
		}

		// Verify all 16 new artillery/MLRS/wheeled/UI SoundEvents exist in sounds.json and on disk.
		SoundEvent[] phase5Events = {
			Sector0AudioEngine.HOWITZER_155_EXT,
			Sector0AudioEngine.HOWITZER_155_INT,
			Sector0AudioEngine.SHELL_WHISTLE,
			Sector0AudioEngine.IMPACT_HEAVY,
			Sector0AudioEngine.SMOKE_BURST,
			Sector0AudioEngine.CASING_152_CLANG,
			Sector0AudioEngine.SPADE_HYDRAULICS,
			Sector0AudioEngine.GRAD_LAUNCH,
			Sector0AudioEngine.HIMARS_LAUNCH,
			Sector0AudioEngine.ROCKET_FLYBY,
			Sector0AudioEngine.IMPACT_GRAD,
			Sector0AudioEngine.CRANE_RELOAD,
			Sector0AudioEngine.TIRES_ROLL,
			Sector0AudioEngine.TIRE_BLOWOUT,
			Sector0AudioEngine.SPOT_HIT,
			Sector0AudioEngine.SPOT_MISS,
			Sector0AudioEngine.UI_UAV_LAUNCH_BEEP
		};
		for (SoundEvent ev : phase5Events) {
			assertNotNull(ev);
			assertEquals("sector0", ev.location().getNamespace());
			assertTrue(root.has(ev.location().getPath()),
				"missing Phase 5 SFX key in sounds.json: " + ev.location().getPath());
		}

		String[] newSfxFiles = {
			"abrams/barrel_thud.ogg",
			"abrams/track_snap.ogg",
			"abrams/field_repair.ogg",
			"abrams/concussion_ring.ogg",
			"abrams/cookoff_pop.ogg",
			"abrams/era_detonate.ogg",
			"abrams/reload_autoloader.ogg",
			"diesel/diesel_idle.ogg",
			"diesel/diesel_high.ogg"
		};
		for (String rel : newSfxFiles) {
			assertTrue(Files.exists(soundsRoot.resolve(rel)), "missing OGG file: " + rel);
		}
	}

	@Test
	void routesArtilleryMlrsWheeledImpactsTransitionsAndSpotFeedbackAudio() {
		// Weapon fire routing: MLRS rockets, artillery howitzers, and existing MBT cannons.
		assertEquals(Sector0AudioEngine.GRAD_LAUNCH,
			Sector0AudioEngine.selectFireSound(122.0f, WeaponRole.MLRS_LAUNCHER, true, false));
		assertEquals(Sector0AudioEngine.HIMARS_LAUNCH,
			Sector0AudioEngine.selectFireSound(227.0f, WeaponRole.MLRS_LAUNCHER, true, true));
		assertEquals(Sector0AudioEngine.HOWITZER_155_INT,
			Sector0AudioEngine.selectFireSound(155.0f, WeaponRole.ARTILLERY_HOWITZER, false, true));
		assertEquals(Sector0AudioEngine.HOWITZER_155_EXT,
			Sector0AudioEngine.selectFireSound(152.0f, WeaponRole.ARTILLERY_HOWITZER, false, false));
		assertEquals(Sector0AudioEngine.CANNON_120MM_INT,
			Sector0AudioEngine.selectFireSound(120.0f, WeaponRole.MAIN_CANNON, false, true));
		assertEquals(Sector0AudioEngine.CANNON_120MM_EXT,
			Sector0AudioEngine.selectFireSound(125.0f, WeaponRole.MAIN_CANNON, false, false));

		// Impact & smoke routing.
		assertEquals(Sector0AudioEngine.IMPACT_GRAD,
			Sector0AudioEngine.selectImpactSound(ImpactKind.TERRAIN_BLAST, 122.0f, true, 8.5f));
		assertEquals(Sector0AudioEngine.IMPACT_HEAVY,
			Sector0AudioEngine.selectImpactSound(ImpactKind.TERRAIN_BLAST, 227.0f, true, 11.5f));
		assertEquals(Sector0AudioEngine.IMPACT_HEAVY,
			Sector0AudioEngine.selectImpactSound(ImpactKind.TERRAIN_BLAST, 155.0f, false, 10.5f));
		assertEquals(Sector0AudioEngine.IMPACT_PEN,
			Sector0AudioEngine.selectImpactSound(ImpactKind.TERRAIN_BLAST, 152.0f, false, 2.4f));
		assertEquals(Sector0AudioEngine.SMOKE_BURST, Sector0AudioEngine.selectSmokeSound(15.0f, true));
		assertEquals(Sector0AudioEngine.SMOKE_LAUNCH, Sector0AudioEngine.selectSmokeSound(6.5f, true));
		assertEquals(null, Sector0AudioEngine.selectSmokeSound(3.4f, false));

		// Wheeled vs tracked rolling loop.
		assertEquals(Sector0AudioEngine.TIRES_ROLL, Sector0AudioEngine.selectRollingLoopSound(ChassisKind.WHEELED));
		assertEquals(Sector0AudioEngine.TRACKS_ROLL, Sector0AudioEngine.selectRollingLoopSound(ChassisKind.TRACKED));

		// Deploy/undeploy hydraulics & MLRS crane reload rising edges.
		assertEquals(Sector0AudioEngine.SPADE_HYDRAULICS,
			Sector0AudioEngine.selectExtFlagTransitionSound(0, Sector0Flags.EXT_FLAG_DEPLOYING));
		assertEquals(Sector0AudioEngine.SPADE_HYDRAULICS,
			Sector0AudioEngine.selectExtFlagTransitionSound(Sector0Flags.EXT_FLAG_DEPLOYED, Sector0Flags.EXT_FLAG_UNDEPLOYING));
		assertEquals(null,
			Sector0AudioEngine.selectExtFlagTransitionSound(Sector0Flags.EXT_FLAG_DEPLOYING, Sector0Flags.EXT_FLAG_DEPLOYING));
		assertEquals(Sector0AudioEngine.CRANE_RELOAD,
			Sector0AudioEngine.selectExtFlagTransitionSound(0, Sector0Flags.EXT_FLAG_POD_RELOADING));

		// Spot feedback UI pings.
		assertEquals(Sector0AudioEngine.SPOT_HIT, Sector0AudioEngine.selectSpotFeedbackSound(true));
		assertEquals(Sector0AudioEngine.SPOT_MISS, Sector0AudioEngine.selectSpotFeedbackSound(false));

		// Incoming burning rocket flyby, descending artillery whistle, and 152mm brass casing clang.
		assertEquals(Sector0AudioEngine.ROCKET_FLYBY,
			Sector0AudioEngine.selectIncomingProjectileSound(true, 122.0f, 30.0f, 40.0));
		assertEquals(Sector0AudioEngine.SHELL_WHISTLE,
			Sector0AudioEngine.selectIncomingProjectileSound(false, 155.0f, -45.0f, 60.0));
		assertEquals(null,
			Sector0AudioEngine.selectIncomingProjectileSound(false, 155.0f, -12.0f, 60.0));
		assertEquals(null,
			Sector0AudioEngine.selectIncomingProjectileSound(false, 120.0f, -45.0f, 60.0));
		assertEquals(Sector0AudioEngine.CASING_152_CLANG, Sector0AudioEngine.selectCasingBounceSound(152.0f));
		assertEquals(null, Sector0AudioEngine.selectCasingBounceSound(120.0f));

		// Armor absorption & helmet/steel ricochet sound routing.
		assertEquals(Sector0AudioEngine.GEAR_RICOCHET_HELMET, Sector0AudioEngine.selectArmorImpactPrimarySound(0, 2, 0));
		assertEquals(Sector0AudioEngine.WEAPON_RICOCHET_METAL, Sector0AudioEngine.selectArmorImpactPrimarySound(1, 2, 3));
		assertEquals(Sector0AudioEngine.PLAYER_HELMET_BUMP, Sector0AudioEngine.selectArmorImpactPrimarySound(0, 0, 1));
		assertEquals(Sector0AudioEngine.WEAPON_IMPACT_METAL, Sector0AudioEngine.selectArmorImpactPrimarySound(1, 0, 3));
		assertEquals(Sector0AudioEngine.WEAPON_IMPACT_STONE, Sector0AudioEngine.selectArmorImpactPrimarySound(1, 0, 2));
		assertEquals(Sector0AudioEngine.PLAYER_HELMET_BUMP, Sector0AudioEngine.selectArmorImpactPrimarySound(1, 0, 0));
	}

	@Test
	void crewVoiceCooldownPreventsSpamAndAllowsHigherPriorityPreemption() {
		Sector0AudioEngine engine = new Sector0AudioEngine(new ClientWorldState());

		// Low-priority LOADED plays immediately.
		assertTrue(engine.tryAcquireCrewVoiceSlot(CrewVoiceKind.LOADED, 10_000L));
		// Another low-priority call within 1.8 s is blocked.
		assertFalse(engine.tryAcquireCrewVoiceSlot(CrewVoiceKind.RANGE_MEASURED, 10_500L));
		// Medium-priority PENETRATION preempts low-priority LOADED within cooldown.
		assertTrue(engine.tryAcquireCrewVoiceSlot(CrewVoiceKind.PENETRATION, 10_600L));
		// Equal-priority RICOCHET within cooldown is blocked.
		assertFalse(engine.tryAcquireCrewVoiceSlot(CrewVoiceKind.RICOCHET, 11_000L));
		// High-priority FIRE_ALERT preempts medium-priority within cooldown.
		assertTrue(engine.tryAcquireCrewVoiceSlot(CrewVoiceKind.FIRE_ALERT, 11_100L));
		// Another high-priority call within 1.8 s of FIRE_ALERT is blocked (equal priority).
		assertFalse(engine.tryAcquireCrewVoiceSlot(CrewVoiceKind.TARGET_DESTROYED, 12_000L));
		// After >= 1800 ms, low-priority call is allowed again.
		assertTrue(engine.tryAcquireCrewVoiceSlot(CrewVoiceKind.LOADED, 12_900L));
	}

	@Test
	void cannonCaliberPitchDifferentiates100mm120mmAnd125mmCleanly() {
		float p100 = Sector0AudioEngine.cannonCaliberPitchFactor(100.0f);
		float p120 = Sector0AudioEngine.cannonCaliberPitchFactor(120.0f);
		float p125 = Sector0AudioEngine.cannonCaliberPitchFactor(125.0f);
		float p155 = Sector0AudioEngine.cannonCaliberPitchFactor(155.0f);

		assertEquals(1.0f, p120, 1e-5f, "120mm baseline must keep 1.0x pitch");
		assertTrue(p100 > p120, "100mm cannon must sound crisper (higher pitch) than 120mm: " + p100);
		assertTrue(p125 < p120, "125mm cannon must sound deeper (lower pitch) than 120mm: " + p125);
		assertTrue(p100 <= 1.12f && p155 >= 0.90f, "pitch factor must clamp inside [0.90, 1.12]");
		assertEquals(1.0f, Sector0AudioEngine.cannonCaliberPitchFactor(Float.NaN), 1e-5f);
	}

	@Test
	void fallbackImpactSoundAvoidsFalseHeavyOnZeroTntLargeCaliberAndUnthrottlesExplosiveArmorHits() {
		// 0-TNT 155mm smoke / APHE without tracked spawn metadata must NOT false-trigger IMPACT_HEAVY.
		assertEquals(Sector0AudioEngine.IMPACT_PEN,
			Sector0AudioEngine.selectFallbackImpactSound(ImpactKind.TERRAIN_BLAST, 155.0f, 0.0f));
		assertEquals(Sector0AudioEngine.IMPACT_PEN,
			Sector0AudioEngine.selectFallbackImpactSound(ImpactKind.PENETRATION, 152.0f, 0.0f));
		assertEquals(Sector0AudioEngine.IMPACT_NONPEN,
			Sector0AudioEngine.selectFallbackImpactSound(ImpactKind.NON_PENETRATION, 155.0f, 0.0f));

		// Heavy HE (>= 8 kg TNT) triggers IMPACT_HEAVY; 122mm Grad (6.4 kg, in [5, 8) kg) routes to IMPACT_GRAD.
		assertEquals(Sector0AudioEngine.IMPACT_HEAVY,
			Sector0AudioEngine.selectFallbackImpactSound(ImpactKind.TERRAIN_BLAST, 155.0f, 11.3f));
		assertEquals(Sector0AudioEngine.IMPACT_HEAVY,
			Sector0AudioEngine.selectFallbackImpactSound(ImpactKind.NON_PENETRATION, 155.0f, 11.3f));
		assertEquals(Sector0AudioEngine.IMPACT_GRAD,
			Sector0AudioEngine.selectFallbackImpactSound(ImpactKind.TERRAIN_BLAST, 122.0f, 6.4f));
		assertEquals(Sector0AudioEngine.IMPACT_GRAD,
			Sector0AudioEngine.selectFallbackImpactSound(ImpactKind.NON_PENETRATION, 122.0f, 6.4f));
		assertEquals(Sector0AudioEngine.IMPACT_PEN,
			Sector0AudioEngine.selectFallbackImpactSound(ImpactKind.NON_PENETRATION, 120.0f, 3.4f));

		// Explosive non-penetration on armor bypasses the 45 ms bullet throttle.
		Sector0AudioEngine engine = new Sector0AudioEngine(new ClientWorldState());
		assertTrue(engine.tryAcquireImpactSoundSlot(ImpactKind.NON_PENETRATION, 0.0f, 2000L));
		assertFalse(engine.tryAcquireImpactSoundSlot(ImpactKind.NON_PENETRATION, 0.0f, 2010L));
		assertTrue(engine.tryAcquireImpactSoundSlot(ImpactKind.NON_PENETRATION, 11.3f, 2010L));
	}
}
