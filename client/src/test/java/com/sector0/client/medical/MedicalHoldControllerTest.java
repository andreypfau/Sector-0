package com.sector0.client.medical;

import static org.junit.jupiter.api.Assertions.*;

import com.sector0.client.medical.MedicalHoldController.Selection;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.MedicalHold;
import com.sector0.client.protocol.Sector0Messages.MedicalHoldSync;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionAck;
import com.sector0.client.state.ClientWorldState;
import java.util.ArrayList;
import org.junit.jupiter.api.Test;

class MedicalHoldControllerTest {
	private final ClientWorldState world = new ClientWorldState();
	private final ArrayList<MedicalHold> sent = new ArrayList<>();
	private final Object stack = new Object();
	private final Selection self = new Selection(0, 7, null, 2, "aseptic_bandage", stack);

	private void sample(boolean pressed, boolean down, Selection selection) {
		world.medicalHold().sample(pressed, down, selection, sent::add);
	}

	private void sync(int actor, int request, int status, int elapsed) {
		world.apply(new MedicalHoldSync(actor, 21, request, status, 0, 7,
			BodyZone.LEFT_ARM, elapsed, 40, 4, self.itemId()), 100L);
	}

	@Test
	void allTenItemsStartOnlyOnPressWithOptionalZoneAndInspectedTarget() {
		assertEquals(10, MedicalAssetRegistry.MEDICAL_IDS.size());
		int last = 0;
		for (String id : MedicalAssetRegistry.MEDICAL_IDS) {
			for (int kind = 0; kind <= 2; kind++) {
				BodyZone zone = kind == 0 ? null : BodyZone.LEFT_ARM;
				Selection item = new Selection(kind, 7 + kind, zone, 8, id, stack);
				sample(true, false, item);
				sample(false, true, item);
				assertTrue(sent.isEmpty());
				sample(true, true, item);
				int request = sent.getFirst().requestId();
				assertTrue(request > last);
				assertEquals(new MedicalHold(request, 0, 0, kind, 7 + kind, zone, 8, id), sent.getFirst());
				sample(false, false, item);
				assertEquals(2, sent.size());
				assertEquals(2, sent.getLast().action());
				last = request;
				sent.clear();
			}
		}
		sample(true, true, new Selection(0, 7, null, 9, self.itemId(), stack));
		sample(true, true, new Selection(0, 7, null, 0, "canteen_water", stack));
		assertTrue(sent.isEmpty());
	}

	@Test
	void progressAndCompletionAreAuthoritativeAndBoundToTheCurrentPress() {
		world.setLocalPlayerEntityId(7);
		sample(true, true, self);
		int request = sent.getFirst().requestId();
		sync(6, request, 0, 5);
		sync(7, request + 1, 0, 5);
		assertNull(world.medicalHold().progress());
		sync(7, request, 0, 10);
		sync(7, request, 0, 3);
		assertEquals(BodyZone.LEFT_ARM, world.medicalHold().progress().zone());
		assertEquals(0.25f, world.medicalHold().fraction());
		for (int i = 0; i < 6; i++) sample(false, true, self);
		assertEquals(10, world.medicalHold().progress().elapsedTicks());
		assertTrue(sent.size() > 2);
		for (int i = 1; i < sent.size(); i++) {
			assertEquals(request, sent.get(i).requestId());
			assertEquals(1, sent.get(i).action());
			assertEquals(i, sent.get(i).pulse());
		}
		sync(7, request, 1, 40);
		sync(7, request, 0, 20);
		int packets = sent.size();
		sample(false, true, self);
		sample(false, false, self);
		assertEquals(packets, sent.size());
		assertNull(world.medicalHold().progress());
	}

	@Test
	void lostFocusNewSlotReplacedStackOrTargetCancelOnceAndDoNotRestart() {
		for (Selection replacement : new Selection[] {
			null, new Selection(0, 7, null, 3, self.itemId(), stack),
			new Selection(0, 7, null, 2, self.itemId(), new Object()),
			new Selection(1, 8, null, 2, self.itemId(), stack)
		}) {
			sample(true, true, self);
			sample(false, true, replacement);
			sample(false, true, self);
			assertEquals(2, sent.size());
			assertEquals(2, sent.getLast().action());
			assertEquals(sent.getFirst().requestId(), sent.getLast().requestId());
			sent.clear();
		}
	}

	@Test
	void aLateRejectionDoesNotCancelANewPress() {
		world.setLocalPlayerEntityId(7);
		sample(true, true, self);
		int oldRequest = sent.getFirst().requestId();
		sample(false, false, self);
		sample(true, true, self);
		int newRequest = sent.getLast().requestId();
		world.apply(new MedicalSessionAck(0, MedicalClientState.ACK_REJECTED_BUSY, 0, 0), 0L);
		world.apply(new MedicalSessionAck(21, MedicalClientState.ACK_ACCEPTED, 4, 0), 1L);
		sync(7, newRequest, 0, 5);
		sync(7, oldRequest, 2, 0);
		assertTrue(world.medicalHold().active());
		assertEquals(newRequest, world.medicalHold().progress().requestId());
	}

	@Test
	void missingUpdatesStopPulsesEvenAfterAValidSnapshot() {
		world.setLocalPlayerEntityId(7);
		sample(true, true, self);
		sync(7, sent.getFirst().requestId(), 0, 5);
		for (int i = 0; i < 50; i++) sample(false, true, self);
		assertFalse(world.medicalHold().active());
		assertEquals(2, sent.getLast().action());
		assertEquals(0f, world.medicalHold().fraction());
	}

	@Test
	void rejectionCancellationAndDisconnectStopAllPulses() {
		world.setLocalPlayerEntityId(7);
		sample(true, true, self);
		world.apply(new MedicalSessionAck(0, MedicalClientState.ACK_REJECTED_INVALID_ITEM, 0, 0), 0L);
		sample(false, true, self);
		assertFalse(world.medicalHold().active());
		sample(true, true, self);
		sync(7, sent.getLast().requestId(), 2, 4);
		assertFalse(world.medicalHold().active());
		sample(true, true, self);
		world.clear();
		sample(false, true, self);
		assertFalse(world.medicalHold().active());
		assertEquals(3, sent.size());
	}
}
