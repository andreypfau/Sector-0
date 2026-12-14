package com.sector0.client.protocol;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.protocol.Sector0Messages.BlastWaveEvent;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.FiberFilamentSync;
import com.sector0.client.protocol.Sector0Messages.FpvControlInput;
import com.sector0.client.protocol.Sector0Messages.FpvLinkTelemetry;
import com.sector0.client.protocol.Sector0Messages.FuelFirePatchEntry;
import com.sector0.client.protocol.Sector0Messages.FuelFirePatchSync;
import com.sector0.client.protocol.Sector0Messages.GrenadeEvent;
import com.sector0.client.protocol.Sector0Messages.PeerUavVisualEntry;
import com.sector0.client.protocol.Sector0Messages.PeerUavVisualSync;
import com.sector0.client.protocol.Sector0Messages.ServerMessage;
import com.sector0.client.protocol.Sector0Messages.ThrowGrenade;
import com.sector0.client.protocol.Sector0Messages.UavCameraSwitch;
import com.sector0.client.protocol.Sector0Messages.UavCommand;
import com.sector0.client.protocol.Sector0Messages.UavDespawn;
import com.sector0.client.protocol.Sector0Messages.UavDropProjectile;
import com.sector0.client.protocol.Sector0Messages.UavEquipmentAction;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.UavGimbalControl;
import com.sector0.client.protocol.Sector0Messages.UavLaunchOrder;
import com.sector0.client.protocol.Sector0Messages.UavLauncherInteract;
import com.sector0.client.protocol.Sector0Messages.UavLauncherState;
import com.sector0.client.protocol.Sector0Messages.UavPayloadDrop;
import com.sector0.client.protocol.Sector0Messages.UavSpawn;
import com.sector0.client.protocol.Sector0Messages.UavStateBatch;
import com.sector0.client.protocol.Sector0Messages.UavStateEntry;
import com.sector0.client.protocol.Sector0Messages.UavWaypointEntry;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HexFormat;
import java.util.List;
import java.util.Optional;
import org.junit.jupiter.api.Test;

class UavProtocolRoundtripTest {
	@Test
	void privateBenchRoundtrip() throws Exception {
		var snapshot = new com.sector0.client.protocol.Sector0Messages.BenchSnapshot("mavic_3t", true, "");
		byte[] wire = Sector0Codec.encodeServer(snapshot);
		assertEquals(0x27, wire[2]);
		assertEquals(snapshot, Sector0Codec.decodeServer(wire));
		for (int action : new int[]{7, 8}) {
			var request = new UavEquipmentAction(action, 0, new double[3], new float[]{0, 0, -1}, "mavic_3t", true, "", false);
			assertEquals(request, Sector0Codec.decodeClient(Sector0Codec.encodeClient(request)));
		}
	}


	@Test
	void constantsAndFlagsMatchContract() throws Exception {
		assertEquals(8, Sector0Limits.MAX_UAV_WAYPOINTS);
		assertEquals(16, Sector0Limits.MAX_UAV_STATES);
		assertEquals(96, Sector0Limits.MAX_FIBER_NODES);
		assertEquals(24, Sector0Limits.MAX_FUEL_FIRE_PATCHES);
		assertEquals(32, Sector0Limits.MAX_PEER_UAV_VISUALS);

		assertEquals(1 << 0, Sector0Flags.UAV_FLAG_RATO_ATTACHED);
		assertEquals(1 << 1, Sector0Flags.UAV_FLAG_ENGINE_DAMAGED);
		assertEquals(1 << 2, Sector0Flags.UAV_FLAG_WING_LEFT_DESTROYED);
		assertEquals(1 << 3, Sector0Flags.UAV_FLAG_WING_RIGHT_DESTROYED);
		assertEquals(1 << 4, Sector0Flags.UAV_FLAG_ON_FIRE);
		assertEquals(1 << 5, Sector0Flags.UAV_FLAG_FUEL_LEAK);
		assertEquals(1 << 6, Sector0Flags.UAV_FLAG_WARHEAD_ARMED);
		assertEquals(1 << 7, Sector0Flags.UAV_FLAG_FIBER_OPTIC);
		assertEquals(1 << 8, Sector0Flags.UAV_FLAG_OPTICAL_LOCK);
		assertEquals(1 << 9, Sector0Flags.UAV_FLAG_PAYLOAD_ATTACHED);
		assertEquals(1 << 10, Sector0Flags.UAV_FLAG_FLIR_FEED);
		assertEquals(1 << 11, Sector0Flags.UAV_FLAG_EW_DEGRADED);
		assertEquals(1 << 12, Sector0Flags.UAV_FLAG_EW_LOST_LINK);
		assertEquals(1 << 13, Sector0Flags.UAV_FLAG_OPERATOR_LIVE);
		assertEquals(1 << 14, Sector0Flags.UAV_FLAG_ACRO_MODE);

		assertEquals(3, BlastWaveEvent.SOURCE_RATO_LAUNCH);
		assertEquals(4, BlastWaveEvent.SOURCE_SHAHED_DETONATION);
		assertEquals(5, BlastWaveEvent.SOURCE_GRENADE_BLAST);

		assertEquals(UavFlightPhase.RATO_BOOST, UavFlightPhase.fromWire(0));
		assertEquals(UavFlightPhase.HAND_LAUNCH_CLIMB, UavFlightPhase.fromWire(10));
		assertEquals(UavFlightPhase.GROUNDED_IDLE, UavFlightPhase.fromWire(11));
		assertThrows(Sector0ProtocolException.class, () -> UavFlightPhase.fromWire(12));
		assertEquals(11, Sector0Flags.UAV_PHASE_GROUNDED_IDLE);
		assertEquals(6, Sector0Flags.UAV_ACTION_PLACE_QUAD_GROUND);
		assertEquals(3, Sector0Flags.UAV_CMD_RTH);
		assertEquals(0x04, Sector0Flags.FPV_FLAG_MOTORS_ARMED);
	}

	@Test
	void roundtripsUavStateBatchWithServerTickAndGroundedIdle() throws Exception {
		UavStateBatch batch = new UavStateBatch(
			4242,
			List.of(new UavStateEntry(
				7,
				new double[] {12.0, 64.08, -18.5},
				new float[] {0.0f, 0.0f, 0.0f},
				0.75f,
				0.0f,
				0.0f,
				0.0f,
				0.0f,
				0.75f,
				-0.4f,
				0.0f,
				UavFlightPhase.GROUNDED_IDLE,
				Sector0Flags.UAV_FLAG_FIBER_OPTIC,
				105.0f,
				0
			))
		);
		byte[] encoded = Sector0Codec.encodeServer(batch);
		assertEquals(batch, Sector0Codec.decodeServer(encoded));

		UavCommand rth = new UavCommand(7, Sector0Flags.UAV_CMD_RTH, Optional.empty());
		assertEquals(rth, Sector0Codec.decodeClient(Sector0Codec.encodeClient(rth)));

		UavEquipmentAction place = new UavEquipmentAction(
			Sector0Flags.UAV_ACTION_PLACE_QUAD_GROUND,
			0,
			new double[] {1.0, 65.62, -2.0},
			new float[] {0.0f, -0.5f, -0.866f},
			"fpv_quad_10",
			true,
			"pg7vl_warhead",
			false
		);
		assertEquals(place, Sector0Codec.decodeClient(Sector0Codec.encodeClient(place)));
	}

	@Test
	void roundtripsEveryUavClientAndServerMessage() throws Exception {
		List<ClientMessage> clientCases = List.of(
			new UavLauncherInteract(11, 1, -0.75f),
			new UavLaunchOrder(
				11,
				"shahed_136",
				1,
				90.0f,
				48.0f,
				120.0f,
				List.of(
					new UavWaypointEntry(150.0, -240.0, 60.0f),
					new UavWaypointEntry(420.0, -510.0, 140.0f)
				),
				new double[] {600.0, 64.0, -800.0}
			),
			new UavCommand(42, 1, Optional.of(new double[] {615.5, 65.0, -790.25})),
			new UavCommand(42, 0, Optional.empty()),
			new ThrowGrenade(
				"m67_frag_grenade",
				2,
				new double[] {12.5, 65.62, -18.25},
				new float[] {0.0f, 0.25f, -0.968f}
			),
			new UavEquipmentAction(
				5,
				0,
				new double[] {10.0, 65.62, -14.0},
				new float[] {0.0f, 0.0f, -1.0f},
				"fpv_quad_10",
				true,
				"pg7vl_warhead",
				true
			),
			new UavEquipmentAction(
				0,
				0,
				new double[] {10.0, 65.62, -14.0},
				new float[] {0.25f, 0.125f, -0.96f},
				"",
				false,
				"",
				false
			),
			new FpvControlInput(77, 512, 1, 0.85f, -0.45f, 0.35f, -0.15f, 25.0f, Sector0Flags.FPV_INPUT_FLAG_DETONATE_MANUAL),
			new UavGimbalControl(55, 1.5f, -0.75f, 3, 2, 5),
			new UavPayloadDrop(88, 1),
			new UavCameraSwitch(0, 55)
		);

		for (ClientMessage msg : clientCases) {
			byte[] bytes = Sector0Codec.encodeClient(msg);
			assertTrue(bytes.length <= Sector0Limits.MAX_SERVERBOUND_FRAME);
			assertEquals(msg, Sector0Codec.decodeClient(bytes));
			for (int len = 0; len < bytes.length; len++) {
				byte[] prefix = Arrays.copyOf(bytes, len);
				assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(prefix));
			}
			byte[] trailing = Arrays.copyOf(bytes, bytes.length + 1);
			trailing[bytes.length] = (byte) 0xAA;
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(trailing));
		}

		List<ServerMessage> serverCases = List.of(
			new UavLauncherState(11, 1, "shahed_launcher_rail", new double[] {-14.0, -60.0, 6.0}, 0.5f, 2, 0.65f, 3),
			new UavSpawn(
				77,
				0,
				101,
				1,
				"fpv_quad_10",
				"pg7vl_warhead",
				Sector0Flags.UAV_FLAG_FIBER_OPTIC | Sector0Flags.UAV_FLAG_PAYLOAD_ATTACHED,
				new double[] {10.5, 65.0, -20.25},
				new float[] {0.0f, 2.5f, -12.0f},
				0.1f,
				-0.15f,
				0.0f,
				0,
				0.0f,
				List.of(new UavWaypointEntry(200.0, -300.0, 165.0f)),
				new double[] {400.0, 64.0, -600.0}
			),
			new UavStateBatch(4242, List.of(new UavStateEntry(
				42,
				new double[] {100.5, 64.0, -250.25},
				new float[] {8.5f, 0.0f, -12.25f},
				0.5f,
				-0.25f,
				0.125f,
				0.25f,
				-0.25f,
				1.25f,
				-0.5f,
				3600.0f,
				UavFlightPhase.CRUISE,
				Sector0Flags.UAV_FLAG_FIBER_OPTIC | Sector0Flags.UAV_FLAG_OPERATOR_LIVE,
				120.0f,
				3
			))),
			new UavStateBatch(0, List.of()),
			new UavDespawn(42, 1, new double[] {600.0, 110.0, -800.0}, new float[] {0.0f, 1.0f, 0.0f}, Optional.of(7), true),
			new BlastWaveEvent(
				new double[] {10.0, 64.0, -20.0},
				0.08f,
				new float[] {0.0f, 1.0f, 0.0f},
				0.0f,
				BlastWaveEvent.SOURCE_GRENADE_BLAST,
				60.0f,
				400
			),
			new GrenadeEvent(
				301,
				101,
				"f1_frag_grenade",
				3,
				new double[] {24.5, 64.1, -35.25},
				new float[] {4.0f, 2.5f, -6.0f},
				new float[] {0.0f, 1.0f, 0.0f},
				2.35f
			),
			new UavDropProjectile(
				401,
				88,
				"vog_17_drop",
				2,
				new double[] {120.0, 68.5, -240.0},
				new float[] {1.5f, -28.0f, -2.0f},
				0.0f
			),
			new FpvLinkTelemetry(
				77,
				1,
				0.75f,
				0.25f,
				true,
				512.5f,
				1800.0f,
				0.125f,
				0.5f,
				64.0f,
				2.5f,
				9,
				new double[] {10.5, 64.0, -20.25},
				2,
				"pg7vl_warhead"
			),
			new FpvLinkTelemetry(
				0,
				0,
				0.0f,
				0.0f,
				false,
				0.0f,
				0.0f,
				0.0f,
				0.0f,
				0.0f,
				0.0f,
				0,
				new double[3],
				0,
				""
			),
			new FuelFirePatchSync(List.of(
				new FuelFirePatchEntry(1, new double[] {600.0, 64.0, -800.0}, 2.5f, 11.5f),
				new FuelFirePatchEntry(2, new double[] {604.0, 64.0, -797.5}, 1.8f, 9.25f)
			)),
			new FiberFilamentSync(
				77,
				false,
				142.5f,
				List.of(
					new float[] {10.0f, 65.0f, -14.0f},
					new float[] {45.0f, 82.0f, -68.0f},
					new float[] {95.0f, 74.0f, -135.0f}
				)
			),
			new PeerUavVisualSync(List.of(new PeerUavVisualEntry(
				101,
				"fpv_controller",
				true,
				true,
				true,
				-0.25f,
				0.85f,
				0.3f,
				-0.4f,
				false,
				false
			)))
		);

		for (ServerMessage msg : serverCases) {
			byte[] bytes = Sector0Codec.encodeServer(msg);
			assertTrue(bytes.length <= Sector0Limits.MAX_CLIENTBOUND_FRAME);
			assertEquals(msg, Sector0Codec.decodeServer(bytes));
			for (int len = 0; len < bytes.length; len++) {
				byte[] prefix = Arrays.copyOf(bytes, len);
				assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(prefix));
			}
			byte[] trailing = Arrays.copyOf(bytes, bytes.length + 1);
			trailing[bytes.length] = (byte) 0xBB;
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(trailing));
		}
	}

	@Test
	void rejectsInvalidBoundsAndMatchesRustGoldenHexFixtures() throws Exception {
		// NaN / Inf
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new UavLauncherInteract(1, 0, Float.NaN)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new ThrowGrenade("m67_frag_grenade", 2, new double[] {Double.POSITIVE_INFINITY, 64.0, 0.0}, new float[] {0f, 0f, -1f})
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new FiberFilamentSync(1, false, Float.NEGATIVE_INFINITY, List.of())
		));

		// waypoints.len() > 8 (encode + raw decode)
		List<UavWaypointEntry> overWaypoints = new ArrayList<>();
		for (int i = 0; i < Sector0Limits.MAX_UAV_WAYPOINTS + 1; i++) {
			overWaypoints.add(new UavWaypointEntry(100.0, -200.0, 80.0f));
		}
		UavLaunchOrder validOrder = new UavLaunchOrder(
			1, "shahed_136", 0, 80f, 48f, 120f,
			List.of(new UavWaypointEntry(100.0, -200.0, 80.0f)),
			new double[] {500, 64, -500}
		);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new UavLaunchOrder(1, "shahed_136", 0, 80f, 48f, 120f, overWaypoints, new double[] {500, 64, -500})
		));
		byte[] validOrderBytes = Sector0Codec.encodeClient(validOrder);
		byte[] rawOverWp = validOrderBytes.clone();
		rawOverWp[validOrderBytes.length - 45] = (byte) (Sector0Limits.MAX_UAV_WAYPOINTS + 1);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(rawOverWp));
		byte[] rawBadWpAlt = validOrderBytes.clone();
		java.nio.ByteBuffer.wrap(rawBadWpAlt, validOrderBytes.length - 28, 4)
			.order(java.nio.ByteOrder.BIG_ENDIAN)
			.putFloat(301.0f);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(rawBadWpAlt));

		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new UavSpawn(
				1, 1, 2, 1, "shahed_136", "", 0,
				new double[3], new float[3], 0f, 0f, 0f, 0, 120f,
				overWaypoints, new double[3]
			)
		));

		// nodes.len() > 96
		List<float[]> overNodes = new ArrayList<>();
		for (int i = 0; i < Sector0Limits.MAX_FIBER_NODES + 1; i++) {
			overNodes.add(new float[] {1f, 64f, -2f});
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new FiberFilamentSync(1, false, 500f, overNodes)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(new byte[] {
			0x00, 0x02, 0x20, 0, 0, 0, 1, 0, 0x42, (byte) 0xC8, 0, 0, (byte) (Sector0Limits.MAX_FIBER_NODES + 1)
		}));

		// link_q outside [0, 1] (encode + raw decode)
		FpvLinkTelemetry validTelemetry = new FpvLinkTelemetry(
			1, 1, 0.75f, 0f, false, 0f, 0f, 0f, 1f, 50f, 0f, 0, new double[3], 0, ""
		);
		for (float badLinkQ : new float[] {-0.01f, 1.01f, Float.NaN}) {
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new FpvLinkTelemetry(
				1, 1, badLinkQ, 0f, false, 0f, 0f, 0f, 1f, 50f, 0f, 0, new double[3], 0, ""
			)));
		}
		byte[] rawBadLinkQ = Sector0Codec.encodeServer(validTelemetry);
		java.nio.ByteBuffer.wrap(rawBadLinkQ, 8, 4).order(java.nio.ByteOrder.BIG_ENDIAN).putFloat(1.5f);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(rawBadLinkQ));

		// Collection caps & range rejections for UavStateBatch, FuelFirePatchSync, PeerUavVisualSync, FpvControlInput, UavEquipmentAction
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(new byte[] {
			0x00, 0x02, 0x19, 0, 0, 0, 1, (byte) (Sector0Limits.MAX_UAV_STATES + 1)
		}));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(new byte[] {
			0x00, 0x02, 0x1F, (byte) (Sector0Limits.MAX_FUEL_FIRE_PATCHES + 1)
		}));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(new byte[] {
			0x00, 0x02, 0x26, (byte) (Sector0Limits.MAX_PEER_UAV_VISUALS + 1)
		}));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new PeerUavVisualSync(List.of(
			new PeerUavVisualEntry(1, "fpv_controller", true, false, false, 1.25f, 0f, 0f, 0f, false, false)
		))));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new FpvControlInput(1, 1, 0, 1.5f, 0f, 0f, 0f, 20f, 0)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new UavEquipmentAction(5, 0, new double[3], new float[] {0f, 0f, -1f}, "x".repeat(65), true, "", false)
		));

		// cruise_alt_m outside [20, 300]
		for (float badAlt : new float[] {19.9f, 300.1f, Float.POSITIVE_INFINITY}) {
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
				new UavLaunchOrder(1, "shahed_136", 0, badAlt, 48f, 120f, List.of(), new double[] {500, 64, -500})
			));
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
				new UavLaunchOrder(
					1, "shahed_136", 0, 80f, 48f, 120f,
					List.of(new UavWaypointEntry(100, -100, badAlt)),
					new double[] {500, 64, -500}
				)
			));
		}

		// BlastWaveEvent source_kind = 3..=5 valid, 6 rejected
		for (int validSk : new int[] {
			BlastWaveEvent.SOURCE_RATO_LAUNCH,
			BlastWaveEvent.SOURCE_SHAHED_DETONATION,
			BlastWaveEvent.SOURCE_GRENADE_BLAST
		}) {
			BlastWaveEvent ev = new BlastWaveEvent(new double[] {0, 64, 0}, 1f, new float[] {0, 0, -1}, 0f, validSk, 50f, 1);
			assertEquals(ev, Sector0Codec.decodeServer(Sector0Codec.encodeServer(ev)));
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new BlastWaveEvent(new double[] {0, 64, 0}, 1f, new float[] {0, 0, -1}, 0f, 6, 50f, 1)
		));

		// Cross-language golden byte fixtures for UavStateBatch (0x19) and FpvLinkTelemetry (0x1E)
		HexFormat hex = HexFormat.of();

		UavStateBatch goldenBatch = new UavStateBatch(4242, List.of(new UavStateEntry(
			42,
			new double[] {100.5, 64.0, -250.25},
			new float[] {8.5f, 0.0f, -12.25f},
			0.5f,
			-0.25f,
			0.125f,
			0.25f,
			-0.25f,
			1.25f,
			-0.5f,
			3600.0f,
			UavFlightPhase.CRUISE,
			Sector0Flags.UAV_FLAG_FIBER_OPTIC | Sector0Flags.UAV_FLAG_OPERATOR_LIVE,
			120.0f,
			3
		)));
		String goldenBatchHex = "00021900001092010000002a40592000000000004050000000000000c06f4800000000004108000000000000c14400003f000000be8000003e0000003e800000be8000003fa00000bf0000004561000002208042f0000003";
		assertEquals(goldenBatchHex, hex.formatHex(Sector0Codec.encodeServer(goldenBatch)));
		assertEquals(goldenBatch, Sector0Codec.decodeServer(hex.parseHex(goldenBatchHex)));

		FpvLinkTelemetry goldenTelemetry = new FpvLinkTelemetry(
			77,
			1,
			0.75f,
			0.25f,
			true,
			512.5f,
			1800.0f,
			0.125f,
			0.5f,
			64.0f,
			2.5f,
			9,
			new double[] {10.5, 64.0, -20.25},
			2,
			"pg7vl_warhead"
		);
		String goldenTelemetryHex = "00021e0000004d013f4000003e800000014400200044e100003e0000003f00000042800000402000000000000940250000000000004050000000000000c03440000000000002000d706737766c5f77617268656164";
		assertEquals(goldenTelemetryHex, hex.formatHex(Sector0Codec.encodeServer(goldenTelemetry)));
		assertEquals(goldenTelemetry, Sector0Codec.decodeServer(hex.parseHex(goldenTelemetryHex)));
	}
}
