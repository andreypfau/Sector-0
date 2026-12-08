package com.sector0.client.audio;

import java.util.ArrayList;
import java.util.List;
import java.util.Objects;
import java.util.PriorityQueue;

/**
 * Physical speed-of-sound acoustic delay queue ({@code c = 343.0 m/s}).
 * Distant gunfire reports at {@code dist >= 8.0 m} are queued for exact arrival at {@code Δt = dist / 343.0 s},
 * while close shots ({@code dist < 8.0 m}) fire immediately ({@code Δt = 0.0 s}).
 *
 * <p>This allows supersonic bullets ({@code 830-940 m/s}) to crack past the listener BEFORE the distant
 * muzzle report arrives ("Crack, then Thump!").
 */
public final class DelayedAcousticQueue<T> {
	public static final double SPEED_OF_SOUND_MPS = 343.0;
	public static final double IMMEDIATE_RADIUS_M = 8.0;
	public static final double MAX_DELAY_S = 3.0;
	public static final int DEFAULT_MAX_QUEUED = 256;

	private record Entry<T>(double fireAtS, long seq, T payload) implements Comparable<Entry<T>> {
		@Override
		public int compareTo(Entry<T> other) {
			int cmp = Double.compare(this.fireAtS, other.fireAtS);
			return cmp != 0 ? cmp : Long.compare(this.seq, other.seq);
		}
	}

	private final PriorityQueue<Entry<T>> queue = new PriorityQueue<>();
	private final int maxQueued;
	private double clockS;
	private long nextSeq;

	public DelayedAcousticQueue() {
		this(DEFAULT_MAX_QUEUED);
	}

	public DelayedAcousticQueue(int maxQueued) {
		this.maxQueued = Math.max(8, maxQueued);
	}

	/**
	 * Exact physical propagation delay in seconds: {@code 0.0 s} for {@code dist < 8.0 m},
	 * {@code dist / 343.0 s} for {@code dist >= 8.0 m}.
	 */
	public static double delaySeconds(double distanceM) {
		if (!Double.isFinite(distanceM) || distanceM < IMMEDIATE_RADIUS_M) {
			return 0.0;
		}
		return Math.min(distanceM / SPEED_OF_SOUND_MPS, MAX_DELAY_S);
	}

	/**
	 * Schedules {@code payload} using exact {@link #delaySeconds(double)} for {@code distanceM}.
	 *
	 * @return scheduled arrival delay in seconds
	 */
	public double enqueueByDistance(double distanceM, T payload) {
		double delay = delaySeconds(distanceM);
		enqueueWithDelay(delay, payload);
		return delay;
	}

	/**
	 * Schedules {@code payload} to fire after {@code delayS} seconds on this queue's monotonic clock.
	 */
	public void enqueueWithDelay(double delayS, T payload) {
		Objects.requireNonNull(payload, "payload");
		double safeDelay = Double.isFinite(delayS) ? Math.clamp(delayS, 0.0, MAX_DELAY_S) : 0.0;
		if (queue.size() >= maxQueued) {
			queue.poll();
		}
		queue.add(new Entry<>(clockS + safeDelay, ++nextSeq, payload));
	}

	/**
	 * Advances the queue clock by {@code dtS} seconds and drains all due payloads in exact arrival order.
	 */
	public List<T> drainDue(float dtS) {
		if (Float.isFinite(dtS) && dtS > 0.0f) {
			clockS += dtS;
		}
		if (queue.isEmpty() || queue.peek().fireAtS() > clockS + 1e-9) {
			return List.of();
		}
		List<T> due = new ArrayList<>();
		while (!queue.isEmpty() && queue.peek().fireAtS() <= clockS + 1e-9) {
			due.add(queue.poll().payload());
		}
		return due;
	}

	public int pendingCount() {
		return queue.size();
	}

	public boolean isEmpty() {
		return queue.isEmpty();
	}

	public double clockS() {
		return clockS;
	}

	public void clear() {
		queue.clear();
		clockS = 0.0;
		nextSeq = 0L;
	}
}
