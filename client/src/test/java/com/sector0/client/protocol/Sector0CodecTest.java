package com.sector0.client.protocol;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.net.Sector0Payload;
import com.sector0.client.protocol.Sector0Messages.BackblastEvent;
import com.sector0.client.protocol.Sector0Messages.BlastWaveEvent;
import com.sector0.client.protocol.Sector0Messages.BlockDecalBatch;
import com.sector0.client.protocol.Sector0Messages.BlockDecalEntry;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.CorpseRagdoll;
import com.sector0.client.protocol.Sector0Messages.CrewVoiceKind;
import com.sector0.client.protocol.Sector0Messages.DecalKind;
import com.sector0.client.protocol.Sector0Messages.DeployToggle;
import com.sector0.client.protocol.Sector0Messages.DismembermentKind;
import com.sector0.client.protocol.Sector0Messages.EwJammerConfig;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.EwJammerMountAction;
import com.sector0.client.protocol.Sector0Messages.EwJammerRadioSync;
import com.sector0.client.protocol.Sector0Messages.FireExtinguisher;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.IndirectAimRequest;
import com.sector0.client.protocol.Sector0Messages.IndirectFireOrder;
import com.sector0.client.protocol.Sector0Messages.IndirectSolution;
import com.sector0.client.protocol.Sector0Messages.JammedBand;
import com.sector0.client.protocol.Sector0Messages.LaserSpotBlip;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.LrfPing;
import com.sector0.client.protocol.Sector0Messages.MagPackAction;
import com.sector0.client.protocol.Sector0Messages.MagPackSessionSync;
import com.sector0.client.protocol.Sector0Messages.ManualQuadrantInput;
import com.sector0.client.protocol.Sector0Messages.MapBlip;
import com.sector0.client.protocol.Sector0Messages.MapTileChunk;
import com.sector0.client.protocol.Sector0Messages.MapTileRequestEntry;
import com.sector0.client.protocol.Sector0Messages.MapTilesRequest;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.ModuleDamageDelta;
import com.sector0.client.protocol.Sector0Messages.ModuleStatusEntry;
import com.sector0.client.protocol.Sector0Messages.MrsiRoundPlan;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.protocol.Sector0Messages.OpticMode;
import com.sector0.client.protocol.Sector0Messages.PeerRadioVisual;
import com.sector0.client.protocol.Sector0Messages.ArmorImpactEvent;
import com.sector0.client.protocol.Sector0Messages.BackpackContentsSync;
import com.sector0.client.protocol.Sector0Messages.BackpackSlotEntry;
import com.sector0.client.protocol.Sector0Messages.GearActionRequest;
import com.sector0.client.protocol.Sector0Messages.PlayerBodyAnimSync;
import com.sector0.client.protocol.Sector0Messages.PlayerGearSync;
import com.sector0.client.protocol.Sector0Messages.PlayerVocalEvent;
import com.sector0.client.protocol.Sector0Messages.PlayerCombatFlinch;
import com.sector0.client.protocol.Sector0Messages.PlayerMovementEvent;
import com.sector0.client.protocol.Sector0Messages.PlayerStaminaSync;
import com.sector0.client.protocol.Sector0Messages.PlayerStanceRequest;
import com.sector0.client.protocol.Sector0Messages.PlayerStanceSync;
import com.sector0.client.protocol.Sector0Messages.PlayerWeaponVisualSync;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.protocol.Sector0Messages.ProjectileUpdateBatch;
import com.sector0.client.protocol.Sector0Messages.ProjectileUpdateEntry;
import com.sector0.client.protocol.Sector0Messages.RadioDeviceControl;
import com.sector0.client.protocol.Sector0Messages.RadioPttState;
import com.sector0.client.protocol.Sector0Messages.RadioScanResult;
import com.sector0.client.protocol.Sector0Messages.RadioSpectrumSnapshot;
import com.sector0.client.protocol.Sector0Messages.RadioStateSync;
import com.sector0.client.protocol.Sector0Messages.RadioUdpAuthRequest;
import com.sector0.client.protocol.Sector0Messages.RadioUdpSession;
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
import com.sector0.client.protocol.Sector0Messages.SpectrumPeak;
import com.sector0.client.protocol.Sector0Messages.SpotFeedback;
import com.sector0.client.protocol.Sector0Messages.SpotTargetRequest;
import com.sector0.client.protocol.Sector0Messages.StrategicViewCenter;
import com.sector0.client.protocol.Sector0Messages.TacticalMapSnapshot;
import com.sector0.client.protocol.Sector0Messages.TurretDetach;
import com.sector0.client.protocol.Sector0Messages.VehicleCue;
import com.sector0.client.protocol.Sector0Messages.VehicleCueKind;
import com.sector0.client.protocol.Sector0Messages.VehicleDespawn;
import com.sector0.client.protocol.Sector0Messages.VehicleHitDecal;
import com.sector0.client.protocol.Sector0Messages.VehicleInput;
import com.sector0.client.protocol.Sector0Messages.VehicleRadioVisual;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.protocol.Sector0Messages.WeaponActionRequest;
import com.sector0.client.protocol.Sector0Messages.WeaponAttachSwapRequest;
import com.sector0.client.protocol.Sector0Messages.WeaponBulletBounce;
import com.sector0.client.protocol.Sector0Messages.WeaponBulletImpact;
import com.sector0.client.protocol.Sector0Messages.WeaponFireRequest;
import com.sector0.client.protocol.Sector0Messages.WeaponHitFeedback;
import com.sector0.client.protocol.Sector0Messages.WeaponObstructionSync;
import com.sector0.client.protocol.Sector0Messages.WeaponShotBroadcast;
import com.sector0.client.protocol.Sector0Messages.WeaponStateSync;
import com.sector0.client.protocol.Sector0Messages.XRayHit;
import com.sector0.client.protocol.Sector0Messages.ZoneHealthEntry;
import io.netty.buffer.Unpooled;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HexFormat;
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
			lrfDistanceM,
			0x0000_00A5_0010_0003L,
			Sector0Flags.EXT_FLAG_DEPLOYED | Sector0Flags.EXT_FLAG_MRSI_ACTIVE | Sector0Flags.EXT_FLAG_CAB_HAZARD,
			1.0f,
			-0.35f,
			0.4f,
			2,
			3,
			0x0000_00AA_5500_003FL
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
		assertEquals(2, Sector0Limits.PROTOCOL_VERSION);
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
		assertEquals(6, Sector0Limits.MAX_EXTRA_TARGETS);
		assertEquals(4, Sector0Limits.MAX_MRSI_ROUNDS);
		assertEquals(64, Sector0Limits.MAX_MAP_BLIPS);
		assertEquals(16, Sector0Limits.MAX_LASER_SPOTS);
		assertEquals(32, Sector0Limits.MAX_GUIDED_UPDATES);
		assertEquals(16, Sector0Limits.MAX_MAP_TILE_REQUESTS);
		assertEquals(16_384, Sector0Limits.MAX_MAP_TILE_BYTES);
		assertEquals(64, Sector0Limits.MAX_ORDNANCE_ID_LEN);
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
		assertEquals(1 << 0, Sector0Flags.EXT_FLAG_DEPLOYING);
		assertEquals(1 << 1, Sector0Flags.EXT_FLAG_DEPLOYED);
		assertEquals(1 << 2, Sector0Flags.EXT_FLAG_UNDEPLOYING);
		assertEquals(1 << 3, Sector0Flags.EXT_FLAG_CAB_HAZARD);
		assertEquals(1 << 4, Sector0Flags.EXT_FLAG_MRSI_ACTIVE);
		assertEquals(1 << 5, Sector0Flags.EXT_FLAG_SALVO_ACTIVE);
		assertEquals(1 << 6, Sector0Flags.EXT_FLAG_POD_RELOADING);
		assertEquals(1 << 7, Sector0Flags.EXT_FLAG_FCC_DISABLED);
		assertEquals(1 << 8, Sector0Flags.EXT_FLAG_JACK_DISABLED);
		assertEquals(1 << 9, Sector0Flags.EXT_FLAG_POD_DISABLED);
		assertEquals(1 << 10, Sector0Flags.EXT_FLAG_EW_JAMMER_MOUNTED);
		assertEquals(16, Sector0Limits.MAX_SPECTRUM_PEAKS);
		assertEquals(8, Sector0Limits.MAX_JAMMED_BANDS);
		assertEquals(16, Sector0Limits.MAX_NEARBY_VEHICLE_RADIOS);
		assertEquals(32, Sector0Limits.MAX_PEER_RADIO_VISUALS);
		assertEquals(32, Sector0Limits.MAX_RADIO_JAMMERS);
		assertEquals(30_000, Sector0Limits.RADIO_FREQ_MIN_KHZ);
		assertEquals(108_000, Sector0Limits.RADIO_FREQ_MAX_KHZ);
		assertEquals(1 << 0, Sector0Flags.CREW_DRIVER);
		assertEquals(1 << 1, Sector0Flags.CREW_GUNNER);
		assertEquals(1 << 2, Sector0Flags.CREW_LOADER);
		assertEquals(1 << 3, Sector0Flags.CREW_COMMANDER);
		assertEquals(100, Sector0Limits.MAX_MAG_ROUNDS);
		assertEquals(48, Sector0Limits.MAX_ATTACH_ID_LEN);
		assertEquals(48, Sector0Limits.MAX_WEAPON_ID_LEN);
	}

	@Test
	void roundtripsEveryClientAndServerMessageVariant() throws Exception {
		List<ClientMessage> clientCases = List.of(
			sampleVehicleInput(),
			new SeatAction(SeatActionKind.SWITCH_SEAT, 7, "rcws_mg"),
			new LrfPing(7, new float[] {512.0f, 72.5f, -1024.25f}),
			new SmokeDeploy(),
			new FireExtinguisher(),
			new DeployToggle(7, true),
			new DeployToggle(7, false),
			new IndirectAimRequest(
				7, 4, 1, 0xFF, 3, 6, 45.0f,
				new double[] {500.0, 64.0, -800.5},
				Optional.of(new double[] {620.0, 64.0, -850.0}),
				List.of(new double[] {510.25, 65.0, -810.5}, new double[] {520.5, 66.0, -820.75})
			),
			new IndirectAimRequest(
				9, 0, 0, 2, 0, 1, 0.0f,
				new double[] {100.0, -60.0, -300.0},
				Optional.empty(),
				List.of()
			),
			new IndirectFireOrder(7, 0),
			new IndirectFireOrder(7, 2),
			new ManualQuadrantInput(7, 2, 1, 12, 0.125f, -0.0625f),
			new ManualQuadrantInput(7, 0xFF, 0, 1, 0.0f, 0.0f),
			new SpotTargetRequest(new double[] {10.25, 68.5, -15.75}, new float[] {0.0f, -0.25f, -1.0f}, 0x01),
			new MapTilesRequest(List.of(
				new MapTileRequestEntry(-2, 3, 0),
				new MapTileRequestEntry(0, -1, 42)
			)),
			new MapTilesRequest(List.of()),
			new StrategicViewCenter(true, -12, 345, 8),
			new StrategicViewCenter(false, 0, 0, 0)
		);

		for (ClientMessage msg : clientCases) {
			byte[] bytes = Sector0Codec.encodeClient(msg);
			assertTrue(bytes.length <= Sector0Limits.MAX_SERVERBOUND_FRAME);
			ClientMessage decoded = Sector0Codec.decodeClient(bytes);
			assertEquals(msg, decoded);
			for (int len = 0; len < bytes.length; len++) {
				byte[] prefix = Arrays.copyOf(bytes, len);
				assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(prefix));
			}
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
			0x8000_00A5_0010_0003L,
			0xFFFF,
			1.0f,
			-0.55f,
			0.75f,
			255,
			40,
			0x8000_00AA_5500_003FL
		);

		List<ServerMessage> serverCases = List.of(
			new VehicleSpawn(
				7,
				"m1a2_sepv3_abrams",
				new double[] {10.0, 64.0, -20.0},
				0.1f, -0.02f, 0.01f, 0.5f, 0.05f, -0.3f, 0.1f,
				2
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
				120.0f,
				0.00018f,
				0.0f,
				0.0f,
				0,
				"apfsds_120_125",
				1.35f
			),
			new ProjectileSpawn(
				100,
				8,
				"m31_227_gmlrs",
				new double[] {10.5, 66.25, -23.0},
				new float[] {0.0f, 24.0f, -18.5f},
				227.0f,
				0.00032f,
				2.8f,
				72.0f,
				1,
				"",
				1.0f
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
					0.25f, NpcPosture.DEAD_TORN_OPEN, 3.14f, 0.75f, 0x06, new float[] {0f, 2.0f, -9.0f}, 65535,
					Sector0Messages.NPC_HELMET_VISUAL_6B47, Sector0Messages.NPC_VEST_VISUAL_6B45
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
			),
			new VehicleCue(
				7,
				VehicleCueKind.CREW_VOICE,
				Optional.of(CrewVoiceKind.TIRE_BLOWN),
				new double[] {12.5, 65.0, -32.25},
				0.90f
			),
			new IndirectSolution(
				7, true, 0, 2, 0.75f, 0.92f, 18.6f, 245.5f, 4.2f, 3.1f, 1.15f,
				Optional.of(new double[] {220.5, 92.0, -410.25}),
				List.of(
					new MrsiRoundPlan(1, 1.0f, 0.0f, 18.6f),
					new MrsiRoundPlan(2, 0.42f, 9.3f, 9.3f)
				),
				18.6f, 28.4f
			),
			new IndirectSolution(
				9, false, 7, 0, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 2.0f,
				Optional.empty(), List.of(), 0.0f, 0.0f
			),
			new TacticalMapSnapshot(
				2400,
				List.of(
					new MapBlip(7, 1, 2, new double[] {10.0, 64.0, -20.0}, 0.25f, 0.0f),
					new MapBlip(9, 2, 1, new double[] {450.0, 64.0, -780.5}, -1.5f, 7.5f)
				),
				List.of(new LaserSpotBlip(101, new double[] {450.25, 65.5, -780.75}, 6.25f))
			),
			new TacticalMapSnapshot(2401, List.of(), List.of()),
			new ProjectileUpdateBatch(List.of(
				new ProjectileUpdateEntry(99, new double[] {150.5, 180.25, -420.75}, new float[] {25.0f, -40.5f, -95.25f}, 2),
				new ProjectileUpdateEntry(100, new double[] {12.0, 75.0, -45.0}, new float[] {0.0f, 35.0f, -60.0f}, 0)
			)),
			new ProjectileUpdateBatch(List.of()),
			new BackblastEvent(7, new double[] {10.0, 66.5, -16.25}, new float[] {0.0f, -0.25f, 1.0f}, 18.0f, 28.0f, 1.0f),
			new SpotFeedback(true, 5.0f, Optional.of(9), Optional.of(new double[] {450.0, 65.5, -780.5})),
			new SpotFeedback(false, 5.0f, Optional.empty(), Optional.empty()),
			new MapTileChunk(-2, 3, 5, 1, 64, new byte[] {0x78, (byte) 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01}),
			new MapTileChunk(0, 0, 0, 2, 64, new byte[0]),
			new BlastWaveEvent(
				new double[] {120.5, 64.0, -300.25}, 11.5f,
				new float[] {0.0f, 0.25f, -1.0f}, 0.75f,
				BlastWaveEvent.SOURCE_CANNON_MUZZLE, 180.0f, 2400
			),
			new BlastWaveEvent(
				new double[] {0.0, -60.0, 0.0}, 45.0f,
				new float[] {0.0f, 1.0f, 0.0f}, 0.0f,
				BlastWaveEvent.SOURCE_EXPLOSION, 750.0f, 0
			),
			new BlastWaveEvent(
				new double[] {-10.0, 66.5, 52.0}, 0.5f,
				new float[] {0.0f, -0.25f, 1.0f}, 1.5f,
				BlastWaveEvent.SOURCE_BACKBLAST, 36.0f, 0xFFFF_FFFF
			)
		);

		for (ServerMessage msg : serverCases) {
			byte[] bytes = Sector0Codec.encodeServer(msg);
			assertTrue(bytes.length <= Sector0Limits.MAX_CLIENTBOUND_FRAME);
			ServerMessage decoded = Sector0Codec.decodeServer(bytes);
			assertEquals(msg, decoded);
		}
		// Roundtrip every CrewVoiceKind (0..17)
		for (CrewVoiceKind voice : CrewVoiceKind.values()) {
			VehicleCue cue = new VehicleCue(7, VehicleCueKind.CREW_VOICE, Optional.of(voice), new double[] {1, 2, 3}, 1.0f);
			assertEquals(cue, Sector0Codec.decodeServer(Sector0Codec.encodeServer(cue)));
		}
	}

	@Test
	void roundTripsNpcFallIdentity() throws Exception {
		var bytes = new byte[81];
		bytes[1] = 2;
		bytes[2] = 0x44;
		bytes[3] = 1;
		bytes[7] = 1;
		bytes[48] = 6;
		bytes[77] = 7;
		bytes[78] = 0x12;
		bytes[79] = 0x34;
		bytes[80] = 3;
		assertArrayEquals(bytes, Sector0Codec.encodeServer(Sector0Codec.decodeServer(bytes)));
		bytes[80] = (byte) (Sector0Messages.MAX_STAGGER_VARIANT + 1); // stagger = 17 (max valid)
		assertArrayEquals(bytes, Sector0Codec.encodeServer(Sector0Codec.decodeServer(bytes)));
		bytes[80] = (byte) (Sector0Messages.MAX_STAGGER_VARIANT + 2);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(bytes));
		bytes[77] = 0;
		bytes[80] = 3;
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(bytes));
		// 0x45 extended AI flags + skin_visual_id
		var v45 = Arrays.copyOf(bytes, 83);
		v45[2] = 0x45;
		v45[77] = 7;
		v45[80] = 3;
		v45[81] = (byte) (Sector0Messages.NPC_AI_EXT_HEALING
			| (Sector0Messages.NPC_AI_EXT_MED_TOURNIQUET << Sector0Messages.NPC_AI_EXT_MED_SHIFT));
		v45[82] = (byte) Sector0Messages.NPC_SKIN_VISUAL_NATO_PMC;
		assertArrayEquals(v45, Sector0Codec.encodeServer(Sector0Codec.decodeServer(v45)));
		v45[82] = (byte) (Sector0Messages.MAX_NPC_SKIN_VISUAL + 1);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(v45));
		// 0x46 v4 mutilation_mask: u16
		var v46 = Arrays.copyOf(v45, 85);
		v46[2] = 0x46;
		v46[82] = (byte) Sector0Messages.NPC_SKIN_VISUAL_NATO_PMC;
		v46[83] = (byte) 0xC5;
		v46[84] = (byte) 0xA1;
		assertArrayEquals(v46, Sector0Codec.encodeServer(Sector0Codec.decodeServer(v46)));
		// Combat vocals (7..=14)
		var bark = new PlayerVocalEvent(0x8000_0007, Sector0Messages.VOCAL_COMBAT_HEALING, 200, new double[] {1, 2, 3});
		assertEquals(bark, Sector0Codec.decodeServer(Sector0Codec.encodeServer(bark)));
	}

	@Test
	void matchesRustGoldenWireBytes() throws Exception {
		assertArrayEquals(
			new byte[] {0x00, 0x02, 0x04},
			Sector0Codec.encodeClient(new SmokeDeploy())
		);

		assertArrayEquals(
			new byte[] {
				0x00, 0x02, // PROTOCOL_VERSION = 2 (BE)
				0x03,       // LrfPing discriminant
				0x01, 0x02, 0x03, 0x04, // vehicle_id (BE)
				0x3F, (byte) 0x80, 0x00, 0x00, // 1.0f (BE)
				(byte) 0xC0, 0x00, 0x00, 0x00, // -2.0f (BE)
				0x3F, 0x00, 0x00, 0x00         // 0.5f (BE)
			},
			Sector0Codec.encodeClient(new LrfPing(0x0102_0304, new float[] {1.0f, -2.0f, 0.5f}))
		);

		assertArrayEquals(
			new byte[] {0x00, 0x02, 0x06, 0x00, 0x00, 0x00, 0x07, 0x01},
			Sector0Codec.encodeClient(new DeployToggle(7, true))
		);

		assertArrayEquals(
			new byte[] {0x00, 0x02, 0x08, 0x00, 0x00, 0x00, 0x07, 0x02},
			Sector0Codec.encodeClient(new IndirectFireOrder(7, 2))
		);

		// StrategicViewCenter (0x20) golden bytes matching Rust
		assertArrayEquals(
			new byte[] {
				0x00, 0x02, // PROTOCOL_VERSION = 2 (BE)
				0x20,       // CLIENT_MSG_STRATEGIC_VIEW_CENTER
				0x01,       // active = true
				(byte) 0xFF, (byte) 0xFF, (byte) 0xFF, (byte) 0xF4, // chunk_x = -12 (BE)
				0x00, 0x00, 0x01, 0x59, // chunk_z = 345 (BE)
				0x08        // radius = 8
			},
			Sector0Codec.encodeClient(new StrategicViewCenter(true, -12, 345, 8))
		);
		assertArrayEquals(
			new byte[] {
				0x00, 0x02, 0x20, 0x00,
				0x00, 0x00, 0x00, 0x00,
				0x00, 0x00, 0x00, 0x00,
				0x00
			},
			Sector0Codec.encodeClient(new StrategicViewCenter(false, 0, 0, 0))
		);

		assertArrayEquals(
			new byte[] {0x00, 0x02, 0x02, 0x11, 0x22, 0x33, 0x44},
			Sector0Codec.encodeServer(new VehicleDespawn(0x1122_3344))
		);

		assertArrayEquals(
			new byte[] {
				0x00, 0x02, // PROTOCOL_VERSION = 2 (BE)
				0x0C,       // SeatOccupancy discriminant
				0x00, 0x00, 0x00, 0x07, // vehicle_id = 7
				0x00, 0x01, // count = 1
				0x00, 0x02, 'r', 'c', // seat_id = "rc"
				0x00, 0x00, 0x01, 0x02 // player_entity_id = 258
			},
			Sector0Codec.encodeServer(new SeatOccupancy(7, List.of(new SeatOccupantEntry("rc", 258))))
		);

		assertArrayEquals(
			new byte[] {0x00, 0x02, 0x0E, 0x01, 0x02, 0x03, 0x04},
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
				0x0012,
				Sector0Messages.NPC_HELMET_VISUAL_6B47,
				Sector0Messages.NPC_VEST_VISUAL_6B45,
				Sector0Messages.NPC_WEAPON_VISUAL_AK12,
				Sector0Messages.NPC_AI_FLAG_CROUCHING | Sector0Messages.NPC_AI_FLAG_AIMING
			)
		)));
		assertEquals(76, npcBatch.length);
		ByteBuffer expectedNpc = ByteBuffer.allocate(76).order(ByteOrder.BIG_ENDIAN);
		expectedNpc.putShort((short) 2);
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
		expectedNpc.put((byte) 1);
		expectedNpc.put((byte) 1);
		expectedNpc.put((byte) 1);
		expectedNpc.put((byte) (Sector0Messages.NPC_AI_FLAG_CROUCHING | Sector0Messages.NPC_AI_FLAG_AIMING));
		assertArrayEquals(expectedNpc.array(), npcBatch);

		// VehicleHitDecal (0x0F) golden bytes matching Rust
		byte[] decalBytes = Sector0Codec.encodeServer(new VehicleHitDecal(
			9, "tu",
			new float[] {1.0f, 2.0f, -3.0f},
			new float[] {0.0f, 0.0f, -1.0f},
			120.0f,
			ImpactKind.RICOCHET,
			new float[] {0.5f, 0.0f, -0.866f},
			VehicleHitDecal.SHELL_STYLE_KINETIC_AP
		));
		ByteBuffer expectedDecal = ByteBuffer.allocate(3 + 4 + 4 + 28 + 1 + 12 + 1).order(ByteOrder.BIG_ENDIAN);
		expectedDecal.putShort((short) 2);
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
		expectedDecal.putFloat(0.5f);
		expectedDecal.putFloat(0.0f);
		expectedDecal.putFloat(-0.866f);
		expectedDecal.put((byte) VehicleHitDecal.SHELL_STYLE_KINETIC_AP);
		assertArrayEquals(expectedDecal.array(), decalBytes);

		// VehicleCue (0x10) EraDetonate golden bytes matching Rust
		byte[] cueEra = Sector0Codec.encodeServer(new VehicleCue(
			7, VehicleCueKind.ERA_DETONATE, Optional.empty(), new double[] {1.0, -2.0, 0.5}, 0.75f
		));
		ByteBuffer expectedEra = ByteBuffer.allocate(3 + 4 + 1 + 24 + 4).order(ByteOrder.BIG_ENDIAN);
		expectedEra.putShort((short) 2);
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
		expectedVoice.putShort((short) 2);
		expectedVoice.put((byte) 0x10);
		expectedVoice.putInt(7);
		expectedVoice.put((byte) 5);
		expectedVoice.put((byte) 8);
		expectedVoice.putDouble(1.0);
		expectedVoice.putDouble(-2.0);
		expectedVoice.putDouble(0.5);
		expectedVoice.putFloat(1.0f);
		assertArrayEquals(expectedVoice.array(), cueVoice);

		// MapTileChunk (0x16) golden bytes matching Rust
		byte[] tileBytes = Sector0Codec.encodeServer(new MapTileChunk(-1, 2, 7, 2, 64, new byte[] {0x78, (byte) 0x9C}));
		ByteBuffer expectedTile = ByteBuffer.allocate(3 + 4 + 4 + 4 + 1 + 1 + 2 + 2).order(ByteOrder.BIG_ENDIAN);
		expectedTile.putShort((short) 2);
		expectedTile.put((byte) 0x16);
		expectedTile.putInt(-1);
		expectedTile.putInt(2);
		expectedTile.putInt(7);
		expectedTile.put((byte) 2);
		expectedTile.put((byte) 64);
		expectedTile.putShort((short) 2);
		expectedTile.put((byte) 0x78);
		expectedTile.put((byte) 0x9C);
		assertArrayEquals(expectedTile.array(), tileBytes);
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

		// Wrong version (including v1 rejection) & unknown discriminant
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(new byte[] {0x00, 0x01, 0x04}));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(new byte[] {0x00, 0x03, 0x04}));
		assertThrows(
			Sector0ProtocolException.class,
			() -> Sector0Codec.decodeServer(new byte[] {0x00, 0x01, 0x02, 0, 0, 0, 1})
		);
		assertThrows(
			Sector0ProtocolException.class,
			() -> Sector0Codec.decodeServer(new byte[] {0x00, 0x00, 0x02, 0, 0, 0, 1})
		);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(new byte[] {0x00, 0x02, (byte) 0xFF}));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(new byte[] {0x00, 0x02, 0x7F}));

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
			0x00, 0x02, 0x09,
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
			0x00, 0x02, 0x0C, 0, 0, 0, 7, 0x00, (byte) (Sector0Codec.MAX_SEAT_OCCUPANTS + 1)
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

		byte[] rawOverNpcs = new byte[] {0x00, 0x02, 0x0D, (byte) (Sector0Limits.MAX_RAGDOLL_NPCS + 1)};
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
		badVoiceTag[8] = 18;
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(badVoiceTag));
	}

	@Test
	void validatesProtocolV2CapsTagsRangesAndNonFiniteFloats() throws Exception {
		// 0x01 VehicleSpawn: team_id > 255
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new VehicleSpawn(
			1, "pzh_2000", new double[3], 0f, 0f, 0f, 0f, 0f, 0f, 0f, 256
		)));

		// 0x03 VehicleState: deployProgress / podReloadProgress out of [0,1] or NaN
		for (float bad : new float[] {-0.01f, 1.01f, Float.NaN, Float.POSITIVE_INFINITY}) {
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new VehicleState(
				1, 1, new double[3], new float[3], 0f, 0f, 0f, 0f, 0f, 0f, 0f, (byte) 0, 0f,
				new float[0], new float[0], 0f, 0f, 0f, 0f, new float[0],
				Optional.empty(), 0f, Optional.empty(), 0, 0, 0, 0, 0, 0, 0, List.of(),
				0, new int[0], new int[0], new int[0], new float[0], 0, 0f, Optional.empty(), 0L,
				0, bad, 0f, 0f, 0, 0
			)));
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new VehicleState(
				1, 1, new double[3], new float[3], 0f, 0f, 0f, 0f, 0f, 0f, 0f, (byte) 0, 0f,
				new float[0], new float[0], 0f, 0f, 0f, 0f, new float[0],
				Optional.empty(), 0f, Optional.empty(), 0, 0, 0, 0, 0, 0, 0, List.of(),
				0, new int[0], new int[0], new int[0], new float[0], 0, 0f, Optional.empty(), 0L,
				0, 0f, 0f, bad, 0, 0
			)));
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new VehicleState(
			1, 1, new double[3], new float[3], 0f, 0f, 0f, 0f, 0f, 0f, 0f, (byte) 0, 0f,
			new float[0], new float[0], 0f, 0f, 0f, 0f, new float[0],
			Optional.empty(), 0f, Optional.empty(), 0, 0, 0, 0, 0, 0, 0, List.of(),
			0, new int[0], new int[0], new int[0], new float[0], 0, 0f, Optional.empty(), 0L,
			0, 0f, Float.NaN, 0f, 0, 0
		)));

		// 0x04 ProjectileSpawn: negative drag/burn/accel, guidanceMode > 2, modelId > 64, renderScale <= 0
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new ProjectileSpawn(
			1, 1, "s", new double[3], new float[3], 155f, -0.001f, 0f, 0f, 0, "", 1f
		)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new ProjectileSpawn(
			1, 1, "s", new double[3], new float[3], 155f, 0f, -0.1f, 0f, 0, "", 1f
		)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new ProjectileSpawn(
			1, 1, "s", new double[3], new float[3], 155f, 0f, 0f, -1f, 0, "", 1f
		)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new ProjectileSpawn(
			1, 1, "s", new double[3], new float[3], 155f, 0f, 0f, 0f, 3, "", 1f
		)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new ProjectileSpawn(
			1, 1, "s", new double[3], new float[3], 155f, 0f, 0f, 0f, 0,
			"x".repeat(Sector0Limits.MAX_ORDNANCE_ID_LEN + 1), 1f
		)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new ProjectileSpawn(
			1, 1, "s", new double[3], new float[3], 155f, 0f, 0f, 0f, 0, "", 0.0f
		)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new ProjectileSpawn(
			1, 1, "s", new double[3], new float[3], 155f, 0f, 0f, 0f, 0, "", Float.NaN
		)));

		// 0x07 IndirectAimRequest: mode > 4, arc > 1, chargeIndex = 8, mrsiRounds > 4, zoneRadiusM < 0, extraTargets > 6, NaN
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new IndirectAimRequest(
			1, 5, 0, 0, 0, 1, 0f, new double[3], Optional.empty(), List.of()
		)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new IndirectAimRequest(
			1, 0, 2, 0, 0, 1, 0f, new double[3], Optional.empty(), List.of()
		)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new IndirectAimRequest(
			1, 0, 0, 8, 0, 1, 0f, new double[3], Optional.empty(), List.of()
		)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new IndirectAimRequest(
			1, 0, 0, 0, Sector0Limits.MAX_MRSI_ROUNDS + 1, 1, 0f, new double[3], Optional.empty(), List.of()
		)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new IndirectAimRequest(
			1, 0, 0, 0, 0, 1, -1.0f, new double[3], Optional.empty(), List.of()
		)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new IndirectAimRequest(
			1, 0, 0, 0, 0, 1, Float.NaN, new double[3], Optional.empty(), List.of()
		)));
		List<double[]> overTargets = new ArrayList<>();
		for (int i = 0; i < Sector0Limits.MAX_EXTRA_TARGETS + 1; i++) {
			overTargets.add(new double[] {i, 64.0, -100.0});
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new IndirectAimRequest(
			1, 4, 0, 0xFF, 0, 6, 0f, new double[3], Optional.empty(), overTargets
		)));
		// Raw decode cap rejection for extra_targets = MAX_EXTRA_TARGETS + 1
		byte[] validAim = Sector0Codec.encodeClient(new IndirectAimRequest(
			1, 0, 0, 0, 0, 1, 0f, new double[3], Optional.empty(), List.of()
		));
		byte[] rawOverExtra = validAim.clone();
		rawOverExtra[rawOverExtra.length - 1] = (byte) (Sector0Limits.MAX_EXTRA_TARGETS + 1);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(rawOverExtra));

		// 0x08 IndirectFireOrder: action > 2
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new IndirectFireOrder(1, 3)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(new byte[] {0x00, 0x02, 0x08, 0, 0, 0, 1, 3}));

		// 0x09 ManualQuadrantInput: invalid chargeIndex, arc, NaN
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new ManualQuadrantInput(1, 9, 0, 1, 0f, 0f)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new ManualQuadrantInput(1, 0, 2, 1, 0f, 0f)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new ManualQuadrantInput(1, 0, 0, 1, Float.NaN, 0f)));

		// 0x0A SpotTargetRequest: NaN lookDir
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new SpotTargetRequest(new double[3], new float[] {0f, Float.NaN, -1f}, 0)
		));

		// 0x0B MapTilesRequest: tiles > MAX_MAP_TILE_REQUESTS (encode + decode)
		List<MapTileRequestEntry> overTileReqs = new ArrayList<>();
		for (int i = 0; i < Sector0Limits.MAX_MAP_TILE_REQUESTS + 1; i++) {
			overTileReqs.add(new MapTileRequestEntry(i, 0, 0));
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new MapTilesRequest(overTileReqs)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(
			new byte[] {0x00, 0x02, 0x0B, (byte) (Sector0Limits.MAX_MAP_TILE_REQUESTS + 1)}
		));

		// 0x20 StrategicViewCenter: invalid bool tag and out-of-range u8 radius
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(new byte[] {
			0x00, 0x02, 0x20, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 8
		}));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new StrategicViewCenter(true, 0, 0, -1)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new StrategicViewCenter(true, 0, 0, 256)));

		// 0x11 IndirectSolution: rejectReason > 7, mrsiSchedule > MAX_MRSI_ROUNDS, NaN
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new IndirectSolution(
			1, false, 8, 0, 0f, 0f, 0f, 0f, 0f, 0f, 1f, Optional.empty(), List.of(), 0f, 0f
		)));
		List<MrsiRoundPlan> overMrsi = new ArrayList<>();
		for (int i = 0; i < Sector0Limits.MAX_MRSI_ROUNDS + 1; i++) {
			overMrsi.add(new MrsiRoundPlan(0, 0.5f, i * 3.0f, 10.0f));
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new IndirectSolution(
			1, true, 0, 0, 0f, 0f, 10f, 100f, 1f, 1f, 1f, Optional.empty(), overMrsi, 10f, 10f
		)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new IndirectSolution(
			1, true, 0, 0, Float.NaN, 0f, 10f, 100f, 1f, 1f, 1f, Optional.empty(), List.of(), 10f, 10f
		)));

		// 0x12 TacticalMapSnapshot: blips > MAX_MAP_BLIPS, laserSpots > MAX_LASER_SPOTS (encode + decode)
		List<MapBlip> overBlips = new ArrayList<>();
		for (int i = 0; i < Sector0Limits.MAX_MAP_BLIPS + 1; i++) {
			overBlips.add(new MapBlip(i, 1, 0, new double[3], 0f, 0f));
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new TacticalMapSnapshot(1, overBlips, List.of())
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(
			new byte[] {0x00, 0x02, 0x12, 0, 0, 0, 1, (byte) (Sector0Limits.MAX_MAP_BLIPS + 1)}
		));
		List<LaserSpotBlip> overLasers = new ArrayList<>();
		for (int i = 0; i < Sector0Limits.MAX_LASER_SPOTS + 1; i++) {
			overLasers.add(new LaserSpotBlip(i, new double[3], 5.0f));
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new TacticalMapSnapshot(1, List.of(), overLasers)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(
			new byte[] {0x00, 0x02, 0x12, 0, 0, 0, 1, 0, (byte) (Sector0Limits.MAX_LASER_SPOTS + 1)}
		));

		// 0x13 ProjectileUpdateBatch: updates > MAX_GUIDED_UPDATES, flightPhase > 2, NaN
		List<ProjectileUpdateEntry> overUpdates = new ArrayList<>();
		for (int i = 0; i < Sector0Limits.MAX_GUIDED_UPDATES + 1; i++) {
			overUpdates.add(new ProjectileUpdateEntry(i, new double[3], new float[3], 0));
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new ProjectileUpdateBatch(overUpdates)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(
			new byte[] {0x00, 0x02, 0x13, (byte) (Sector0Limits.MAX_GUIDED_UPDATES + 1)}
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new ProjectileUpdateBatch(List.of(
			new ProjectileUpdateEntry(1, new double[3], new float[3], 3)
		))));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new ProjectileUpdateBatch(List.of(
			new ProjectileUpdateEntry(1, new double[] {Double.NaN, 0, 0}, new float[3], 0)
		))));

		// 0x14 BackblastEvent: NaN
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new BackblastEvent(1, new double[3], new float[3], Float.POSITIVE_INFINITY, 25f, 1f)
		));

		// 0x15 SpotFeedback: negative/NaN cooldownS
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new SpotFeedback(false, -0.1f, Optional.empty(), Optional.empty())
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new SpotFeedback(true, Float.NaN, Optional.of(1), Optional.empty())
		));

		// 0x16 MapTileChunk: zlibPayload > MAX_MAP_TILE_BYTES (encode + decode)
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new MapTileChunk(0, 0, 1, 2, 64, new byte[Sector0Limits.MAX_MAP_TILE_BYTES + 1])
		));
		int overTileBytes = Sector0Limits.MAX_MAP_TILE_BYTES + 1;
		ByteBuffer rawOverTile = ByteBuffer.allocate(3 + 4 + 4 + 4 + 1 + 1 + 2).order(ByteOrder.BIG_ENDIAN);
		rawOverTile.putShort((short) 2).put((byte) 0x16).putInt(0).putInt(0).putInt(1)
			.put((byte) 2).put((byte) 64).putShort((short) overTileBytes);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(rawOverTile.array()));

		// 0x1B BlastWaveEvent: finite floats, non-negative tnt/directivity/maxRadius, sourceKind 0..=5, truncation
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new BlastWaveEvent(new double[] {Double.NaN, 0, 0}, 10f, new float[] {0, 0, -1}, 0f, 0, 100f, 1)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new BlastWaveEvent(new double[3], -1f, new float[] {0, 0, -1}, 0f, 0, 100f, 1)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new BlastWaveEvent(new double[3], 10f, new float[] {0, Float.POSITIVE_INFINITY, 0}, 0f, 0, 100f, 1)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new BlastWaveEvent(new double[3], 10f, new float[] {0, 0, -1}, -0.1f, 0, 100f, 1)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new BlastWaveEvent(new double[3], 10f, new float[] {0, 0, -1}, 0f, 6, 100f, 1)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new BlastWaveEvent(new double[3], 10f, new float[] {0, 0, -1}, 0f, -1, 100f, 1)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new BlastWaveEvent(new double[3], 10f, new float[] {0, 0, -1}, 0f, 0, Float.NaN, 1)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new BlastWaveEvent(new double[3], 10f, new float[] {0, 0, -1}, 0f, 0, -5f, 1)
		));
		byte[] validBlast = Sector0Codec.encodeServer(
			new BlastWaveEvent(new double[] {10, 64, -20}, 11.5f, new float[] {0, 0, -1}, 0f, 0, 180f, 120)
		);
		assertEquals(56, validBlast.length);
		for (int len = 0; len < validBlast.length; len++) {
			byte[] prefix = Arrays.copyOf(validBlast, len);
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(prefix));
		}
		byte[] badBlastKind = validBlast.clone();
		badBlastKind[47] = 6;
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(badBlastKind));
		byte[] badBlastTnt = validBlast.clone();
		ByteBuffer.wrap(badBlastTnt, 27, 4).order(ByteOrder.BIG_ENDIAN).putFloat(Float.POSITIVE_INFINITY);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(badBlastTnt));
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

	@Test
	void matchesAllFifteenRustProtocolV2GoldenHexVectors() throws Exception {
		HexFormat hex = HexFormat.of();

		// 6 Client messages (0x06..0x0B)
		record ClientVector(String name, ClientMessage msg, String expectedHex) {}
		List<ClientVector> clientVectors = List.of(
			new ClientVector(
				"client_0x06_deploy_toggle",
				new DeployToggle(7, true),
				"0002060000000701"
			),
			new ClientVector(
				"client_0x07_indirect_aim_request",
				new IndirectAimRequest(
					7, 4, 1, 0xFF, 3, 6, 45.0f,
					new double[] {500.0, 64.0, -800.5},
					Optional.of(new double[] {620.0, 64.0, -850.0}),
					List.of(
						new double[] {510.25, 65.0, -810.5},
						new double[] {520.5, 66.0, -820.75}
					)
				),
				"000207000000070401ff030642340000407f4000000000004050000000000000c0890400000000000140836000000000004050000000000000c08a90000000000002407fe400000000004050400000000000c08954000000000040804400000000004050800000000000c089a60000000000"
			),
			new ClientVector(
				"client_0x08_indirect_fire_order",
				new IndirectFireOrder(7, 0),
				"0002080000000700"
			),
			new ClientVector(
				"client_0x09_manual_quadrant_input",
				new ManualQuadrantInput(7, 2, 1, 12, 0.125f, -0.0625f),
				"0002090000000702010c3e000000bd800000"
			),
			new ClientVector(
				"client_0x0A_spot_target_request",
				new SpotTargetRequest(
					new double[] {10.25, 68.5, -15.75},
					new float[] {0.0f, -0.25f, -1.0f},
					0x01
				),
				"00020a40248000000000004051200000000000c02f80000000000000000000be800000bf80000001"
			),
			new ClientVector(
				"client_0x0B_map_tiles_request",
				new MapTilesRequest(List.of(
					new MapTileRequestEntry(-2, 3, 0),
					new MapTileRequestEntry(0, -1, 42)
				)),
				"00020b02fffffffe000000030000000000000000ffffffff0000002a"
			)
		);

		for (ClientVector v : clientVectors) {
			byte[] encoded = Sector0Codec.encodeClient(v.msg());
			assertEquals(v.expectedHex().length() / 2, encoded.length, v.name() + " byte length");
			assertEquals(v.expectedHex(), hex.formatHex(encoded), v.name() + " encode parity");
			assertEquals(v.msg(), Sector0Codec.decodeClient(hex.parseHex(v.expectedHex())), v.name() + " decode parity");
		}

		// 9 Server messages (0x01, 0x03, 0x04, 0x11..0x16)
		record ServerVector(String name, ServerMessage msg, String expectedHex) {}
		List<ServerVector> serverVectors = List.of(
			new ServerVector(
				"server_0x01_vehicle_spawn",
				new VehicleSpawn(
					7, "pzh_2000",
					new double[] {10.5, 64.0, -20.25},
					0.5f, -0.25f, 0.125f, 1.0f, 0.75f, -0.5f, 0.25f, 1
				),
				"000201000000070008707a685f3230303040250000000000004050000000000000c0344000000000003f000000be8000003e0000003f8000003f400000bf0000003e80000001"
			),
			new ServerVector(
				"server_0x03_vehicle_state",
				new VehicleState(
					7, 1200,
					new double[] {100.5, 64.0, -250.25},
					new float[] {8.5f, 0.0f, -12.25f},
					0.5f, -0.25f, 0.125f,
					1.25f, 0.5f, -0.5f, 0.25f,
					(byte) 3, 1800.0f,
					new float[] {-0.25f, 0.0f},
					new float[] {-0.125f, 0.125f},
					12.5f, 13.0f, 0.0625f, 0.125f,
					new float[] {0.25f},
					Optional.of(1200.5f),
					0.75f,
					Optional.empty(),
					Sector0Flags.FLAG_HEADLIGHTS | Sector0Flags.FLAG_ESS_ACTIVE,
					1, 30, 10, 8, 2, 0x0F,
					List.of(new ModuleStatusEntry("fcc", 1.0f, false)),
					0,
					new int[] {20, 10},
					new int[] {100},
					new int[] {500},
					new float[] {0.5f},
					0x0000_0005,
					0.25f,
					Optional.of(1200.0f),
					0x0000_0000_0000_00A5L,
					Sector0Flags.EXT_FLAG_DEPLOYED | Sector0Flags.EXT_FLAG_MRSI_ACTIVE,
					1.0f, -0.25f, 0.5f, 2, 3,
					0x0000_00FF_0000_003FL
				),
				"00020300000007000004b040592000000000004050000000000000c06f4800000000004108000000000000c14400003f000000be8000003e0000003fa000003f000000bf0000003e8000000344e100000002be800000000000000002be0000003e00000041480000415000003d8000003e00000000013e80000001449610003f40000000040101001e000a08020f000100036663633f800000000000020014000a00010064000101f400013f000000000000053e800000014496000000000000000000a500123f800000be8000003f0000000203000000ff0000003f"
			),
			new ServerVector(
				"server_0x04_projectile_spawn",
				new ProjectileSpawn(
					99, 7, "m31_227_gmlrs",
					new double[] {10.5, 66.25, -23.0},
					new float[] {0.0f, 24.0f, -18.5f},
					227.0f, 0.0005f, 2.75f, 72.0f, 1,
					"rocket_227_gmlrs", 1.0f
				),
				"0002040000006300000007000d6d33315f3232375f676d6c727340250000000000004050900000000000c0370000000000000000000041c00000c1940000436300003a03126f4030000042900000010010726f636b65745f3232375f676d6c72733f800000"
			),
			new ServerVector(
				"server_0x11_indirect_solution",
				new IndirectSolution(
					7, true, 0, 1, 0.5f, 1.0f, 18.5f, 245.25f, 8.5f, 4.25f, 1.25f,
					Optional.of(new double[] {200.5, 92.0, -350.0}),
					List.of(
						new MrsiRoundPlan(1, 1.0f, 0.0f, 18.5f),
						new MrsiRoundPlan(2, 0.25f, 9.25f, 9.25f)
					),
					18.5f, 19.0f
				),
				"000211000000070100013f0000003f800000419400004375400041080000408800003fa000000140691000000000004057000000000000c075e0000000000002013f8000000000000041940000023e80000041140000411400004194000041980000"
			),
			new ServerVector(
				"server_0x12_tactical_map_snapshot",
				new TacticalMapSnapshot(
					2400,
					List.of(
						new MapBlip(7, 1, 2, new double[] {10.5, 64.0, -20.25}, 0.5f, 0.0f),
						new MapBlip(9, 2, 1, new double[] {450.0, 64.0, -780.5}, -1.5f, 7.5f)
					),
					List.of(
						new LaserSpotBlip(101, new double[] {450.25, 65.5, -780.75}, 6.25f)
					)
				),
				"000212000009600200000007010240250000000000004050000000000000c0344000000000003f00000000000000000000090201407c2000000000004050000000000000c088640000000000bfc0000040f000000100000065407c2400000000004050600000000000c08866000000000040c80000"
			),
			new ServerVector(
				"server_0x13_projectile_update_batch",
				new ProjectileUpdateBatch(List.of(
					new ProjectileUpdateEntry(
						99,
						new double[] {150.5, 180.25, -420.75},
						new float[] {25.0f, -40.5f, -95.25f},
						2
					)
				)),
				"00021301000000634062d000000000004066880000000000c07a4c000000000041c80000c2220000c2be800002"
			),
			new ServerVector(
				"server_0x14_backblast_event",
				new BackblastEvent(
					7,
					new double[] {10.0, 66.5, -16.25},
					new float[] {0.0f, -0.25f, 1.0f},
					18.0f, 28.0f, 1.0f
				),
				"0002140000000740240000000000004050a00000000000c03040000000000000000000be8000003f8000004190000041e000003f800000"
			),
			new ServerVector(
				"server_0x15_spot_feedback",
				new SpotFeedback(
					true, 5.0f,
					Optional.of(9),
					Optional.of(new double[] {450.0, 65.5, -780.5})
				),
				"0002150140a00000010000000901407c2000000000004050600000000000c088640000000000"
			),
			new ServerVector(
				"server_0x16_map_tile_chunk",
				new MapTileChunk(
					-2, 3, 5, 1, 64,
					new byte[] {0x78, (byte) 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01}
				),
				"000216fffffffe000000030000000501400008789c030000000001"
			),
			new ServerVector(
				"server_0x1B_blast_wave_event",
				new BlastWaveEvent(
					new double[] {120.5, 64.0, -300.25},
					11.5f,
					new float[] {0.0f, 0.25f, -1.0f},
					0.75f,
					BlastWaveEvent.SOURCE_CANNON_MUZZLE,
					180.0f,
					2400
				),
				"00021b405e2000000000004050000000000000c072c4000000000041380000000000003e800000bf8000003f400000014334000000000960"
			)
		);

		assertEquals(16, clientVectors.size() + serverVectors.size());
		for (ServerVector v : serverVectors) {
			byte[] encoded = Sector0Codec.encodeServer(v.msg());
			assertEquals(v.expectedHex().length() / 2, encoded.length, v.name() + " byte length");
			assertEquals(v.expectedHex(), hex.formatHex(encoded), v.name() + " encode parity");
			assertEquals(v.msg(), Sector0Codec.decodeServer(hex.parseHex(v.expectedHex())), v.name() + " decode parity");
		}
	}

	@Test
	void roundtripsAndMatchesRustGoldenHexForRadioAndEwMessages() throws Exception {
		HexFormat hex = HexFormat.of();

		record ClientVector(String name, ClientMessage msg, String expectedHex) {}
		List<ClientVector> clientVectors = List.of(
			new ClientVector(
				"client_0x15_radio_device_control",
				new RadioDeviceControl(1, 7, true, 88_000, 0.75f, true, false),
				"000215010000000701000157c03f4000000100"
			),
			new ClientVector(
				"client_0x16_radio_ptt_state",
				new RadioPttState(true),
				"00021601"
			),
			new ClientVector(
				"client_0x17_ew_jammer_config",
				new EwJammerConfig(42, true, 1, 88_000, 500),
				"0002170000002a0101000157c001f4"
			),
			new ClientVector(
				"client_0x18_ew_jammer_mount_action",
				new EwJammerMountAction(
					0, 9, 7,
					new double[] {10.5, 64.0, -20.25},
					new float[] {0.0f, -0.25f, -1.0f}
				),
				"00021800000000090000000740250000000000004050000000000000c03440000000000000000000be800000bf800000"
			),
			new ClientVector(
				"client_0x19_radio_udp_auth_request",
				new RadioUdpAuthRequest(0x1234_5678),
				"00021912345678"
			)
		);

		for (ClientVector v : clientVectors) {
			byte[] encoded = Sector0Codec.encodeClient(v.msg());
			assertTrue(encoded.length <= Sector0Limits.MAX_SERVERBOUND_FRAME);
			assertEquals(v.expectedHex(), hex.formatHex(encoded), v.name() + " encode parity");
			assertEquals(v.msg(), Sector0Codec.decodeClient(hex.parseHex(v.expectedHex())), v.name() + " decode parity");
			for (int len = 0; len < encoded.length; len++) {
				byte[] prefix = Arrays.copyOf(encoded, len);
				assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(prefix));
			}
		}

		record ServerVector(String name, ServerMessage msg, String expectedHex) {}
		List<ServerVector> serverVectors = List.of(
			new ServerVector(
				"server_0x21_radio_udp_session",
				new RadioUdpSession(25565, 0x0102_0304_0506_0708L, 16_000, 40),
				"00022163dd01020304050607083e8028"
			),
			new ServerVector(
				"server_0x22_radio_state_sync",
				new RadioStateSync(
					true, true, 47_300, 0.5f, true, false, false,
					List.of(new VehicleRadioVisual(7, true, 88_000, 0.75f, true)),
					List.of(new PeerRadioVisual(101, true, true, 200, true, false))
				),
				"00022201010000b8c43f000000010000010000000701000157c03f4000000101000000650101c80100"
			),
			new ServerVector(
				"server_0x23_radio_spectrum_snapshot",
				new RadioSpectrumSnapshot(
					1, 0.75f, 0.125f, 0.25f, 1,
					List.of(new SpectrumPeak(88_000, 220, 1)),
					List.of(new JammedBand(88_000, 500, 180))
				),
				"000223013f4000003e0000003e8000000101000157c0dc0101000157c001f4b4"
			),
			new ServerVector(
				"server_0x24_radio_scan_result",
				new RadioScanResult(0, 1, 88_000),
				"0002240001000157c0"
			),
			new ServerVector(
				"server_0x25_ew_jammer_radio_sync",
				new EwJammerRadioSync(List.of(new EwJammerEntry(
					3, 101, 1, 2, true, 1, 88_000, 500,
					new double[] {10.5, 64.0, -20.25}, 0.5f, 7, "cab",
					new float[] {0.0f, 1.5f, -0.5f},
					new float[] {0.0f, 1.0f, 0.0f},
					350.0f, -1.0f, 0.75f, false
				))),
				"00022501000000030000006501020101000157c001f440250000000000004050000000000000c0344000000000003f000000000000070003636162000000003fc00000bf000000000000003f8000000000000043af0000bf8000003f40000000"
			)
		);

		for (ServerVector v : serverVectors) {
			byte[] encoded = Sector0Codec.encodeServer(v.msg());
			assertTrue(encoded.length <= Sector0Limits.MAX_CLIENTBOUND_FRAME);
			assertEquals(v.expectedHex(), hex.formatHex(encoded), v.name() + " encode parity");
			assertEquals(v.msg(), Sector0Codec.decodeServer(hex.parseHex(v.expectedHex())), v.name() + " decode parity");
			for (int len = 0; len < encoded.length; len++) {
				byte[] prefix = Arrays.copyOf(encoded, len);
				assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(prefix));
			}
		}
	}

	@Test
	void validatesRadioEwBoundsTagsFloatsCapsAndReservedUavGaps() throws Exception {
		// Remaining unallocated discriminant slots must be rejected
		for (int gap = 0x1A; gap <= 0x1F; gap++) {
			int g = gap;
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(new byte[] {0x00, 0x02, (byte) g}));
		}
		// 0x27 through 0x2D are allocated but cannot be sent without their payload.
		for (int gap = 0x27; gap <= 0x2F; gap++) {
			int g = gap;
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(new byte[] {0x00, 0x02, (byte) g}));
		}

		// RadioDeviceControl (0x15)
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new RadioDeviceControl(2, 0, true, 88_000, 0.5f, false, false)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new RadioDeviceControl(0, 0, true, 29_999, 0.5f, false, false)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new RadioDeviceControl(0, 0, true, 108_001, 0.5f, false, false)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new RadioDeviceControl(0, 0, true, 88_000, Float.NaN, false, false)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new RadioDeviceControl(0, 0, true, 88_000, 1.01f, false, false)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new RadioDeviceControl(0, 0, true, 88_000, -0.01f, false, false)
		));

		byte[] validCtrl = Sector0Codec.encodeClient(new RadioDeviceControl(0, 0, true, 88_000, 0.5f, false, false));
		byte[] badCtrlVol = validCtrl.clone();
		ByteBuffer.wrap(badCtrlVol, 13, 4).order(ByteOrder.BIG_ENDIAN).putFloat(Float.NaN);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(badCtrlVol));
		byte[] badCtrlFreq = validCtrl.clone();
		ByteBuffer.wrap(badCtrlFreq, 9, 4).order(ByteOrder.BIG_ENDIAN).putInt(29_999);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(badCtrlFreq));

		// EwJammerConfig (0x17)
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new EwJammerConfig(0, true, 3, 88_000, 500)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new EwJammerConfig(0, true, 1, 29_999, 500)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new EwJammerConfig(0, true, 1, 88_000, 24_001)
		));

		// EwJammerMountAction (0x18)
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new EwJammerMountAction(4, 0, 0, new double[3], new float[] {0f, 0f, -1f})
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new EwJammerMountAction(0, 0, 0, new double[] {Double.NaN, 0, 0}, new float[] {0f, 0f, -1f})
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new EwJammerMountAction(0, 0, 0, new double[3], new float[] {0f, Float.POSITIVE_INFINITY, 0f})
		));

		// RadioUdpSession (0x21)
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new RadioUdpSession(25565, 1L, 0, 40)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new RadioUdpSession(25565, 1L, 16_000, 0)
		));

		// RadioStateSync (0x22)
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new RadioStateSync(true, true, 108_001, 0.5f, false, false, false, List.of(), List.of())
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new RadioStateSync(true, true, 88_000, 1.5f, false, false, false, List.of(), List.of())
		));
		List<VehicleRadioVisual> overVeh = new ArrayList<>();
		for (int i = 0; i < Sector0Limits.MAX_NEARBY_VEHICLE_RADIOS + 1; i++) {
			overVeh.add(new VehicleRadioVisual(i, true, 88_000, 0.5f, false));
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new RadioStateSync(false, false, 88_000, 0.5f, false, false, false, overVeh, List.of())
		));
		List<PeerRadioVisual> overPeers = new ArrayList<>();
		for (int i = 0; i < Sector0Limits.MAX_PEER_RADIO_VISUALS + 1; i++) {
			overPeers.add(new PeerRadioVisual(i, true, true, 128, false, false));
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new RadioStateSync(false, false, 88_000, 0.5f, false, false, false, List.of(), overPeers)
		));

		// RadioSpectrumSnapshot (0x23)
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new RadioSpectrumSnapshot(3, 0.5f, 0f, 0f, 0, List.of(), List.of())
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new RadioSpectrumSnapshot(0, Float.NaN, 0f, 0f, 0, List.of(), List.of())
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new RadioSpectrumSnapshot(0, 0.5f, 0f, 1.1f, 0, List.of(), List.of())
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new RadioSpectrumSnapshot(0, 0.5f, 0f, 0f, 3, List.of(), List.of())
		));
		List<SpectrumPeak> overPeaks = new ArrayList<>();
		for (int i = 0; i < Sector0Limits.MAX_SPECTRUM_PEAKS + 1; i++) {
			overPeaks.add(new SpectrumPeak(88_000, 100, 1));
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new RadioSpectrumSnapshot(1, 0.5f, 0f, 0f, 1, overPeaks, List.of())
		));
		byte[] validSpec = Sector0Codec.encodeServer(
			new RadioSpectrumSnapshot(1, 0.5f, 0f, 0f, 1, List.of(), List.of())
		);
		byte[] rawOverPeaks = validSpec.clone();
		rawOverPeaks[rawOverPeaks.length - 2] = (byte) (Sector0Limits.MAX_SPECTRUM_PEAKS + 1);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(rawOverPeaks));
		List<JammedBand> overBands = new ArrayList<>();
		for (int i = 0; i < Sector0Limits.MAX_JAMMED_BANDS + 1; i++) {
			overBands.add(new JammedBand(88_000, 500, 200));
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new RadioSpectrumSnapshot(1, 0.5f, 0f, 0f, 1, List.of(), overBands)
		));

		// RadioScanResult (0x24)
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new RadioScanResult(2, 0, 88_000)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new RadioScanResult(0, 3, 88_000)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new RadioScanResult(0, 0, 29_999)));

		// EwJammerRadioSync (0x25)
		EwJammerEntry validJammer = new EwJammerEntry(
			1, 2, 1, 2, true, 1, 88_000, 500,
			new double[3], 0f, 7, "cab", new float[3], new float[] {0f, 1f, 0f},
			350f, -1f, 1f, false
		);
		List<EwJammerEntry> overJammers = new ArrayList<>();
		for (int i = 0; i < Sector0Limits.MAX_RADIO_JAMMERS + 1; i++) {
			overJammers.add(validJammer);
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new EwJammerRadioSync(overJammers)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(
			new byte[] {0x00, 0x02, 0x25, (byte) (Sector0Limits.MAX_RADIO_JAMMERS + 1)}
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new EwJammerRadioSync(List.of(
			new EwJammerEntry(
				1, 2, 1, 2, true, 1, 88_000, 500,
				new double[3], 0f, 7, "x".repeat(65), new float[3], new float[] {0f, 1f, 0f},
				350f, -1f, 1f, false
			)
		))));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new EwJammerRadioSync(List.of(
			new EwJammerEntry(
				1, 2, 1, 2, true, 1, 88_000, 500,
				new double[3], 0f, 7, "cab", new float[3], new float[] {0f, 1f, 0f},
				350f, 1.05f, 1f, false
			)
		))));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new EwJammerRadioSync(List.of(
			new EwJammerEntry(
				1, 2, 1, 2, true, 1, 88_000, 500,
				new double[3], 0f, 7, "cab", new float[3], new float[] {0f, 1f, 0f},
				350f, Float.NaN, 1f, false
			)
		))));
	}

	@Test
	void projectileImpactAndVehicleHitDecalExtendedFieldsRoundtripAndValidate() throws Exception {
		ProjectileImpact impact = new ProjectileImpact(
			707,
			new double[] {12.5, -60.0, -140.25},
			new float[] {0.0f, 1.0f, 0.0f},
			ImpactKind.TERRAIN_BLAST,
			Optional.empty(),
			new float[] {0.0f, -0.7f, -0.714f},
			155.0f,
			11.3f
		);
		byte[] impactBytes = Sector0Codec.encodeServer(impact);
		assertEquals(impact, Sector0Codec.decodeServer(impactBytes));
		for (int len = 0; len < impactBytes.length; len++) {
			byte[] prefix = Arrays.copyOf(impactBytes, len);
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(prefix));
		}

		VehicleHitDecal decal = new VehicleHitDecal(
			14,
			"turret",
			new float[] {0.5f, 1.2f, -0.8f},
			new float[] {0.0f, 0.3f, -0.95f},
			120.0f,
			ImpactKind.RICOCHET,
			new float[] {0.2f, -0.1f, -0.97f},
			VehicleHitDecal.SHELL_STYLE_HEAT
		);
		byte[] decalBytes = Sector0Codec.encodeServer(decal);
		assertEquals(decal, Sector0Codec.decodeServer(decalBytes));

		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new ProjectileImpact(
			1, new double[3], new float[] {0f, 1f, 0f}, ImpactKind.TERRAIN_BLAST, Optional.empty(),
			new float[] {Float.NaN, -1f, 0f}, 155f, 11.3f
		)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new ProjectileImpact(
			1, new double[3], new float[] {0f, 1f, 0f}, ImpactKind.TERRAIN_BLAST, Optional.empty(),
			new float[] {0f, -1f, 0f}, -1f, 11.3f
		)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new ProjectileImpact(
			1, new double[3], new float[] {0f, 1f, 0f}, ImpactKind.TERRAIN_BLAST, Optional.empty(),
			new float[] {0f, -1f, 0f}, 155f, -0.5f
		)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new VehicleHitDecal(
			1, "hull", new float[3], new float[] {0f, 1f, 0f}, 120f, ImpactKind.RICOCHET,
			new float[] {Float.POSITIVE_INFINITY, 0f, -1f}, VehicleHitDecal.SHELL_STYLE_KINETIC_AP
		)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new VehicleHitDecal(
			1, "hull", new float[3], new float[] {0f, 1f, 0f}, 120f, ImpactKind.RICOCHET,
			new float[] {0f, 0f, -1f}, 4
		)));

		// Raw mutated-wire decode rejections (verifies decoder-side bounds independently of encoder).
		byte[] badNanDir = Arrays.copyOf(impactBytes, impactBytes.length);
		java.nio.ByteBuffer.wrap(badNanDir, badNanDir.length - 20, 4).putFloat(Float.NaN);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(badNanDir));

		byte[] badNegCal = Arrays.copyOf(impactBytes, impactBytes.length);
		java.nio.ByteBuffer.wrap(badNegCal, badNegCal.length - 8, 4).putFloat(-1.0f);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(badNegCal));

		byte[] badNegTnt = Arrays.copyOf(impactBytes, impactBytes.length);
		java.nio.ByteBuffer.wrap(badNegTnt, badNegTnt.length - 4, 4).putFloat(-0.5f);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(badNegTnt));

		byte[] badInfLocalDir = Arrays.copyOf(decalBytes, decalBytes.length);
		java.nio.ByteBuffer.wrap(badInfLocalDir, badInfLocalDir.length - 13, 4).putFloat(Float.POSITIVE_INFINITY);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(badInfLocalDir));

		byte[] badStyle = Arrays.copyOf(decalBytes, decalBytes.length);
		badStyle[badStyle.length - 1] = 4;
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(badStyle));

		// Cross-language golden hex vectors mirrored verbatim in crates/sector0_protocol/tests/wire_roundtrip.rs.
		HexFormat hex = HexFormat.of();
		ProjectileImpact goldenImpact = new ProjectileImpact(
			707,
			new double[] {12.5, -60.0, -140.25},
			new float[] {0.0f, 1.0f, 0.0f},
			ImpactKind.TERRAIN_BLAST,
			Optional.empty(),
			new float[] {0.0f, -0.5f, -0.8660254f},
			155.0f,
			11.25f
		);
		String goldenImpactHex = "000205000002c34029000000000000c04e000000000000c061880000000000000000003f80000000000000050000000000bf000000bf5db3d7431b000041340000";
		assertEquals(goldenImpactHex, hex.formatHex(Sector0Codec.encodeServer(goldenImpact)), "0x05 golden hex parity");
		assertEquals(goldenImpact, Sector0Codec.decodeServer(hex.parseHex(goldenImpactHex)));

		VehicleHitDecal goldenDecal = new VehicleHitDecal(
			14,
			"turret",
			new float[] {0.5f, 1.25f, -0.75f},
			new float[] {0.0f, 0.5f, -0.8660254f},
			120.0f,
			ImpactKind.RICOCHET,
			new float[] {0.25f, -0.125f, -0.9609375f},
			VehicleHitDecal.SHELL_STYLE_HEAT
		);
		String goldenDecalHex = "00020f0000000e00067475727265743f0000003fa00000bf400000000000003f000000bf5db3d742f00000013e800000be000000bf76000001";
		assertEquals(goldenDecalHex, hex.formatHex(Sector0Codec.encodeServer(goldenDecal)), "0x0F golden hex parity");
		assertEquals(goldenDecal, Sector0Codec.decodeServer(hex.parseHex(goldenDecalHex)));
	}

	@Test
	void roundtripsAllFirearmsAndStanceMessages0x30To0x37WithRustGoldenHex() throws Exception {
		List<ClientMessage> clientCases = List.of(
			new WeaponFireRequest(42, new double[] {10.5, 65.25, -20.0}, new float[] {0.0f, 0.25f, -1.0f}, true, false, 0x1A),
			new WeaponFireRequest(0xFFFF_FFFF, new double[] {-512.75, -60.0, 1024.125}, new float[] {0.5f, -0.5f, 0.707f}, false, true, 255),
			new WeaponActionRequest(0, (byte) -1),
			new WeaponActionRequest(6, (byte) 12),
			new WeaponAttachSwapRequest(0, 4, (byte) -1),
			new WeaponAttachSwapRequest(8, 0, (byte) 24),
			new MagPackAction(3, 5, 12),
			new MagPackAction(4, 0, 35),
			new PlayerStanceRequest(2, true),
			new PlayerStanceRequest(0, false),
			new WeaponObstructionSync(180, 255, 0x0B)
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
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(trailing));
		}

		byte[] maxRounds = new byte[Sector0Limits.MAX_MAG_ROUNDS];
		for (int i = 0; i < maxRounds.length; i++) {
			maxRounds[i] = (byte) ((i % 2 == 0) ? 1 : 0xFF);
		}
		List<ServerMessage> serverCases = List.of(
			new WeaponStateSync(
				"ak12_2023", 1, "mag_ak12_30", 29, 30, 2, 3, false, 48, 1, 1250,
				List.of("1p87", "dtk", "", "perst4", "mag_ak12_30"), 0
			),
			new WeaponStateSync(
				"m4a1_block2", 0, "", 60, 60, 0, 0, true, 255, 3, 65535,
				List.of("acog_ta31", "rc2_suppressor", "tangodown_grip", "peq15", "mag_stanag_60"), 4
			),
			new WeaponShotBroadcast(
				101, 1, 2, 3, true,
				new double[] {12.5, 66.0, -40.25},
				new float[] {0.0f, 12.5f, -830.0f},
				192
			),
			new WeaponBulletImpact(
				new double[] {1.0, 2.0, -4.0},
				new float[] {0.0f, 1.0f, 0.0f},
				3, 2, true,
				Optional.of(new double[] {1.5, 2.0, -4.5}),
				false
			),
			new WeaponBulletImpact(
				new double[] {14.25, 64.5, -88.0},
				new float[] {-1.0f, 0.0f, 0.0f},
				5, 1, false,
				Optional.empty(),
				true
			),
			new WeaponBulletBounce(
				new double[] {22.0, 64.25, -55.5},
				new float[] {0.0f, 1.0f, 0.0f},
				new float[] {120.5f, 45.25f, -480.0f},
				4, 2, 2
			),
			new MagPackSessionSync(
				true, 5, 12, "mag_pmag_30", 30,
				new byte[] {1, 1, 2, 3},
				2, 26, 30, 0
			),
			new MagPackSessionSync(
				false, 0, 0, "mag_ak12_60", 60,
				maxRounds,
				0, 0, 30, 2
			),
			new PlayerStanceSync(202, 2, 420, true),
			new PlayerWeaponVisualSync(
				101, "ak12_2023",
				List.of("1p87", "pbs_suppressor", "rk1", "perst4", "mag_ak12_30"),
				0x09, 96, 240, 64, true
			),
			new WeaponHitFeedback(303, 1, true, true)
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
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(trailing));
		}

		// Cross-language golden hex vectors mirrored verbatim in crates/sector0_protocol/tests/wire_roundtrip.rs.
		HexFormat hex = HexFormat.of();

		WeaponFireRequest goldenFire = new WeaponFireRequest(
			42, new double[] {10.5, 65.25, -20.0}, new float[] {0.0f, 0.25f, -1.0f}, true, false, 0x1A
		);
		String goldenFireHex = "0002300000002a40250000000000004050500000000000c034000000000000000000003e800000bf80000001001a";
		assertEquals(goldenFireHex, hex.formatHex(Sector0Codec.encodeClient(goldenFire)), "C2S 0x30 golden hex parity");
		assertEquals(goldenFire, Sector0Codec.decodeClient(hex.parseHex(goldenFireHex)));

		WeaponActionRequest goldenAction = new WeaponActionRequest(0, (byte) -1);
		String goldenActionHex = "00023100ff";
		assertEquals(goldenActionHex, hex.formatHex(Sector0Codec.encodeClient(goldenAction)), "C2S 0x31 golden hex parity");
		assertEquals(goldenAction, Sector0Codec.decodeClient(hex.parseHex(goldenActionHex)));

		WeaponStateSync goldenState = new WeaponStateSync(
			"ak12_2023", 1, "mag_ak12_30", 29, 30, 2, 3, false, 48, 1, 1250,
			List.of("1p87", "dtk", "", "perst4", "mag_ak12_30"), 0
		);
		String goldenStateHex = "0002300009616b31325f3230323301000b6d61675f616b31325f33301d1e020300300104e2000431703837000364746b00000006706572737434000b6d61675f616b31325f333000";
		assertEquals(goldenStateHex, hex.formatHex(Sector0Codec.encodeServer(goldenState)), "S2C 0x30 golden hex parity");
		assertEquals(goldenState, Sector0Codec.decodeServer(hex.parseHex(goldenStateHex)));

		WeaponBulletImpact goldenImpact = new WeaponBulletImpact(
			new double[] {1.0, 2.0, -4.0},
			new float[] {0.0f, 1.0f, 0.0f},
			3, 2, true,
			Optional.of(new double[] {1.5, 2.0, -4.5}),
			false
		);
		String goldenImpactHex = "0002323ff00000000000004000000000000000c010000000000000000000003f80000000000000030201013ff80000000000004000000000000000c01200000000000000";
		assertEquals(goldenImpactHex, hex.formatHex(Sector0Codec.encodeServer(goldenImpact)), "S2C 0x32 golden hex parity");
		assertEquals(goldenImpact, Sector0Codec.decodeServer(hex.parseHex(goldenImpactHex)));

		MagPackSessionSync goldenMagPack = new MagPackSessionSync(
			true, 5, 12, "mag_pmag_30", 30,
			new byte[] {1, 1, 2, 3},
			2, 26, 30, 0
		);
		String goldenMagPackHex = "00023401050c000b6d61675f706d61675f33301e0401010203021a1e00";
		assertEquals(goldenMagPackHex, hex.formatHex(Sector0Codec.encodeServer(goldenMagPack)), "S2C 0x34 golden hex parity");
		assertEquals(goldenMagPack, Sector0Codec.decodeServer(hex.parseHex(goldenMagPackHex)));
	}

	@Test
	void rejectsMalformedFirearmsAndStanceFrames0x30To0x37() throws Exception {
		// Unused discriminants beyond defined ranges remain rejected.
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(new byte[] {0x00, 0x02, 0x37}));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(new byte[] {0x00, 0x02, 0x38}));

		// Non-finite floats on encode & mutated wire decode.
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new WeaponFireRequest(1, new double[] {0.0, Double.NaN, 0.0}, new float[] {0f, 0f, -1f}, false, false, 0)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new WeaponFireRequest(1, new double[] {0.0, 0.0, 0.0}, new float[] {0f, 0f, Float.POSITIVE_INFINITY}, false, false, 0)
		));
		byte[] validFire = Sector0Codec.encodeClient(
			new WeaponFireRequest(1, new double[] {1.0, 2.0, 3.0}, new float[] {0f, 0f, -1f}, false, false, 0)
		);
		byte[] rawNanMuzzle = validFire.clone();
		ByteBuffer.wrap(rawNanMuzzle, 7, 8).order(ByteOrder.BIG_ENDIAN).putDouble(Double.NaN);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(rawNanMuzzle));
		byte[] rawInfDir = validFire.clone();
		ByteBuffer.wrap(rawInfDir, 31, 4).order(ByteOrder.BIG_ENDIAN).putFloat(Float.NEGATIVE_INFINITY);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(rawInfDir));
		byte[] rawBadBool = validFire.clone();
		rawBadBool[43] = 2;
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(rawBadBool));

		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new WeaponShotBroadcast(1, 0, 0, 1, false, new double[] {Double.POSITIVE_INFINITY, 0.0, 0.0}, new float[] {0f, 0f, -800f}, 0)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new WeaponBulletImpact(new double[3], new float[] {0f, 1f, 0f}, 1, 1, true, Optional.of(new double[] {0.0, Double.NaN, 0.0}), false)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new WeaponBulletBounce(new double[3], new float[] {0f, 1f, 0f}, new float[] {0f, Float.NaN, 0f}, 1, 1, 1)
		));

		// Unknown action / slot_kind / op / stance tags on encode & decode.
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new WeaponActionRequest(7, (byte) -1)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(new byte[] {0x00, 0x02, 0x31, 0x07, (byte) 0xFF}));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new WeaponAttachSwapRequest(0, 5, (byte) -1)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(new byte[] {0x00, 0x02, 0x32, 0x00, 0x05, (byte) 0xFF}));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new MagPackAction(5, 0, 1)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(new byte[] {0x00, 0x02, 0x33, 0x05, 0x00, 0x01}));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(new PlayerStanceRequest(3, false)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(new byte[] {0x00, 0x02, 0x34, 0x03, 0x00}));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(new PlayerStanceSync(7, 3, 200, false)));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(new byte[] {0x00, 0x02, 0x35, 0x00, 0x00, 0x00, 0x07, 0x03, 0x00, (byte) 0xC8, 0x00}));

		// Magazine rounds > 100 & mag_count / mag_cap > 100 (encode & decode).
		byte[] overRounds = new byte[Sector0Limits.MAX_MAG_ROUNDS + 1];
		Arrays.fill(overRounds, (byte) 1);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new MagPackSessionSync(true, 1, 2, "mag_ak12_60", 60, overRounds, 1, 10, 30, 0)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(
			new byte[] {0x00, 0x02, 0x34, 0x01, 0x01, 0x02, 0x00, 0x01, 'm', 60, 101}
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new MagPackSessionSync(true, 1, 2, "mag", 101, new byte[0], 1, 10, 30, 0)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new WeaponStateSync("ak12_2023", 1, "mag", 101, 60, 0, 0, false, 0, 0, 0, List.of("", "", "", "", ""), 0)
		));

		// Overlong weapon_id / equipped_attachment (> 48 bytes).
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new WeaponStateSync("w".repeat(Sector0Limits.MAX_WEAPON_ID_LEN + 1), 1, "mag", 30, 30, 0, 0, false, 0, 0, 0, List.of("", "", "", "", ""), 0)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new WeaponStateSync("ak12_2023", 1, "mag", 30, 30, 0, 0, false, 0, 0, 0, List.of("", "", "a".repeat(Sector0Limits.MAX_ATTACH_ID_LEN + 1), "", ""), 0)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new PlayerWeaponVisualSync(1, "ak12_2023", List.of("", "", "", "", "x".repeat(Sector0Limits.MAX_ATTACH_ID_LEN + 1)), 0, 0, 0, 0, false)
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(
			new byte[] {0x00, 0x02, 0x30, 0x00, 49}
		));
	}

	@Test
	void block2BodyAnimMovementAndFlinchMessagesRoundtripAndValidate() throws Exception {
		PlayerMovementEvent move = new PlayerMovementEvent(
			Sector0Messages.MOVEMENT_FLAG_SPRINTING | Sector0Messages.MOVEMENT_FLAG_TAC_SPRINTING,
			Sector0Messages.MOVEMENT_EVENT_ROLL,
			(byte) -90,
			(byte) 90
		);
		byte[] moveBytes = Sector0Codec.encodeClient(move);
		assertEquals(0x36, moveBytes[2] & 0xFF);
		assertEquals("0002360302a65a", java.util.HexFormat.of().formatHex(moveBytes));
		assertEquals(move, Sector0Codec.decodeClient(moveBytes));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new PlayerMovementEvent(0, Sector0Messages.MAX_MOVEMENT_EVENT_KIND + 1, (byte) 0, (byte) 0)
		));
		for (int pkKind : new int[] {
			Sector0Messages.MOVEMENT_EVENT_MANTLE_1B,
			Sector0Messages.MOVEMENT_EVENT_VAULT_1B,
			Sector0Messages.MOVEMENT_EVENT_CLIMB_2B
		}) {
			PlayerMovementEvent pk = new PlayerMovementEvent(
				Sector0Messages.MOVEMENT_FLAG_SPRINTING, pkKind, (byte) 0, (byte) -127
			);
			byte[] pkBytes = Sector0Codec.encodeClient(pk);
			assertEquals(pk, Sector0Codec.decodeClient(pkBytes));
		}

		PlayerBodyAnimSync sync = new PlayerBodyAnimSync(
			42,
			Sector0Messages.BODY_FLAG_PRONE | Sector0Messages.BODY_FLAG_CRAWLING | Sector0Messages.BODY_FLAG_MOVING,
			Sector0Messages.BODY_ACTION_MELEE_BASH,
			128,
			(byte) 0,
			(byte) -127,
			64,
			17
		);
		byte[] syncBytes = Sector0Codec.encodeServer(sync);
		assertEquals(0x39, syncBytes[2] & 0xFF);
		assertEquals("0002390000002a041808800081400011", java.util.HexFormat.of().formatHex(syncBytes));
		assertEquals(sync, Sector0Codec.decodeServer(syncBytes));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new PlayerBodyAnimSync(42, 0, Sector0Messages.MAX_BODY_ACTION_KIND + 1, 0, (byte) 0, (byte) 0, 0, 0)
		));

		PlayerCombatFlinch flinch = new PlayerCombatFlinch(7, new float[] {0.0f, 0.5f, -1.0f}, 0.75f, true);
		byte[] flinchBytes = Sector0Codec.encodeServer(flinch);
		assertEquals(0x3B, flinchBytes[2] & 0xFF);
		assertEquals("00023b00000007000000003f000000bf8000003f40000001", java.util.HexFormat.of().formatHex(flinchBytes));
		assertEquals(flinch, Sector0Codec.decodeServer(flinchBytes));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new PlayerCombatFlinch(7, new float[] {Float.NaN, 0.0f, 1.0f}, 0.5f, false)
		));
		// Block 3 golden hex vector for 0x38 PlayerStaminaSync (matches Rust wire_roundtrip.rs byte-for-byte!)
		PlayerStaminaSync stamina = new PlayerStaminaSync(
			192,
			128,
			85,
			Sector0Messages.STAMINA_FLAG_LEG_EXHAUSTED | Sector0Messages.STAMINA_FLAG_EXERTION_HEAVY,
			380,
			1150,
			240,
			184,
			1850
		);
		byte[] staminaBytes = Sector0Codec.encodeServer(stamina);
		assertEquals(0x38, staminaBytes[2] & 0xFF);
		assertEquals("000238c0805509017c047e00f0b8073a", java.util.HexFormat.of().formatHex(staminaBytes));
		assertEquals(stamina, Sector0Codec.decodeServer(staminaBytes));
		for (int len = 0; len < staminaBytes.length; len++) {
			final int trunc = len;
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(Arrays.copyOf(staminaBytes, trunc)));
		}
		// Cross-language golden hex vector for Block 4 packet 0x3A PlayerVocalEvent
		PlayerVocalEvent vocal = new PlayerVocalEvent(
			42,
			Sector0Messages.VOCAL_EXERTION_BREATH,
			200,
			new double[] {12.5, 64.0, -3.25}
		);
		byte[] vocalBytes = Sector0Codec.encodeServer(vocal);
		assertEquals(0x3A, vocalBytes[2] & 0xFF);
		assertEquals(
			"00023a0000002a05c840290000000000004050000000000000c00a000000000000",
			java.util.HexFormat.of().formatHex(vocalBytes)
		);
		assertEquals(vocal, Sector0Codec.decodeServer(vocalBytes));
		for (int len = 0; len < vocalBytes.length; len++) {
			final int trunc = len;
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(Arrays.copyOf(vocalBytes, trunc)));
		}
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new PlayerVocalEvent(42, Sector0Messages.MAX_VOCAL_KIND + 1, 100, new double[] {0.0, 64.0, 0.0})
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new PlayerVocalEvent(42, Sector0Messages.VOCAL_PAIN_BURN, 100, new double[] {Double.NaN, 64.0, 0.0})
		));
		// Cross-language golden hex vectors for Block 5 packets 0x37 / 0x3C / 0x3D / 0x3E
		GearActionRequest gearReq = new GearActionRequest(
			Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE, 12, 0, 1
		);
		byte[] gearReqBytes = Sector0Codec.encodeClient(gearReq);
		assertEquals("000237040c0001", java.util.HexFormat.of().formatHex(gearReqBytes));
		assertEquals(gearReq, Sector0Codec.decodeClient(gearReqBytes));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new GearActionRequest(Sector0Messages.MAX_GEAR_ACTION_KIND + 1, 0, 0, 0)
		));

		PlayerGearSync gearSync = new PlayerGearSync(
			7, "helmet_6b47", 200, "vest_6b45", 240, "plate_ceramic_4", 180, "", 0,
			"backpack_assault_small", Sector0Messages.GEAR_FLAG_NVG_ACTIVE,
			Sector0Messages.GEAR_ACTION_NONE, 0, 1450
		);
		byte[] gearSyncBytes = Sector0Codec.encodeServer(gearSync);
		assertEquals(0x3C, gearSyncBytes[2] & 0xFF);
		assertEquals(gearSync, Sector0Codec.decodeServer(gearSyncBytes));

		BackpackContentsSync bpSync = new BackpackContentsSync(
			"backpack_assault_small", 12, true, 420,
			List.of(new BackpackSlotEntry(0, "plate_steel_5", "BR5", 1, 255))
		);
		byte[] bpBytes = Sector0Codec.encodeServer(bpSync);
		assertEquals(0x3D, bpBytes[2] & 0xFF);
		assertEquals(bpSync, Sector0Codec.decodeServer(bpBytes));

		ArmorImpactEvent armorImp = new ArmorImpactEvent(
			42, 0, Sector0Messages.ARMOR_IMPACT_RICOCHETED, 0,
			new double[] {1.0, 65.5, -2.0}, new float[] {0.0f, 1.0f, 0.0f}
		);
		byte[] armorImpBytes = Sector0Codec.encodeServer(armorImp);
		assertEquals(
			"00023e0000002a0002003ff00000000000004050600000000000c000000000000000000000003f80000000000000",
			java.util.HexFormat.of().formatHex(armorImpBytes)
		);
		assertEquals(armorImp, Sector0Codec.decodeServer(armorImpBytes));
		for (int len = 0; len < armorImpBytes.length; len++) {
			final int trunc = len;
			assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(Arrays.copyOf(armorImpBytes, trunc)));
		}

		// Unknown discriminants beyond defined ranges remain rejected
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(
			new byte[] {0x00, 0x02, 0x38}
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(
			new byte[] {0x00, 0x02, 0x3F}
		));
	}

	@Test
	void medicalHoldUsesRustFrames() throws Exception {
		var request = new Sector0Messages.MedicalHold(0x01020304, 0, 0, 1, 9, null, 3, "a");
		byte[] start = {0,2,45,1,2,3,4,0,0,0,1,0,0,0,9,-1,3,0,1,97};
		assertArrayEquals(start, Sector0Codec.encodeClient(request));
		assertEquals(request, Sector0Codec.decodeClient(start));
		start[15] = 7;
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeClient(start));
		var sync = new Sector0Messages.MedicalHoldSync(9,10,11,0,0,9,Sector0Messages.BodyZone.RIGHT_ARM,23,48,4,"a");
		byte[] frame = {0,2,45,0,0,0,9,0,0,0,10,0,0,0,11,0,0,0,0,0,9,4,0,23,0,48,4,0,1,97};
		assertArrayEquals(frame, Sector0Codec.encodeServer(sync));
		assertEquals(sync, Sector0Codec.decodeServer(frame));
		frame[23] = 55;
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(frame));
	}

	@Test
	void cyclicReloadPhaseAndCycleMatchRustWireParity() throws Exception {
		int packed = Sector0Messages.packReloadState(Sector0Messages.RELOAD_PHASE_CYCLIC_LOOP, 5);
		assertEquals(Sector0Messages.RELOAD_PHASE_CYCLIC_LOOP, Sector0Messages.reloadStatePhase(packed));
		assertEquals(5, Sector0Messages.reloadStateCycle(packed));
		assertEquals(0, Sector0Messages.packReloadState(Sector0Messages.RELOAD_PHASE_IDLE, 0));
		assertEquals(1, Sector0Messages.packReloadState(Sector0Messages.RELOAD_PHASE_TACTICAL, 0));
		assertEquals(2, Sector0Messages.packReloadState(Sector0Messages.RELOAD_PHASE_DRY, 0));

		int flags = Sector0Messages.packBodyActionCycle(
			Sector0Messages.BODY_FLAG_CROUCHING | Sector0Messages.BODY_FLAG_MOVING, 5
		);
		assertEquals(5, Sector0Messages.unpackBodyActionCycle(flags));
		PlayerBodyAnimSync cyclicBody = new PlayerBodyAnimSync(
			99, flags, Sector0Messages.BODY_ACTION_RELOAD_LOOP, 140, (byte) 0, (byte) 0, 0, 3
		);
		byte[] bytes = Sector0Codec.encodeServer(cyclicBody);
		// Identical golden hex vector as Rust wire_roundtrip.rs!
		assertEquals("0002390000006354041d8c0000000003", java.util.HexFormat.of().formatHex(bytes));
		assertEquals(cyclicBody, Sector0Codec.decodeServer(bytes));
	}
}
