package com.sector0.client.vfx;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcBatch;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcEntry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.EquipmentWorldRenderer.PlayerBodyBloodStain;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.vfx.RagdollNpcManager.DetachedLimb;
import com.sector0.client.vfx.RagdollNpcManager.RenderBox;
import com.sector0.client.vfx.RagdollNpcManager.SoldierLimb;
import com.sector0.client.vfx.RagdollNpcManager.TrackedNpc;
import java.util.ArrayList;
import java.util.EnumSet;
import java.util.List;
import java.util.Set;
import org.junit.jupiter.api.Test;

final class RagdollGoreTest {
	private static final SolidBlockQuery FLAT_FLOOR_Y_NEG60 = (x, y, z) -> y < -60;
	private static final int ALL_ZONES_OBLITERATED = RagdollNpcManager.BIT_OBLITERATED | 0x7F;

	@Test
	void obliterationHidesTorsoAndAllLimbsAndBurstsDenseGibsMistAndSplatterDecals() {
		ClientWorldState world = new ClientWorldState();
		MuzzleBlastPool vfx = new MuzzleBlastPool();
		RagdollNpcManager mgr = new RagdollNpcManager();

		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			101,
			new double[] { 4.0, -60.0, -8.0 },
			new float[] { 10.0f, 5.5f, -8.0f },
			0.0f,
			NpcPosture.DEAD_TORN_OPEN,
			0.5f,
			1.0f,
			ALL_ZONES_OBLITERATED,
			new float[] { 12.0f, 5.5f, -9.0f },
			1
		))), 1000L);

		mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		TrackedNpc npc = mgr.npc(101).orElseThrow();

		assertTrue(npc.isObliterated(), "BIT_OBLITERATED must mark NPC as obliterated");
		assertFalse(npc.hasTornTorsoCavity(), "obliterated NPC must not render hollow torn torso cavity");
		for (SoldierLimb limb : SoldierLimb.values()) {
			assertFalse(
				npc.limb(limb).visible(),
				"obliterated NPC must hide every attached limb including TORSO, still visible: " + limb
			);
		}

		// All 5 non-torso limbs detach and fling violently at 9..16 m/s (with drag trails on bounce).
		assertEquals(5, npc.detachedLimbs().size(), "all 5 non-torso limbs should detach on fresh obliteration");
		Set<SoldierLimb> detachedKinds = EnumSet.noneOf(SoldierLimb.class);
		for (DetachedLimb dl : npc.detachedLimbs()) {
			assertTrue(detachedKinds.add(dl.limb()), "duplicate detached limb: " + dl.limb());
			float speed = (float) Math.sqrt(dl.vx() * dl.vx() + dl.vy() * dl.vy() + dl.vz() * dl.vz());
			assertTrue(speed >= 8.2f && speed <= 17.5f, "expected high fling speed (9..16 m/s after 1 tick), got " + speed);
		}

		// Dense gib burst (36..44), 12..16 crimson mist puffs, large central blood pool (2.1..2.6m) + 8..10 splatters.
		int gibCount = npc.gibs().size();
		assertTrue(gibCount >= 36 && gibCount <= 44, "expected 36..44 obliteration gibs, got " + gibCount);
		int mistCount = vfx.customBillboards().size();
		assertTrue(mistCount >= 12 && mistCount <= 16, "expected 12..16 obliteration blood-mist puffs, got " + mistCount);
		int initialDecals = vfx.bloodDecals().size();
		assertTrue(initialDecals >= 9 && initialDecals <= 11,
			"expected 1 central blood pool + 8..10 splatters initially, got " + initialDecals);
		boolean hasLargePool = vfx.bloodDecals().stream().anyMatch(bd ->
			bd.maxRadiusX() >= 2.1f && bd.maxRadiusX() <= 2.61f
		);
		assertTrue(hasLargePool, "obliteration must stamp a large 2.1..2.6m central blood pool");

		// Render boxes contain ONLY detached limbs (4 + 3*4 = 16) + gibs (36..44), ZERO torso/stump boxes.
		List<RenderBox> boxes = new ArrayList<>();
		mgr.collectRenderBoxes(0.5f, boxes);
		assertEquals(16 + gibCount, boxes.size(), "obliterated NPC must emit zero intact torso/stump render boxes");
		for (RenderBox box : boxes) {
			assertTrue(Double.isFinite(box.x()) && Double.isFinite(box.y()) && Double.isFinite(box.z()));
		}

		// Repeat event_seq while already obliterated must NOT re-burst gibs or duplicate limbs.
		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			101,
			new double[] { 4.5, -60.0, -8.5 },
			new float[3],
			0.0f,
			NpcPosture.DEAD_TORN_OPEN,
			0.5f,
			1.0f,
			ALL_ZONES_OBLITERATED,
			new float[] { 14.0f, 6.0f, -10.0f },
			2
		))), 1100L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		assertEquals(5, npc.detachedLimbs().size(), "repeat obliterated event must not duplicate limbs");
		assertEquals(gibCount, npc.gibs().size(), "repeat obliterated event must not re-burst gibs");

		// Stepping forward lets flying gibs and limbs land and stamp additional crater blood splatters.
		for (int i = 0; i < 60; i++) {
			mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		}
		assertTrue(vfx.bloodDecals().size() > initialDecals, "landing gibs & limbs must stamp extra blood splatters");
	}

	@Test
	void secondaryBlastOnDeadTornOpenNeverDuplicatesPreviouslyDetachedLimbs() {
		ClientWorldState world = new ClientWorldState();
		MuzzleBlastPool vfx = new MuzzleBlastPool();
		RagdollNpcManager mgr = new RagdollNpcManager();

		// 1) Initial blast severs torso + LEFT_ARM + LEFT_LEG.
		int firstMask = RagdollNpcManager.BIT_THORAX | RagdollNpcManager.BIT_STOMACH
			| RagdollNpcManager.BIT_LEFT_ARM | RagdollNpcManager.BIT_LEFT_LEG;
		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			202,
			new double[] { 0.0, -60.0, 0.0 },
			new float[] { 4.0f, 2.0f, 0.0f },
			0.0f,
			NpcPosture.DEAD_TORN_OPEN,
			0.0f,
			1.0f,
			firstMask,
			new float[] { 6.0f, 2.5f, 0.0f },
			1
		))), 1000L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		TrackedNpc npc = mgr.npc(202).orElseThrow();
		assertTrue(npc.limb(SoldierLimb.TORSO).visible());
		assertEquals(2, npc.detachedLimbs().size());
		int gibsAfterFirst = npc.gibs().size();

		// 2) Secondary inner blast adds RIGHT_ARM + RIGHT_LEG -> ONLY those 2 new limbs spawn (total 4, no duplicates!).
		int secondMask = firstMask | RagdollNpcManager.BIT_RIGHT_ARM | RagdollNpcManager.BIT_RIGHT_LEG;
		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			202,
			new double[] { 1.0, -60.0, 0.0 },
			new float[] { 9.0f, 3.8f, 0.0f },
			0.0f,
			NpcPosture.DEAD_TORN_OPEN,
			0.0f,
			1.0f,
			secondMask,
			new float[] { 11.0f, 4.2f, 0.0f },
			2
		))), 1200L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		assertEquals(4, npc.detachedLimbs().size(), "secondary dismemberment must only spawn newly severed limbs");
		Set<SoldierLimb> seen = EnumSet.noneOf(SoldierLimb.class);
		for (DetachedLimb dl : npc.detachedLimbs()) {
			assertTrue(seen.add(dl.limb()), "duplicate detached limb after secondary blast: " + dl.limb());
		}
		assertTrue(npc.gibs().size() > gibsAfterFirst, "secondary dismemberment should emit additional gibs");

		// 3) Tertiary mid-ring blast tosses the corpse with no new zones -> zero new limbs or gib spam.
		int gibsBeforeToss = npc.gibs().size();
		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			202,
			new double[] { 2.0, -60.0, 0.0 },
			new float[] { 7.0f, 3.0f, 0.0f },
			0.0f,
			NpcPosture.DEAD_TORN_OPEN,
			0.0f,
			1.0f,
			secondMask,
			new float[] { 8.5f, 3.5f, 0.0f },
			3
		))), 1400L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		assertEquals(4, npc.detachedLimbs().size(), "no-new-zone blast toss must not duplicate detached limbs");
		assertEquals(gibsBeforeToss, npc.gibs().size(), "no-new-zone blast toss must not re-burst gore");

		// 4) Final point-blank obliteration (0xFF) detaches ONLY remaining HEAD (total 5) & hides torso!
		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			202,
			new double[] { 2.5, -60.0, 0.0 },
			new float[] { 14.0f, 6.0f, 0.0f },
			0.0f,
			NpcPosture.DEAD_TORN_OPEN,
			0.0f,
			1.0f,
			ALL_ZONES_OBLITERATED,
			new float[] { 16.0f, 6.0f, 0.0f },
			4
		))), 1600L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		assertFalse(npc.limb(SoldierLimb.TORSO).visible(), "obliteration after prior dismemberment must hide torso");
		assertEquals(5, npc.detachedLimbs().size(), "obliteration must only detach the single remaining HEAD");
		seen.clear();
		for (DetachedLimb dl : npc.detachedLimbs()) {
			assertTrue(seen.add(dl.limb()), "duplicate detached limb on final obliteration: " + dl.limb());
		}
		assertTrue(npc.gibs().size() >= gibsBeforeToss + 36, "final obliteration must burst 36..44 gibs");
	}

	@Test
	void highImpulseNonObliteratedBlastFlingLaunchesTorsoHighAndStampsLandingBloodSmear() {
		ClientWorldState world = new ClientWorldState();
		MuzzleBlastPool vfx = new MuzzleBlastPool();
		RagdollNpcManager mgr = new RagdollNpcManager();

		int mask = RagdollNpcManager.BIT_THORAX | RagdollNpcManager.BIT_STOMACH | RagdollNpcManager.BIT_RIGHT_LEG;
		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			303,
			new double[] { 0.0, -60.0, 0.0 },
			new float[] { 10.5f, 5.2f, 0.0f },
			0.0f,
			NpcPosture.DEAD_TORN_OPEN,
			1.57f,
			1.0f,
			mask,
			new float[] { 11.0f, 5.2f, 0.0f },
			1
		))), 1000L);

		double maxTorsoHeight = 0.0;
		for (int tick = 0; tick < 30; tick++) {
			double xPos = Math.min(8.0, tick * 0.45);
			world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
				303,
				new double[] { xPos, -60.0, 0.0 },
				tick < 18 ? new float[] { 6.0f, 0.0f, 0.0f } : new float[3],
				0.0f,
				NpcPosture.DEAD_TORN_OPEN,
				1.57f,
				1.0f,
				mask,
				new float[] { 11.0f, 5.2f, 0.0f },
				1
			))), 1000L + tick * 50L);
			mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
			TrackedNpc npc = mgr.npc(303).orElseThrow();
			maxTorsoHeight = Math.max(maxTorsoHeight, npc.limb(SoldierLimb.TORSO).y() - (-60.0));
		}

		assertTrue(
			maxTorsoHeight > 1.0,
			"high-impulse blast fling (vy=5.2 m/s) should launch remaining torso >1.0m above ground, got " + maxTorsoHeight
		);
		boolean hasLandingSmear = vfx.bloodDecals().stream().anyMatch(bd ->
			Math.abs(bd.x() - 8.0) < 1.2 && bd.maxRadiusZ() >= 0.90f
		);
		assertTrue(hasLandingSmear, "high-impulse blast-flung torso must stamp a landing blood smear upon touchdown");
	}

	@Test
	void unarmoredBulletImpactsLeavePersistentLimbBloodMarksAndRespectArmorHook() {
		ClientWorldState world = new ClientWorldState();
		MuzzleBlastPool vfx = new MuzzleBlastPool();
		RagdollNpcManager mgr = new RagdollNpcManager();

		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			404,
			new double[] { 2.0, -60.0, 0.0 },
			new float[3],
			0.0f,
			NpcPosture.STANDING,
			0.0f,
			0.0f,
			0,
			new float[3],
			1
		))), 1000L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);

		List<RenderBox> beforeBoxes = new ArrayList<>();
		mgr.collectRenderBoxes(1.0f, beforeBoxes);

		// 1) Unarmored chest bullet hit (front + exit behind) stamps entry & exit marks on TORSO.
		boolean claimed = mgr.recordFleshBulletImpact(
			2.0, -58.90, -0.14,
			0.0f, 0.0f, -1.0f,
			new double[] { 2.0, -58.90, 0.16 }
		);
		assertTrue(claimed, "flesh bullet impact on standing NPC torso must be claimed");
		TrackedNpc npc = mgr.npc(404).orElseThrow();
		assertEquals(2, npc.bloodMarks().size(), "unarmored through-and-through hit must stamp entry + exit blood marks");
		assertEquals(SoldierLimb.TORSO, npc.bloodMarks().get(0).limb());

		List<RenderBox> afterBoxes = new ArrayList<>();
		mgr.collectRenderBoxes(1.0f, afterBoxes);
		assertTrue(afterBoxes.size() > beforeBoxes.size() + 4, "limb blood marks must emit layered crimson RenderBoxes");

		// 2) Armor hook suppressing torso front plate skips entry mark while still allowing unarmored exit mark!
		int countBeforeArmored = npc.bloodMarks().size();
		mgr.recordFleshBulletImpact(
			2.0, -58.90, -0.14,
			0.0f, 0.0f, -1.0f,
			new double[] { 2.0, -58.90, 0.16 },
			(id, limb, ly, lz) -> limb == SoldierLimb.TORSO && lz < 0.0f
		);
		assertEquals(
			countBeforeArmored + 1,
			npc.bloodMarks().size(),
			"armored front surface must suppress entry stain while unarmored back still gets exit blood mark"
		);

		// 3) 3rd-person Player blood traces resolve anatomical zone & respect future armor predicate.
		EquipmentWorldRenderer.clearEphemeralState();
		boolean stamped = EquipmentWorldRenderer.recordPlayerFleshImpactForPose(
			99,
			0.0, -60.0, 0.0,
			180.0f, // facing -Z
			0.0, -58.80, -0.15,
			0.0f, 0.0f, -1.0f,
			new double[] { 0.0, -58.80, 0.15 },
			(entId, zone, side) -> zone == BodyZone.THORAX && side == 0 // front thorax plate armored
		);
		assertTrue(stamped, "unarmored back exit must still stamp blood stain when front plate is armored");
		List<PlayerBodyBloodStain> stains = EquipmentWorldRenderer.playerBloodStains(99);
		assertEquals(1, stains.size(), "armored front thorax must receive zero blood stain; only unarmored back exit stains");
		assertEquals(BodyZone.THORAX, stains.get(0).zone());
		assertEquals(1, stains.get(0).surfaceSide());
		assertTrue(stains.get(0).isExit());

		// Unarmored limb shot stamps both entry & exit.
		EquipmentWorldRenderer.recordPlayerFleshImpactForPose(
			99,
			0.0, -60.0, 0.0,
			180.0f,
			-0.30, -58.90, -0.10,
			0.0f, 0.0f, -1.0f,
			new double[] { -0.30, -58.90, 0.10 },
			EquipmentWorldRenderer::isPlayerZoneArmored
		);
		assertEquals(3, EquipmentWorldRenderer.playerBloodStains(99).size());
		EquipmentWorldRenderer.clearEphemeralState();
		assertTrue(EquipmentWorldRenderer.playerBloodStains(99).isEmpty());
	}

	@Test
	void deadIntactNpcFallsCleanlyAndTwitchesWithBloodWhenShotOnGround() {
		ClientWorldState world = new ClientWorldState();
		MuzzleBlastPool vfx = new MuzzleBlastPool();
		RagdollNpcManager mgr = new RagdollNpcManager();

		// Drop a DEAD_INTACT NPC from 1.5m above ground with zero impulse.
		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			505,
			new double[] { 6.0, -58.5, 1.0 },
			new float[3],
			0.0f,
			NpcPosture.DEAD_INTACT,
			0.0f,
			1.0f,
			0,
			new float[3],
			1
		))), 1000L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		TrackedNpc npc = mgr.npc(505).orElseThrow();
		assertTrue(
			npc.limb(SoldierLimb.TORSO).y() > -59.0,
			"midair death should start near npc.smoothY instead of snapping straight to ground"
		);

		for (int i = 1; i <= 80; i++) {
			world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
				505,
				new double[] { 6.0, -60.0, 1.0 },
				new float[3],
				0.0f,
				NpcPosture.DEAD_INTACT,
				0.0f,
				1.0f,
				0,
				new float[3],
				1
			))), 1000L + i * 50L);
			mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		}
		var torso = npc.limb(SoldierLimb.TORSO);
		assertTrue(torso.y() < -59.55, "dead intact NPC must settle flat near floor, got y=" + torso.y());

		double preX = torso.x();
		double preZ = torso.z();
		boolean hit = mgr.recordFleshBulletImpact(
			torso.x(), torso.y() + 0.12, torso.z(),
			-1.0f, 0.0f, 0.0f,
			null
		);
		assertTrue(hit, "bullet impact on lying DEAD_INTACT NPC torso must be claimed");
		assertEquals(1, npc.bloodMarks().size(), "shot lying dead NPC must receive persistent blood mark");

		// Step 2 ticks and verify kinetic bullet twitch shifts the corpse slightly!
		mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		double shift = Math.hypot(npc.limb(SoldierLimb.TORSO).x() - preX, npc.limb(SoldierLimb.TORSO).z() - preZ);
		assertTrue(shift > 0.01, "shot dead NPC must physically twitch on impact, shift=" + shift);
	}

	@Test
	void knockedDownNpcAgainstSolidBrickWallNeverPenetratesWallAndSettlesCalmly() {
		// Exact live QA repro: floor at y < -60, solid brick wall at x >= 6.0 (bx >= 6, by >= -60)
		SolidBlockQuery floorAndWall = (bx, by, bz) -> by < -60 || bx >= 6;
		RagdollNpcManager mgr = new RagdollNpcManager();
		ClientWorldState world = new ClientWorldState();
		MuzzleBlastPool vfx = new MuzzleBlastPool();

		// Spawn standing at x=5.2, then blast straight toward +X wall with strong headshot impulse
		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			777,
			new double[] { 5.2, -60.0, 0.5 },
			new float[3],
			(float) (Math.PI * 0.5),
			NpcPosture.STANDING,
			0.0f, 0.0f, 0, new float[3], 1
		))), 1000L);
		mgr.tick(0.05f, world, floorAndWall, vfx);

		for (int i = 1; i <= 100; i++) {
			double srvX = Math.min(5.77, 5.2 + i * 0.06);
			float srvVx = i <= 10 ? 3.5f : 0.0f;
			world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
				777,
				new double[] { srvX, -60.0, 0.5 },
				new float[] { srvVx, 0.0f, 0.0f },
				(float) (Math.PI * 0.5),
				NpcPosture.KNOCKED_DOWN,
				(float) (Math.PI * 0.5),
				1.0f,
				0,
				new float[] { 7.5f, 0.6f, 0.0f },
				2
			))), 1000L + i * 50L);
			mgr.tick(0.05f, world, floorAndWall, vfx);
		}

		TrackedNpc npc = mgr.npc(777).orElseThrow();
		for (SoldierLimb limb : SoldierLimb.values()) {
			var p = npc.limb(limb);
			assertTrue(Double.isFinite(p.x()) && Double.isFinite(p.y()) && Double.isFinite(p.z()));
			assertTrue(
				p.x() < 5.95,
				"NPC limb " + limb + " penetrated solid brick wall at x=6.0: x=" + p.x()
			);
			assertTrue(
				p.y() >= -60.02,
				"NPC limb " + limb + " fell below floor y=-60: y=" + p.y()
			);
		}
		// Must settle calmly with zero post-settlement jitter over 10 extra frames
		double refTorsoX = npc.limb(SoldierLimb.TORSO).x();
		double refTorsoY = npc.limb(SoldierLimb.TORSO).y();
		for (int i = 0; i < 10; i++) {
			mgr.tick(0.05f, world, floorAndWall, vfx);
		}
		assertEquals(refTorsoX, npc.limb(SoldierLimb.TORSO).x(), 0.015, "settled NPC ragdoll must not jitter X");
		assertEquals(refTorsoY, npc.limb(SoldierLimb.TORSO).y(), 0.015, "settled NPC ragdoll must not bounce Y");
	}
}
