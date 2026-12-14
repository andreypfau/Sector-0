package com.sector0.client.medical;

import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.MedicalHold;
import com.sector0.client.protocol.Sector0Messages.MedicalHoldSync;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionAck;
import java.util.function.Consumer;

/** One press owns one request. Only the server selects the final zone and advances progress. */
public final class MedicalHoldController {
	private static final int SNAPSHOT_TIMEOUT_TICKS = 32;

	/** Preserve the actual stack reference so replacing it with another of the same item cancels. */
	public record Selection(int targetKind, int targetId, BodyZone zone, int slot, String itemId, Object stack) {}

	private Selection held;
	private int requestId;
	private int ticks;
	private int lastSyncTick;
	private int outstandingStarts;
	private MedicalHoldSync progress;
	private BodyZone selfZone;

	public BodyZone selfZone() {
		return selfZone;
	}

	public void setSelfZone(BodyZone zone) {
		selfZone = zone;
	}

	public boolean active() {
		return held != null;
	}

	public MedicalHoldSync progress() {
		return progress;
	}

	public float fraction() {
		return progress == null ? 0f : Math.clamp((float) progress.elapsedTicks() / Math.max(1, progress.durationTicks()), 0f, 1f);
	}

	/** Sample once per client tick. A null selection means input is interrupted. */
	public void sample(boolean pressed, boolean down, Selection current, Consumer<MedicalHold> send) {
		if (active()) {
			if (!down || current == null || held.stack() != current.stack() || !held.equals(current)
				|| ticks - lastSyncTick >= SNAPSHOT_TIMEOUT_TICKS) {
				cancel(send);
			} else if (++ticks % 2 == 0) {
				send.accept(signal(1));
			}
		} else if (pressed && down && current != null && current.slot() >= 0 && current.slot() <= 8
			&& MedicalAssetRegistry.isMedicalItem(current.itemId())) {
			held = current;
			requestId++;
			if (requestId == 0) requestId++;
			ticks = 0;
			lastSyncTick = 0;
			outstandingStarts++;
			send.accept(new MedicalHold(requestId, 0, 0, held.targetKind(), held.targetId(),
				held.zone(), held.slot(), held.itemId()));
		}
	}

	private MedicalHold signal(int action) {
		return new MedicalHold(requestId, action, Math.min(65535, ticks / 2), 0, 0, null, 0, "");
	}

	public void cancel(Consumer<MedicalHold> send) {
		if (active()) {
			stop();
			send.accept(signal(2));
		}
	}

	public void onAck(MedicalSessionAck ack) {
		// Start replies are ordered but carry no request ID. Ignore a late rejection
		// after release and re-press until all older starts have received replies.
		boolean rejected = ack.sessionId() == 0 && ack.status() >= MedicalClientState.ACK_REJECTED_CAB_CRAMPED;
		if (outstandingStarts > 0 && (ack.status() == MedicalClientState.ACK_ACCEPTED || rejected)) {
			outstandingStarts--;
			if (outstandingStarts == 0 && rejected && progress == null) stop();
		}
	}

	public void onSync(MedicalHoldSync sync) {
		if (!active() || sync.requestId() != requestId) return;
		if (sync.status() != 0) {
			stop();
		} else if (progress == null || sync.elapsedTicks() >= progress.elapsedTicks()) {
			progress = sync;
			lastSyncTick = ticks;
		}
	}

	private void stop() {
		held = null;
		progress = null;
	}

	public void clear() {
		stop();
		outstandingStarts = 0;
		selfZone = null;
	}
}
