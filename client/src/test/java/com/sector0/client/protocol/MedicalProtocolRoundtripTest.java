package com.sector0.client.protocol;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;

import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.CorpsePostMortemUpdate;
import com.sector0.client.protocol.Sector0Messages.DetailedZoneEntry;
import com.sector0.client.protocol.Sector0Messages.DismembermentKind;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalActionCommit;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.MedicalInspectQuery;
import com.sector0.client.protocol.Sector0Messages.MedicalInspectSnapshot;
import com.sector0.client.protocol.Sector0Messages.MedicalRespawnRequest;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionAck;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionRequest;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.protocol.Sector0Messages.PeerMedicalVisualSync;
import com.sector0.client.protocol.Sector0Messages.ProvisionConsumeAction;
import com.sector0.client.protocol.Sector0Messages.WeaponModsWire;
import com.sector0.client.protocol.Sector0Messages.WoundWireEntry;
import java.util.List;
import org.junit.jupiter.api.Test;

final class MedicalProtocolRoundtripTest {
	@Test
	void keyedBodyMatchesRustAndRejectsBadAgeAndId() throws Exception {
		var m = new Sector0Messages.CorpseRagdoll(7, new double[3], new float[3],
			DismembermentKind.INTACT_RAGDOLL, java.util.Optional.empty(), false,
			java.util.Optional.of(new Sector0Messages.CorpseBinding(42, 12500, 2, 1f, true, 0)));
		var bytes = java.util.HexFormat.of().parseHex("0002420000002a30d400023f800000010000000007" + "00".repeat(39));
		assertArrayEquals(bytes, Sector0Codec.encodeServer(m));
		assertEquals(m, Sector0Codec.decodeServer(bytes));
		var stagger = bytes.clone();
		stagger[2] = 0x43;
		for (int k = 0; k <= Sector0Messages.MAX_STAGGER_VARIANT; k++) {
			stagger[15] = (byte) k;
			assertArrayEquals(stagger, Sector0Codec.encodeServer(Sector0Codec.decodeServer(stagger)));
		}
		stagger[15] = (byte) (Sector0Messages.MAX_STAGGER_VARIANT + 1);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(stagger));
		// 0x47 v4 CorpseBinding with mutilationMask
		var m47 = new Sector0Messages.CorpseRagdoll(7, new double[3], new float[3],
			DismembermentKind.INTACT_RAGDOLL, java.util.Optional.empty(), false,
			java.util.Optional.of(new Sector0Messages.CorpseBinding(42, 12500, 2, 1f, false, 0, Sector0Messages.MAX_STAGGER_VARIANT, 0x4155)));
		var b47 = Sector0Codec.encodeServer(m47);
		assertEquals(0x47, b47[2] & 0xFF);
		assertEquals(m47, Sector0Codec.decodeServer(b47));
		// 0x48 v4 CorpsePostMortemUpdate with mutilationMask + hitZone
		var pm48 = new CorpsePostMortemUpdate(302, 8, NpcPosture.DEAD_TORN_OPEN, 0x01, new float[]{0.2f, 1.5f, -0.8f}, 3, 0x8001, 0);
		var b48 = Sector0Codec.encodeServer(pm48);
		assertEquals(0x48, b48[2] & 0xFF);
		assertEquals(pm48, Sector0Codec.decodeServer(b48));
		b48[b48.length - 1] = 7; // invalid hit_zone
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(b48));
		bytes[6] = 0;
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(bytes));
		bytes[6] = 42;
		bytes[7] = -1;
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeServer(bytes));
	}

	private static List<DetailedZoneEntry> sampleZones() {
		return List.of(
			new DetailedZoneEntry(BodyZone.HEAD, 35.0f, 35.0f, 35.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.THORAX, 72.5f, 85.0f, 85.0f, 0x20, List.of()),
			new DetailedZoneEntry(BodyZone.STOMACH, 60.0f, 70.0f, 70.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.LEFT_ARM, 60.0f, 60.0f, 60.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.RIGHT_ARM, 34.0f, 39.0f, 60.0f, 0x12, List.of(
				new WoundWireEntry(3, 0, 0.45f, 2, 0.40f, 0.65f)
			)),
			new DetailedZoneEntry(BodyZone.LEFT_LEG, 65.0f, 65.0f, 65.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.RIGHT_LEG, 65.0f, 65.0f, 65.0f, 0, List.of())
		);
	}

	@Test
	void roundtripsAllMedicalClientAndServerMessagesAndMatchesRustGoldenBytes() throws Exception {
		assertEquals(DismembermentKind.CRUSHED, DismembermentKind.fromWire(3));

		// Golden cross-language vectors matching Rust medical_wire_roundtrip.rs:
		byte[] respawnBytes = Sector0Codec.encodeClient(new MedicalRespawnRequest());
		assertArrayEquals(new byte[]{0x00, 0x02, 0x2C}, respawnBytes);
		assertEquals(new MedicalRespawnRequest(), Sector0Codec.decodeClient(respawnBytes));

		var commit = new MedicalActionCommit(7, 9, 1, 50, BodyZone.LEFT_ARM, 0);
		byte[] commitBytes = Sector0Codec.encodeClient(commit);
		assertArrayEquals(
			new byte[]{0x00, 0x02, 0x29, 0x00, 0x00, 0x00, 0x07, 0x09, 0x01, 0x32, 0x03, 0x00},
			commitBytes
		);
		assertEquals(commit, Sector0Codec.decodeClient(commitBytes));

		for (Sector0Messages.ClientMessage msg : List.of(
			new MedicalSessionRequest(2, 1, 42, BodyZone.RIGHT_ARM, 3, 4, "aseptic_bandage"),
			commit,
			new ProvisionConsumeAction(1, 8, "canteen_water"),
			new MedicalInspectQuery(2, 99),
			new MedicalRespawnRequest()
		)) {
			assertEquals(msg, Sector0Codec.decodeClient(Sector0Codec.encodeClient(msg)));
		}

		for (Sector0Messages.ServerMessage msg : List.of(
			new MedicalDetailedState(
				7, LifeStateKind.ALIVE, 0.0f, 0.0f, 1, new float[]{4.5f, 2.0f, -3.5f},
				82.5f, 74.0f, 0.42f, 0.09f, 150.0f, 0.78f, 0.34f, 0.0f, 22.0f, 1, 2,
				1, 0.55f, new WeaponModsWire(2.25f, 1.45f, 0.70f, 0.72f, 0.80f, 0x02),
				sampleZones()
			),
			new MedicalInspectSnapshot(2, 19, LifeStateKind.DOWNED, 24.5f, 0.85f, 0.20f, sampleZones()),
			new MedicalSessionAck(77, 1, 5, 2),
			new PeerMedicalVisualSync(
				11, 6, "tourniquet_cat", 2, 19,
				new int[]{0, 0x20, 0, 0x02, 0x10, 0x04, 0x08},
				0, new float[]{0.0f, 0.0f, 0.0f}, 5
			),
			new CorpsePostMortemUpdate(301, 7, NpcPosture.DEAD_CRUSHED, 0x07, new float[]{1.0f, 0.5f, -2.0f}, 2)
		)) {
			assertEquals(msg, Sector0Codec.decodeServer(Sector0Codec.encodeServer(msg)));
		}
	}

	@Test
	void rejectsNonFiniteFloatsAndOversizedWounds() {
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeClient(
			new MedicalSessionRequest(2, 0, 1, BodyZone.HEAD, 0, 0, "x".repeat(Sector0Limits.MAX_MED_ITEM_ID_LEN + 1))
		));
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(
			new MedicalInspectSnapshot(1, 2, LifeStateKind.ALIVE, 0.0f, Float.NaN, 0.0f, sampleZones())
		));
	}
}
