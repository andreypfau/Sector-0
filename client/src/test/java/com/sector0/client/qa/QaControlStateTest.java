package com.sector0.client.qa;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonParser;
import com.sector0.client.qa.QaControlState.Command;
import com.sector0.client.qa.QaControlState.HeldMovement;
import com.sector0.client.qa.QaControlState.ScreenPulse;
import com.sector0.client.qa.QaControlState.VehicleFrame;
import com.sector0.client.qa.QaTelemetryCollector.HudOverlap;
import com.sector0.client.qa.QaTelemetryCollector.HudRect;
import com.sector0.client.qa.QaTelemetryCollector.PerfSnapshot;
import java.util.List;
import java.util.concurrent.CompletableFuture;
import org.junit.jupiter.api.Test;

class QaControlStateTest {
	@Test
	void continuousHoldsRespectTtlAndDefaultMaxClamp() {
		QaControlState state = new QaControlState();
		assertFalse(state.isActive());

		// Default holdMs = 1000ms
		state.apply(Command.builder().throttle(1.0f).steer(-0.8f).firePrimary(true).build(), 1000L);
		assertTrue(state.isActive());
		assertEquals(2000L, state.holdExpiresAtMs());

		VehicleFrame f1 = state.sampleVehicleTick(1500L);
		assertTrue(f1.forward());
		assertFalse(f1.backward());
		assertTrue(f1.left());
		assertFalse(f1.right());
		assertTrue(f1.firePrimary());

		// Auto-releases once TTL expires
		VehicleFrame f2 = state.sampleVehicleTick(2000L);
		assertFalse(f2.forward());
		assertFalse(f2.left());
		assertFalse(f2.firePrimary());
		assertFalse(state.isActive());

		// Max holdMs clamped to 10_000ms
		state.apply(Command.builder().holdMs(99_999L).brake(true).build(), 5000L);
		assertEquals(5000L + QaControlState.MAX_HOLD_MS, state.holdExpiresAtMs());
		assertTrue(state.sampleVehicleTick(14_999L).brake());
		assertFalse(state.sampleVehicleTick(15_000L).brake());
	}

	@Test
	void pulseOnlyCommandsDoNotCancelActiveHoldsAndConsumeOnce() {
		QaControlState state = new QaControlState();
		state.apply(Command.builder().forward(true).sprint(true).holdMs(3000L).build(), 100L);

		// Pulse-only command while driving keeps forward+sprint alive
		state.apply(
			Command.builder()
				.lrfPing(true)
				.opticsToggle(true)
				.ammoSlot(2)
				.togglePerspective(true)
				.openPauseScreen(true)
				.build(),
			500L
		);

		// Movement hold read must not consume screen or vehicle pulses
		HeldMovement mv = state.sampleMovementHolds(600L);
		assertTrue(mv.active());
		assertTrue(mv.forward());
		assertTrue(mv.sprint());

		ScreenPulse sp1 = state.consumeScreenPulses(600L);
		assertTrue(sp1.togglePerspective());
		assertTrue(sp1.openPauseScreen());
		assertFalse(sp1.closeScreen());
		assertEquals(ScreenPulse.NONE, state.consumeScreenPulses(650L));

		VehicleFrame vf1 = state.sampleVehicleTick(700L);
		assertTrue(vf1.forward());
		assertTrue(vf1.lrfPing());
		assertTrue(vf1.opticsToggle());
		assertEquals(2, vf1.ammoSlot());

		// Next tick: pulses consumed, continuous hold still active
		VehicleFrame vf2 = state.sampleVehicleTick(750L);
		assertTrue(vf2.forward());
		assertFalse(vf2.lrfPing());
		assertFalse(vf2.opticsToggle());
		assertEquals(-1, vf2.ammoSlot());
	}

	@Test
	void clearImmediatelyResetsHoldsAndPulses() {
		QaControlState state = new QaControlState();
		state.apply(
			Command.builder().forward(true).fireSecondary(true).enterExit(true).openPauseScreen(true).holdMs(5000L).build(),
			1000L
		);
		assertTrue(state.isActive());

		state.apply(Command.builder().clear(true).build(), 1100L);
		assertFalse(state.isActive());
		assertEquals(ScreenPulse.NONE, state.consumeScreenPulses(1150L));
		assertEquals(VehicleFrame.EMPTY, state.sampleVehicleTick(1150L));
		assertEquals(HeldMovement.INACTIVE, state.sampleMovementHolds(1150L));
	}

	@Test
	void jsonParsingAndLookAngleMathMatchMinecraftConvention() {
		var json = JsonParser.parseString(
			"{\"holdMs\":2500,\"throttle\":-0.5,\"steer\":0.6,\"brake\":true,\"enterExit\":true,\"useItem\":true,\"cabDoors\":true,\"ewToggle\":true,\"pttHeld\":true,\"ammoSlot\":1,\"closeScreen\":true}"
		).getAsJsonObject();
		Command cmd = QaBridgeServer.parseControlCommand(json);
		QaControlState state = new QaControlState();
		state.apply(cmd, 0L);

		VehicleFrame vf = state.sampleVehicleTick(100L);
		assertTrue(vf.backward());
		assertFalse(vf.forward());
		assertTrue(vf.right());
		assertTrue(vf.brake());
		assertTrue(vf.enterExit());
		assertTrue(vf.useItem());
		assertTrue(vf.cabDoors());
		assertTrue(vf.ewToggle());
		assertTrue(vf.pttHeld());
		assertEquals(1, vf.ammoSlot());
		assertTrue(state.consumeScreenPulses(100L).closeScreen());
		assertFalse(state.sampleVehicleTick(150L).useItem());

		// +Z -> yaw 0, -X -> yaw 90, +X -> yaw -90, +Y -> pitch -45, -Y -> pitch +45
		assertEquals(0.0f, QaBridgeServer.computeLookAngles(0, 0, 10)[0], 0.01f);
		assertEquals(90.0f, QaBridgeServer.computeLookAngles(-10, 0, 0)[0], 0.01f);
		assertEquals(-90.0f, QaBridgeServer.computeLookAngles(10, 0, 0)[0], 0.01f);
		assertEquals(-45.0f, QaBridgeServer.computeLookAngles(0, 10, 10)[1], 0.01f);
		assertEquals(45.0f, QaBridgeServer.computeLookAngles(0, -10, 10)[1], 0.01f);
	}

	@Test
	void telemetryCollectsPerfHudOverlapsChatAndWaiters() {
		QaTelemetryCollector collector = new QaTelemetryCollector();
		for (int i = 0; i < 95; i++) {
			collector.recordFrameDurationMs(16.0);
		}
		for (int i = 0; i < 4; i++) {
			collector.recordFrameDurationMs(40.0);
		}
		collector.recordFrameDurationMs(60.0);

		PerfSnapshot perf = collector.snapshotPerf(60);
		assertEquals(100L, perf.frameCount());
		assertEquals(5L, perf.stutters33ms());
		assertEquals(1L, perf.stutters50ms());
		assertEquals(60.0, perf.maxFrameMs(), 0.01);
		assertTrue(perf.p95FrameMs() <= perf.p99FrameMs());
		assertTrue(perf.p99FrameMs() <= perf.maxFrameMs());

		List<HudOverlap> overlaps = QaTelemetryCollector.findOverlaps(List.of(
			new HudRect("a", 0, 0, 100, 50),
			new HudRect("b", 100, 0, 50, 50),   // edge-touching only: not an overlap
			new HudRect("c", 90, 40, 30, 20)    // overlaps a (10x10=100) and b (20x10=200)
		));
		assertEquals(2, overlaps.size());
		assertEquals(new HudOverlap("a", "c", 100), overlaps.get(0));
		assertEquals(new HudOverlap("b", "c", 200), overlaps.get(1));

		CompletableFuture<Long> tickWait = collector.waitForTicks(3);
		assertFalse(tickWait.isDone());
		collector.onClientTick();
		collector.onClientTick();
		assertFalse(tickWait.isDone());
		collector.onClientTick();
		assertTrue(tickWait.isDone());
		assertEquals(3L, tickWait.join());
	}
}
