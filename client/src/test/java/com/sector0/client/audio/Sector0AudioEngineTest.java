package com.sector0.client.audio;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.audio.Sector0AudioEngine.VehicleLoopMix;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.state.ClientWorldState;
import net.minecraft.sounds.SoundEvent;
import org.junit.jupiter.api.Test;

final class Sector0AudioEngineTest {

	@Test
	void turbineLoopsCrossfadeFromIdleToHighAcross750To3000Rpm() {
		VehicleLoopMix idle = Sector0AudioEngine.computeLoopMix(750.0f, 0.0f, 0.0f, 0.0f, false, false, false);
		VehicleLoopMix mid = Sector0AudioEngine.computeLoopMix(1875.0f, 6.0f, 0.0f, 0.0f, false, false, false);
		VehicleLoopMix high = Sector0AudioEngine.computeLoopMix(3000.0f, 16.0f, 0.0f, 0.0f, false, false, false);

		assertTrue(idle.idleVol() > 0.75f, "expected strong idle rumble at 750 RPM");
		assertEquals(0.0f, idle.highVol(), 1e-5f, "high turbine whine should be silent at 750 RPM");

		assertTrue(mid.idleVol() > 0.25f && mid.highVol() > 0.25f, "expected crossfade at mid RPM");
		assertTrue(high.highVol() > high.idleVol(), "high turbine should dominate at 3000 RPM");
		assertTrue(high.highPitch() > idle.highPitch(), "turbine pitch should rise with RPM");
		assertTrue(high.idlePitch() > idle.idlePitch());
	}

	@Test
	void tracksAndTurretTraverseScaleAboveActivationThresholds() {
		VehicleLoopMix parked = Sector0AudioEngine.computeLoopMix(800.0f, 0.0f, 0.0f, 0.02f, false, false, false);
		assertEquals(0.0f, parked.tracksVol(), 1e-5f);
		assertEquals(0.0f, parked.traverseVol(), 1e-5f, "micro-jitter below threshold must stay silent");

		VehicleLoopMix moving = Sector0AudioEngine.computeLoopMix(2200.0f, 12.0f, 0.05f, 0.55f, false, false, false);
		assertTrue(moving.tracksVol() > 0.70f, "moving tank must have loud track clatter");
		assertTrue(moving.tracksPitch() > parked.tracksPitch());
		assertTrue(moving.traverseVol() > 0.30f, "active turret slew must drive traverse loop");

		VehicleLoopMix slipping = Sector0AudioEngine.computeLoopMix(1800.0f, 0.2f, 0.65f, 0.0f, false, false, false);
		assertTrue(slipping.tracksVol() > 0.45f, "neutral steer track slip must drive track clatter");
	}

	@Test
	void interiorMufflingAttenuatesExteriorLoopsAndKnockoutKeepsBlowoutFireAlive() {
		VehicleLoopMix ext = Sector0AudioEngine.computeLoopMix(2000.0f, 10.0f, 0.1f, 0.4f, false, false, false);
		VehicleLoopMix interior = Sector0AudioEngine.computeLoopMix(2000.0f, 10.0f, 0.1f, 0.4f, false, true, false);

		assertTrue(interior.idleVol() < ext.idleVol(), "interior must attenuate idle loop");
		assertTrue(interior.highVol() < ext.highVol(), "interior must attenuate high turbine loop");
		assertTrue(interior.tracksVol() < ext.tracksVol(), "interior must attenuate tracks loop");

		VehicleLoopMix knockedOutBurn = Sector0AudioEngine.computeLoopMix(2500.0f, 5.0f, 0.3f, 0.5f, true, false, true);
		assertEquals(0.0f, knockedOutBurn.idleVol(), 1e-5f);
		assertEquals(0.0f, knockedOutBurn.highVol(), 1e-5f);
		assertEquals(0.0f, knockedOutBurn.tracksVol(), 1e-5f);
		assertEquals(0.0f, knockedOutBurn.traverseVol(), 1e-5f);
		assertTrue(knockedOutBurn.blowoutVol() >= 0.9f, "blowout fire must continue roaring on knocked-out wreck");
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
}
