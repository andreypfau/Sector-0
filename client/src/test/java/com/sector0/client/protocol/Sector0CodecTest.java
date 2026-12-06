package com.sector0.client.protocol;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.net.Sector0Payload;
import com.sector0.client.protocol.Sector0Messages.BlockDecalBatch;
import com.sector0.client.protocol.Sector0Messages.BlockDecalEntry;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.CorpseRagdoll;
import com.sector0.client.protocol.Sector0Messages.CrewVoiceKind;
import com.sector0.client.protocol.Sector0Messages.DecalKind;
import com.sector0.client.protocol.Sector0Messages.DismembermentKind;
import com.sector0.client.protocol.Sector0Messages.FireExtinguisher;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.LrfPing;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.ModuleDamageDelta;
import com.sector0.client.protocol.Sector0Messages.ModuleStatusEntry;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.protocol.Sector0Messages.OpticMode;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcBatch;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcDespawn;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcEntry;
import com.sector0.client.protocol.Sector0Messages.SeatAction;
import com.sector0.client.protocol.Sector0Messages.SeatActionKind;
import com.sector0.client.protocol.Sector0Messages.SeatOccupancy;
import com.sector0.client.protocol.Sector0Messages.SeatOccupantEntry;
import com.sector0.client.protocol.Sector0Messages.ServerMessage;
import com.sector0.client.protocol.Sector0Messages.SmokeCloud;
import com.sector0.client.protocol.Sector0Messages.SmokeDeploy;
import com.sector0.client.protocol.Sector0Messages.SpallRay;
import com.sector0.client.protocol.Sector0Messages.TurretDetach;
import com.sector0.client.protocol.Sector0Messages.VehicleCue;
import com.sector0.client.protocol.Sector0Messages.VehicleCueKind;
import com.sector0.client.protocol.Sector0Messages.VehicleDespawn;
import com.sector0.client.protocol.Sector0Messages.VehicleHitDecal;
import com.sector0.client.protocol.Sector0Messages.VehicleInput;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.protocol.Sector0Messages.XRayHit;
import com.sector0.client.protocol.Sector0Messages.ZoneHealthEntry;
import io.netty.buffer.Unpooled;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Optional;
import net.minecraft.network.RegistryFriendlyByteBuf;
import org.junit.jupiter.api.Test;

class Sector0CodecTest {

	private static VehicleInput sampleVehicleInput() {
		return new VehicleInput(
			7,
			42,
			0.85f,
			-0.25f,
			false,
			new float[] {120.5f, 65.25f, -310.0f},
			true,
			false,
			1,
			true,
			true,
			OpticMode.FLIR,
			2,
			false,
			true,
			false,
			true,
			true,
			new float[] {240.0f, 66.5f, -180.25f}
		);
	}

	private static VehicleState sampleVehicleState(
		Optional<Float> lrfDistanceM,
		Optional<Float> crewSwapTimerS
	) {
		return new VehicleState(
			7,
			1200,
			new double[] {100.125, 64.0, -250.5},
			new float[] {8.5f, -0.1f, -12.25f},
			0.45f,
			-0.03f,
			0.02f,
			1.2f,
			0.08f,
			-0.6f,
			0.15f,
			(byte) 4,
			2150.0f,
			new float[] {-0.12f, -0.08f, 0.0f, 0.04f, 0.06f, -0.02f, -0.1f},
			new float[] {-0.10f, -0.05f, 0.02f, 0.03f, 0.05f, 0.0f, -0.08f},
			48.25f,
			49.1f,
			0.05f,
			0.08f,
			new float[] {0.1f, 0.45f, 0.82f},
			lrfDistanceM,
			0.75f,
			crewSwapTimerS,
			Sector0Flags.FLAG_HEADLIGHTS
				| Sector0Flags.FLAG_STABILIZER
				| Sector0Flags.FLAG_BLOWOUT_VENTING
				| Sector0Flags.FLAG_ESS_ACTIVE
				| Sector0Flags.FLAG_HUNTER_KILLER,
			1,
			34,
			6,
			8,
			2,
			0b1111,
			List.of(
				new ModuleStatusEntry("engine", 0.92f, false),
				new ModuleStatusEntry("bustle_ammo", 0.0f, true)
			),
			0,
			new int[] {24, 10, 8},
			new int[] {0, 185, 92},
			new int[] {0, 1800, 300},
			new float[] {0.0f, 0.0f, 0.45f},
			0b0010_0101,
			0.35f,
			lrfDistanceM
		);
	}

	private static XRayHit sampleXRayHit() {
		return new XRayHit(
			9,
			"m1a2_sepv3_abrams",
			"m829a4",
			ImpactKind.PENETRATION,
			0.35f,
			-0.04f,
			new float[] {12.0f, 28.0f, -34.0f},
			List.of(
				new float[] {12.0f, 28.0f, -34.0f},
				new float[] {4.0f, 26.5f, -18.0f},
				new float[] {-1.0f, 25.0f, -2.0f}
			),
			List.of(
				new SpallRay(new float[] {4.0f, 26.5f, -18.0f}, new float[] {0.5f, 24.0f, -6.0f}),
				new SpallRay(new float[] {4.0f, 26.5f, -18.0f}, new float[] {7.5f, 29.0f, -5.0f})
			),
			List.of(
				new ModuleDamageDelta("breech", 40.0f, 100.0f, false),
				new ModuleDamageDelta("gunner", 0.0f, 100.0f, true)
			),
			520.0f,
			680.0f,
			false,
			Optional.of(new float[] {1.5f, 25.5f, -8.0f}),
			false
		);
	}

	private static MedicalState sampleMedicalState() {
		return new MedicalState(
			101,
			LifeStateKind.DOWNED,
			45.0f,
			0.35f,
			2.2f,
			List.of(
				new ZoneHealthEntry(BodyZone.HEAD, 35.0f, 35.0f, false, false),
				new ZoneHealthEntry(BodyZone.THORAX, 40.0f, 85.0f, false, true),
				new ZoneHealthEntry(BodyZone.STOMACH, 70.0f, 70.0f, false, false),
				new ZoneHealthEntry(BodyZone.LEFT_ARM, 30.0f, 60.0f, true, false),
				new ZoneHealthEntry(BodyZone.RIGHT_ARM, 60.0f, 60.0f, false, false),
				new ZoneHealthEntry(BodyZone.LEFT_LEG, 0.0f, 65.0f, true, true),
				new ZoneHealthEntry(BodyZone.RIGHT_LEG, 65.0f, 65.0f, false, false)
			)
		);
	}

	@Test
	void constantsAndFlagsMatchContract() {
		assertEquals("sector0:v1", Sector0Limits.CHANNEL);
		assertEquals(1, Sector0Limits.PROTOCOL_VERSION);
		assertEquals(32_767, Sector0Limits.MAX_SERVERBOUND_FRAME);
		assertEquals(262_144, Sector0Limits.MAX_CLIENTBOUND_FRAME);
		assertEquals(128, Sector0Limits.MAX_STR_LEN);
		assertEquals(16, Sector0Limits.MAX_WHEELS_PER_SIDE);
		assertEquals(8, Sector0Limits.MAX_BARREL_HEATS);
		assertEquals(64, Sector0Limits.MAX_MODULE_STATES);
		assertEquals(32, Sector0Limits.MAX_PATH_POINTS);
		assertEquals(128, Sector0Limits.MAX_SPALL_RAYS);
		assertEquals(64, Sector0Limits.MAX_MODULE_DELTAS);
		assertEquals(2048, Sector0Limits.MAX_DECAL_BATCH);
		assertEquals(32, Sector0Limits.MAX_RAGDOLL_NPCS);
		assertEquals(8, Sector0Limits.MAX_AMMO_SLOTS);
		assertEquals(8, Sector0Limits.MAX_WEAPONS);
		assertEquals(16, Sector0Codec.MAX_SEAT_OCCUPANTS);
		assertEquals(32, Sector0Codec.MAX_RAGDOLL_NPCS);

		assertEquals(1 << 0, Sector0Flags.FLAG_HEADLIGHTS);
		assertEquals(1 << 9, Sector0Flags.FLAG_TURRET_RING_DISABLED);
		assertEquals(1 << 10, Sector0Flags.FLAG_ESS_ACTIVE);
		assertEquals(1 << 11, Sector0Flags.FLAG_REPAIRING);
		assertEquals(1 << 12, Sector0Flags.FLAG_BARREL_RUPTURED);
		assertEquals(1 << 13, Sector0Flags.FLAG_OPTICS_DAMAGED);
		assertEquals(1 << 14, Sector0Flags.FLAG_IR_SPOTLIGHT);
		assertEquals(1 << 15, Sector0Flags.FLAG_HUNTER_KILLER);
		assertEquals(1 << 0, Sector0Flags.CREW_DRIVER);
		assertEquals(1 << 1, Sector0Flags.CREW_GUNNER);
		assertEquals(1 << 2, Sector0Flags.CREW_LOADER);
		assertEquals(1 << 3, Sector0Flags.CREW_COMMANDER);
	}

	@Test
	void roundtripsEveryClientAndServerMessageVariant() throws Exception {
		List<ClientMessage> clientCases = List.of(
			sampleVehicleInput(),
			new SeatAction(SeatActionKind.SWITCH_SEAT, 7, "rcws_mg"),
			new LrfPing(7, new float[] {512.0f, 72.5f, -1024.25f}),
			new SmokeDeploy(),
			new FireExtinguisher()
		);

		for (ClientMessage msg : clientCases) {
			byte[] bytes = Sector0Codec.encodeClient(msg);
			assertTrue(bytes.length <= Sector0Limits.MAX_SERVERBOUND_FRAME);
			ClientMessage decoded = Sector0Codec.decodeClient(bytes);
			assertEquals(msg, decoded);
		}

		// Include high-bit unsigned values (u16=0xFFFF, u8=0xFF, u32=0x80000001) and negative i8 gear.
		VehicleState unsignedEdgeState = new VehicleState(
			0x8000_0001,
			0xDEAD_BEEF,
			new double[] {100.0, 64.0, -250.0},
			new float[] {0.0f, 0.0f, 0.0f},
			0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f,
			(byte) -2,
			1500.0f,
			new float[0],
			new float[0],
			0.0f, 0.0f, 0.0f, 0.0f,
			new float[0],
			Optional.empty(),
			0.0f,
			Optional.empty(),
			0xFFFF,
			255,
			65535,
			40000,
			200,
			250,
			0x0F,
			List.of(),
			255,
			new int[] {65535},
			new int[] {65535},
			new int[] {65535},
			new float[] {1.0f},
			0xFFFF_FFFF,
			1.0f,
			Optional.empty(),
			0x8000_00A5_0010_0003L
		);

		List<ServerMessage> serverCases = List.of(
			new VehicleSpawn(
				7,
				"m1a2_sepv3_abrams",
				new double[] {10.0, 64.0, -20.0},
				0.1f, -0.02f, 0.01f, 0.5f, 0.05f, -0.3f, 0.1f
			),
			new VehicleDespawn(7),
			sampleVehicleState(Optional.of(1420.5f), Optional.of(4.5f)),
			sampleVehicleState(Optional.empty(), Optional.empty()),
			unsignedEdgeState,
			new ProjectileSpawn(
				99,
				7,
				"m829a4",
				new double[] {10.5, 66.2, -23.0},
				new float[] {0.0f, 12.0f, -1650.0f},
				120.0f
			),
			new ProjectileImpact(
				99,
				new double[] {10.5, 65.0, -820.0},
				new float[] {0.0f, 0.2f, 0.98f},
				ImpactKind.RICOCHET,
				Optional.of(9)
			),
			new ProjectileImpact(
				100,
				new double[] {0.0, 64.0, -100.0},
				new float[] {0.0f, 1.0f, 0.0f},
				ImpactKind.TERRAIN_BLAST,
				Optional.empty()
			),
			sampleXRayHit(),
			new TurretDetach(
				9,
				new double[] {10.0, 66.5, -820.0},
				new float[] {1.5f, 11.0f, -0.8f},
				new float[] {2.4f, 1.1f, -3.2f},
				0.35f, 0.12f, -0.25f
			),
			new SmokeCloud(
				3,
				7,
				new double[] {18.0, 66.0, -28.0},
				new float[] {2.5f, 0.5f, -4.0f},
				6.5f,
				15.0f,
				true
			),
			new BlockDecalBatch(List.of(
				new BlockDecalEntry(new int[] {10, 63, -820}, 1, DecalKind.BLAST_SCORCH),
				new BlockDecalEntry(new int[] {11, 64, -821}, 4, DecalKind.SHRAPNEL_CHIPS)
			)),
			sampleMedicalState(),
			new CorpseRagdoll(
				101,
				new double[] {10.0, 64.0, -818.0},
				new float[] {0.0f, 6.0f, 12.0f},
				DismembermentKind.ZONE_DESTROYED,
				Optional.of(BodyZone.HEAD),
				true
			),
			new CorpseRagdoll(
				102,
				new double[] {12.0, 64.0, -818.0},
				new float[] {1.0f, 2.0f, 3.0f},
				DismembermentKind.INTACT_RAGDOLL,
				Optional.empty(),
				false
			),
			new SeatOccupancy(
				7,
				List.of(
					new SeatOccupantEntry("driver_main", 101),
					new SeatOccupantEntry("rcws_mg", 202)
				)
			),
			new SeatOccupancy(8, List.of()),
			new RagdollNpcBatch(List.of(
				new RagdollNpcEntry(
					1, new double[] {10.0, -60.0, -5.0}, new float[] {0.0f, 0.0f, 0.0f},
					0.5f, NpcPosture.STANDING, 0.0f, 0.0f, 0, new float[] {0f, 0f, 0f}, 0
				),
				new RagdollNpcEntry(
					2, new double[] {12.5, -60.0, -8.25}, new float[] {1.5f, 0.0f, -2.5f},
					1.2f, NpcPosture.LEANING, 2.1f, 0.65f, 0, new float[] {0f, 0f, 0f}, 1
				),
				new RagdollNpcEntry(
					3, new double[] {14.0, -60.0, -10.0}, new float[] {0.2f, 0.0f, -0.4f},
					0.0f, NpcPosture.DEAD_CRUSHED, 3.14f, 1.0f, 0x01, new float[] {0f, 0.5f, -4.0f}, 3
				),
				new RagdollNpcEntry(
					4, new double[] {16.0, -60.0, -12.0}, new float[] {0.0f, 1.2f, -6.0f},
					0.25f, NpcPosture.DEAD_TORN_OPEN, 3.14f, 0.75f, 0x06, new float[] {0f, 2.0f, -9.0f}, 65535
				)
			)),
			new RagdollNpcBatch(List.of()),
			new RagdollNpcDespawn(42),
			new VehicleHitDecal(
				9,
				"turret",
				new float[] {0.45f, 1.85f, -1.2f},
				new float[] {0.0f, 0.25f, -0.968f},
				120.0f,
				ImpactKind.PENETRATION
			),
			new VehicleCue(
				7,
				VehicleCueKind.ERA_DETONATE,
				Optional.empty(),
				new double[] {12.5, 65.0, -32.25},
				1.0f
			),
			new VehicleCue(
				7,
				VehicleCueKind.CREW_VOICE,
				Optional.of(CrewVoiceKind.RANGE_MEASURED),
				new double[] {12.5, 65.0, -32.25},
				0.85f
			)
		);

		for (ServerMessage msg : serverCases) {
			byte[] bytes = Sector0Codec.encodeServer(msg);
			assertTrue(bytes.length <= Sector0Limits.MAX_CLIENTBOUND_FRAME);
			ServerMessage decoded = Sector0Codec.decodeServer(bytes);
			assertEquals(msg, decoded);
		}
	}

	@Test
	void matchesRustGoldenWireBytes() throws Exception {
		assertArrayEquals(
			new byte[] {0x00, 0x01, 0x04},
			Sector0Codec.encodeClient(new SmokeDeploy())
		);

		assertArrayEquals(
			new byte[] {
				0x00, 0x01, // PROTOCOL_VERSION = 1 (BE)
				0x03,       // LrfPing discriminant
				0x01, 0x02, 0x03, 0x04, // vehicle_id (BE)
				0x3F, (byte) 0x80, 0x00, 0x00, // 1.0f (BE)
				(byte) 0xC0, 0x00, 0x00, 0x00, // -2.0f (BE)
				0x3F, 0x00, 0x00, 0x00         // 0.5f (BE)
			},
			Sector0Codec.encodeClient(new LrfPing(0x0102_0304, new float[] {1.0f, -2.0f, 0.5f}))
		);

		assertArrayEquals(
			new byte[] {0x00, 0x01, 0x02, 0x11, 0x22, 0x33, 0x44},
			Sector0Codec.encodeServer(new VehicleDespawn(0x1122_3344))
		);

		assertArrayEquals(
			new byte[] {
				0x00, 0x01, // PROTOCOL_VERSION = 1 (BE)
				0x0C,       // SeatOccupancy discriminant
				0x00, 0x00, 0x00, 0x07, // vehicle_id = 7
				0x00, 0x01, // count = 1
				0x00, 0x02, 'r', 'c', // seat_id = "rc"
				0x00, 0x00, 0x01, 0x02 // player_entity_id = 258
			},
			Sector0Codec.encodeServer(new SeatOccupancy(7, List.of(new SeatOccupantEntry("rc", 258))))
		);

		assertArrayEquals(
			new byte[] {0x00, 0x01, 0x0E, 0x01, 0x02, 0x03, 0x04},
			Sector0Codec.encodeServer(new RagdollNpcDespawn(0x0102_0304))
		);

		byte[] npcBatch = Sector0Codec.encodeServer(new RagdollNpcBatch(List.of(
			new RagdollNpcEntry(
				5,
				new double[] {1.0, -60.0, -5.0},
				new float[] {0.5f, 0.0f, -2.0f},
				0.0f,
				NpcPosture.DEAD_TORN_OPEN,
				1.0f,
				0.75f,
				0x06,
				new float[] {0.0f, 2.0f, -8.0f},
				0x0012
			)
		)));
		assertEquals(72, npcBatch.length);
		ByteBuffer expectedNpc = ByteBuffer.allocate(72).order(ByteOrder.BIG_ENDIAN);
		expectedNpc.putShort((short) 1);
		expectedNpc.put((byte) 0x0D);
		expectedNpc.put((byte) 0x01);
		expectedNpc.putInt(5);
		expectedNpc.putDouble(1.0);
		expectedNpc.putDouble(-60.0);
		expectedNpc.putDouble(-5.0);
		expectedNpc.putFloat(0.5f);
		expectedNpc.putFloat(0.0f);
		expectedNpc.putFloat(-2.0f);
		expectedNpc.putFloat(0.0f);
		expectedNpc.put((byte) 6);
		expectedNpc.putFloat(1.0f);
		expectedNpc.putFloat(0.75f);
		expectedNpc.put((byte) 0x06);
		expectedNpc.putFloat(0.0f);
		expectedNpc.putFloat(2.0f);
		expectedNpc.putFloat(-8.0f);
		expectedNpc.putShort((short) 0x0012);
		assertArrayEquals(expectedNpc.array(), npcBatch);

		// VehicleHitDecal (0x0F) golden bytes matching Rust
		byte[] decalBytes = Sector0Codec.encodeServer(new VehicleHitDecal(
			9, "tu", new float[] {1.0f, 2.0f, -3.0f}, new float[] {0.0f, 0.0f, -1.0f}, 120.0f, ImpactKind.RICOCHET
		));
		ByteBuffer expectedDecal = ByteBuffer.allocate(3 + 4 + 4 + 28 + 1).order(ByteOrder.BIG_ENDIAN);
		expectedDecal.putShort((short) 1);
		expectedDecal.put((byte) 0x0F);
		expectedDecal.putInt(9);
		expectedDecal.putShort((short) 2);
		expectedDecal.put((byte) 't');
		expectedDecal.put((byte) 'u');
		expectedDecal.putFloat(1.0f);
		expectedDecal.putFloat(2.0f);
		expectedDecal.putFloat(-3.0f);
		expectedDecal.putFloat(0.0f);
		expectedDecal.putFloat(0.0f);
		expectedDecal.putFloat(-1.0f);
		expectedDecal.putFloat(120.0f);
		expectedDecal.put((byte) 1);
		assertArrayEquals(expectedDecal.array(), decalBytes);

		// VehicleCue (0x10) EraDetonate golden bytes matching Rust
		byte[] cueEra = Sector0Codec.encodeServer(new VehicleCue(
			7, VehicleCueKind.ERA_DETONATE, Optional.empty(), new double[] {1.0, -2.0, 0.5}, 0.75f
		));
		ByteBuffer expectedEra = ByteBuffer.allocate(3 + 4 + 1 + 24 + 4).order(ByteOrder.BIG_ENDIAN);
		expectedEra.putShort((short) 1);
		expectedEra.put((byte) 0x10);
		expectedEra.putInt(7);
		expectedEra.put((byte) 1);
		expectedEra.putDouble(1.0);
		expectedEra.putDouble(-2.0);
		expectedEra.putDouble(0.5);
		expectedEra.putFloat(0.75f);
		assertArrayEquals(expectedEra.array(), cueEra);

		// VehicleCue (0x10) CrewVoice(RANGE_MEASURED) golden bytes matching Rust
		byte[] cueVoice = Sector0Codec.encodeServer(new VehicleCue(
			7, VehicleCueKind.CREW_VOICE, Optional.of(CrewVoiceKind.RANGE_MEASURED), new double[] {1.0, -2.0, 0.5}, 1.0f
		));
		ByteBuffer expectedVoice = ByteBuffer.allocate(3 + 4 + 2 + 24 + 4).order(ByteOrder.BIG_ENDIAN);
		expectedVoice.putShort((short) 1);
		expectedVoice.put((byte) 0x10);
		expectedVoice.putInt(7);
		expectedVoice.put((byte) 5);
		expectedVoice.put((byte) 8);
		expectedVoice.putDouble(1.0);
		expectedVoice.putDouble(-2.0);
		expectedVoice.putDouble(0.5);
		expectedVoice.putFloat(1.0f);
		assertArrayEquals(expectedVoice.array(), cueVoice);
	}

	@Test
	void rejectsMalformedTruncatedNonFiniteAndOversizedFrames() throws Exception {
		// Empty and partial headers
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(new byte[0]));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(new byte[] {0x00}));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(new byte[] {0x00, 0x01}));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(new byte[0]));

		// Strict prefix truncation 0..bytes.length-1
		byte[] clientBytes = Sector0Codec.encodeClient(sampleVehicleInput());
		for (int len = 0; len < clientBytes.length; len++) {
			byte[] prefix = Arrays.copyOf(clientBytes, len);
			assertThrows(
				Sector0ProtocolException.class,
				() -> Sector0Codec.decodeClient(prefix),
				"truncated client frame len=" + len + " must throw Sector0ProtocolException"
			);
		}

		byte[] serverBytes = Sector0Codec.encodeServer(sampleXRayHit());
		for (int len = 0; len < serverBytes.length; len++) {
			byte[] prefix = Arrays.copyOf(serverBytes, len);
			assertThrows(
				Sector0ProtocolException.class,
				() -> Sector0Codec.decodeServer(prefix),
				"truncated server frame len=" + len + " must throw Sector0ProtocolException"
			);
		}

		// Trailing unread byte
		byte[] smoke = Sector0Codec.encodeClient(new SmokeDeploy());
		byte[] withTrailing = Arrays.copyOf(smoke, smoke.length + 1);
		withTrailing[smoke.length] = (byte) 0xAA;
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(withTrailing));

		// Wrong version & unknown discriminant
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(new byte[] {0x00, 0x02, 0x04}));
		assertThrows(
			Sector0ProtocolException.class,
			() -> Sector0Codec.decodeServer(new byte[] {0x00, 0x00, 0x02, 0, 0, 0, 1})
		);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(new byte[] {0x00, 0x01, (byte) 0xFF}));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(new byte[] {0x00, 0x01, 0x7F}));

		// Invalid bool byte (0x02) on VehicleInput.brake (offset 19)
		byte[] badBool = Sector0Codec.encodeClient(sampleVehicleInput());
		badBool[19] = 0x02;
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(badBool));

		// Invalid OpticMode enum tag (99) at fixed offset 37
		byte[] badEnum = Sector0Codec.encodeClient(sampleVehicleInput());
		badEnum[37] = 99;
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(badEnum));

		// Invalid Optional tag (0x05) on CorpseRagdoll.destroyedZone
		byte[] badOpt = Sector0Codec.encodeServer(new CorpseRagdoll(
			1, new double[3], new float[3], DismembermentKind.INTACT_RAGDOLL, Optional.empty(), false
		));
		badOpt[badOpt.length - 2] = 0x05;
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(badOpt));

		// Invalid UTF-8 in SeatAction.seatId (offset 10..11)
		byte[] badUtf8 = Sector0Codec.encodeClient(new SeatAction(SeatActionKind.ENTER, 1, "ab"));
		badUtf8[10] = (byte) 0xFF;
		badUtf8[11] = (byte) 0xFE;
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(badUtf8));

		// Non-finite float/double in encode & decode
		for (float bad : new float[] {Float.NaN, Float.POSITIVE_INFINITY, Float.NEGATIVE_INFINITY}) {
			VehicleInput badInput = new VehicleInput(
				1, 1, 0f, 0f, false, new float[] {0f, bad, 0f},
				false, false, 0, false, false, OpticMode.NORMAL, 0,
				false, false, false, false, false, new float[3]
			);
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(badInput));
		}

		byte[] rawNanAim = Sector0Codec.encodeClient(sampleVehicleInput());
		ByteBuffer.wrap(rawNanAim, 20, 4).order(ByteOrder.BIG_ENDIAN).putFloat(Float.NaN);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(rawNanAim));

		byte[] rawInfPos = Sector0Codec.encodeServer(sampleVehicleState(Optional.empty(), Optional.empty()));
		ByteBuffer.wrap(rawInfPos, 11, 8).order(ByteOrder.BIG_ENDIAN).putDouble(Double.POSITIVE_INFINITY);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(rawInfPos));

		// Oversized decals count (MAX_DECAL_BATCH + 1) in short raw frame (no OOM)
		int overDecals = Sector0Limits.MAX_DECAL_BATCH + 1;
		byte[] rawOverDecals = new byte[] {
			0x00, 0x01, 0x09,
			(byte) ((overDecals >>> 8) & 0xFF), (byte) (overDecals & 0xFF)
		};
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(rawOverDecals));

		// SeatOccupancy truncation & MAX_SEAT_OCCUPANTS limit check
		byte[] occBytes = Sector0Codec.encodeServer(
			new SeatOccupancy(7, List.of(new SeatOccupantEntry("driver_main", 101)))
		);
		for (int len = 0; len < occBytes.length; len++) {
			byte[] prefix = Arrays.copyOf(occBytes, len);
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(prefix));
		}
		List<SeatOccupantEntry> overSeats = new ArrayList<>();
		for (int i = 0; i < Sector0Codec.MAX_SEAT_OCCUPANTS + 1; i++) {
			overSeats.add(new SeatOccupantEntry("s" + i, i + 1));
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new SeatOccupancy(7, overSeats)));
		byte[] rawOverSeats = new byte[] {
			0x00, 0x01, 0x0C, 0, 0, 0, 7, 0x00, (byte) (Sector0Codec.MAX_SEAT_OCCUPANTS + 1)
		};
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(rawOverSeats));

		// Oversized spall_rays in encode & decode
		List<SpallRay> overSpall = new ArrayList<>();
		for (int i = 0; i < Sector0Limits.MAX_SPALL_RAYS + 1; i++) {
			overSpall.add(new SpallRay(new float[3], new float[] {1f, 0f, 0f}));
		}
		XRayHit badXRay = new XRayHit(
			1, "a", "b", ImpactKind.PENETRATION, 0f, 0f, new float[3],
			List.of(), overSpall, List.of(), 10f, 20f, false, Optional.empty(), false
		);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(badXRay));

		// Craft raw XRayHit wire bytes with spall_rays count = MAX_SPALL_RAYS + 1
		byte[] baseXRay = Sector0Codec.encodeServer(new XRayHit(
			1, "a", "b", ImpactKind.PENETRATION, 0f, 0f, new float[3],
			List.of(), List.of(), List.of(), 10f, 20f, false, Optional.empty(), false
		));
		int spallCountOffset = baseXRay.length - 15;
		int overSpallCount = Sector0Limits.MAX_SPALL_RAYS + 1;
		baseXRay[spallCountOffset] = (byte) ((overSpallCount >>> 8) & 0xFF);
		baseXRay[spallCountOffset + 1] = (byte) (overSpallCount & 0xFF);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(baseXRay));

		// MedicalState with != 7 zones rejected on encode
		assertThrows(
			Sector0ProtocolException.class,
			() -> Sector0Codec.encodeServer(new MedicalState(1, LifeStateKind.ALIVE, 0f, 1f, 1f, List.of()))
		);

		// Out-of-range u8/u16 rejected on encode
		assertThrows(
			Sector0ProtocolException.class,
			() -> Sector0Codec.encodeClient(new VehicleInput(
				1, 1, 0f, 0f, false, new float[3], false, false, 256, false, false, OpticMode.NORMAL, 0,
				false, false, false, false, false, new float[3]
			))
		);
		assertThrows(
			Sector0ProtocolException.class,
			() -> Sector0Codec.encodeServer(new VehicleState(
				1, 1, new double[3], new float[3],
				0f, 0f, 0f, 0f, 0f, 0f, 0f, (byte) 0, 0f,
				new float[0], new float[0], 0f, 0f, 0f, 0f, new float[0],
				Optional.empty(), 0f, Optional.empty(), 0x1_0000, 0, 0, 0, 0, 0, 0, List.of(),
				0, new int[0], new int[0], new int[0], new float[0], 0, 0f, Optional.empty()
			))
		);

		// Oversized string and wheel list on encode
		assertThrows(
			Sector0ProtocolException.class,
			() -> Sector0Codec.encodeClient(
				new SeatAction(SeatActionKind.ENTER, 1, "x".repeat(Sector0Limits.MAX_STR_LEN + 1))
			)
		);
		assertThrows(
			Sector0ProtocolException.class,
			() -> Sector0Codec.encodeServer(new VehicleState(
				1, 1, new double[3], new float[3],
				0f, 0f, 0f, 0f, 0f, 0f, 0f, (byte) 0, 0f,
				new float[Sector0Limits.MAX_WHEELS_PER_SIDE + 1],
				new float[0], 0f, 0f, 0f, 0f, new float[0],
				Optional.empty(), 0f, Optional.empty(), 0, 0, 0, 0, 0, 0, 0, List.of(),
				0, new int[0], new int[0], new int[0], new float[0], 0, 0f, Optional.empty()
			))
		);
		assertThrows(
			Sector0ProtocolException.class,
			() -> Sector0Codec.encodeServer(new VehicleState(
				1, 1, new double[3], new float[3],
				0f, 0f, 0f, 0f, 0f, 0f, 0f, (byte) 0, 0f,
				new float[0], new float[0], 0f, 0f, 0f, 0f, new float[0],
				Optional.empty(), 0f, Optional.empty(), 0, 0, 0, 0, 0, 0, 0, List.of(),
				0, new int[Sector0Limits.MAX_AMMO_SLOTS + 1], new int[0], new int[0], new float[0], 0, 0f, Optional.empty()
			))
		);

		// Oversized total frame length
		assertThrows(
			Sector0ProtocolException.class,
			() -> Sector0Codec.decodeClient(new byte[Sector0Limits.MAX_SERVERBOUND_FRAME + 1])
		);
		assertThrows(
			Sector0ProtocolException.class,
			() -> Sector0Codec.decodeServer(new byte[Sector0Limits.MAX_CLIENTBOUND_FRAME + 1])
		);

		// RagdollNpcBatch (0x0D) and RagdollNpcDespawn (0x0E) validation: truncation, invalid posture, over-limit, NaN, out-of-range.
		RagdollNpcEntry validNpc = new RagdollNpcEntry(
			7, new double[] {0.0, -60.0, -5.0}, new float[] {0.0f, 0.0f, 0.0f},
			0.0f, NpcPosture.LEANING, 0.5f, 0.5f, 0, new float[] {0.0f, 0.0f, 0.0f}, 1
		);
		byte[] npcBytes = Sector0Codec.encodeServer(new RagdollNpcBatch(List.of(validNpc)));
		for (int len = 0; len < npcBytes.length; len++) {
			byte[] prefix = Arrays.copyOf(npcBytes, len);
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(prefix));
		}
		byte[] badPosture = npcBytes.clone();
		badPosture[4 + 4 + 24 + 12 + 4] = 7; // invalid NpcPosture tag (valid: 0..6)
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(badPosture));

		byte[] rawOverNpcs = new byte[] {0x00, 0x01, 0x0D, (byte) (Sector0Limits.MAX_RAGDOLL_NPCS + 1)};
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(rawOverNpcs));
		List<RagdollNpcEntry> overNpcs = new ArrayList<>();
		for (int i = 0; i < Sector0Limits.MAX_RAGDOLL_NPCS + 1; i++) {
			overNpcs.add(validNpc);
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new RagdollNpcBatch(overNpcs)));

		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new RagdollNpcBatch(List.of(
			new RagdollNpcEntry(1, new double[] {Double.NaN, 0, 0}, new float[3], 0f, NpcPosture.STANDING, 0f, 0f, 0, new float[3], 0)
		))));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new RagdollNpcBatch(List.of(
			new RagdollNpcEntry(1, new double[3], new float[3], 0f, NpcPosture.STANDING, 0f, 1.05f, 0, new float[3], 0)
		))));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new RagdollNpcBatch(List.of(
			new RagdollNpcEntry(1, new double[3], new float[3], 0f, NpcPosture.STANDING, 0f, -0.01f, 0, new float[3], 0)
		))));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new RagdollNpcBatch(List.of(
			new RagdollNpcEntry(1, new double[3], new float[3], 0f, NpcPosture.STANDING, 0f, 0.5f, 256, new float[3], 0)
		))));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new RagdollNpcBatch(List.of(
			new RagdollNpcEntry(1, new double[3], new float[3], 0f, NpcPosture.STANDING, 0f, 0.5f, 0, new float[3], 0x1_0000)
		))));

		byte[] rawNanNpc = npcBytes.clone();
		ByteBuffer.wrap(rawNanNpc, 4 + 4 + 24 + 12 + 4 + 1 + 4, 4).order(ByteOrder.BIG_ENDIAN).putFloat(Float.NaN);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(rawNanNpc));
		byte[] rawBadProgress = npcBytes.clone();
		ByteBuffer.wrap(rawBadProgress, 4 + 4 + 24 + 12 + 4 + 1 + 4, 4).order(ByteOrder.BIG_ENDIAN).putFloat(1.5f);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(rawBadProgress));

		byte[] despawnBytes = Sector0Codec.encodeServer(new RagdollNpcDespawn(9));
		for (int len = 0; len < despawnBytes.length; len++) {
			byte[] prefix = Arrays.copyOf(despawnBytes, len);
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(prefix));
		}

		// VehicleHitDecal (0x0F) & VehicleCue (0x10) validation
		byte[] decalBytes = Sector0Codec.encodeServer(new VehicleHitDecal(
			1, "hull", new float[] {0.1f, 0.2f, 0.3f}, new float[] {0f, 1f, 0f}, 120f, ImpactKind.PENETRATION
		));
		for (int len = 0; len < decalBytes.length; len++) {
			byte[] prefix = Arrays.copyOf(decalBytes, len);
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(prefix));
		}
		byte[] cueBytes = Sector0Codec.encodeServer(new VehicleCue(
			1, VehicleCueKind.CREW_VOICE, Optional.of(CrewVoiceKind.REPAIR_DONE), new double[] {1, 2, 3}, 1.0f
		));
		for (int len = 0; len < cueBytes.length; len++) {
			byte[] prefix = Arrays.copyOf(cueBytes, len);
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(prefix));
		}
		byte[] badCueTag = cueBytes.clone();
		badCueTag[7] = 6;
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(badCueTag));
		byte[] badVoiceTag = cueBytes.clone();
		badVoiceTag[8] = 11;
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(badVoiceTag));
	}

	@Test
	void payloadStreamCodecUsesRawBytesWithoutVarIntPrefixAndDropsOversizedFrames() throws Exception {
		assertEquals("sector0:v1", Sector0Payload.TYPE.id().toString());
		byte[] wire = Sector0Codec.encodeClient(new SmokeDeploy());
		RegistryFriendlyByteBuf buf = new RegistryFriendlyByteBuf(Unpooled.buffer(), null);
		try {
			Sector0Payload.STREAM_CODEC.encode(buf, new Sector0Payload(wire));
			assertEquals(wire.length, buf.readableBytes(), "must write raw bytes with no VarInt prefix");
			Sector0Payload decoded = Sector0Payload.STREAM_CODEC.decode(buf);
			assertArrayEquals(wire, decoded.bytes());
			assertEquals(0, buf.readableBytes());

			buf.clear();
			buf.writeZero(Sector0Limits.MAX_CLIENTBOUND_FRAME + 1);
			Sector0Payload dropped = Sector0Payload.STREAM_CODEC.decode(buf);
			assertEquals(0, dropped.bytes().length);
			assertEquals(0, buf.readableBytes());
		} finally {
			buf.release();
		}
	}
}
