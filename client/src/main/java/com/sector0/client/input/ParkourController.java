package com.sector0.client.input;

import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;

/**
 * Pure client-side 3-move tactical parkour solver &amp; smooth kinematic arc controller:
 * <ol>
 *   <li><b>1-Block Close Mantle ({@code MANTLE_1B})</b>: flush ({@code <= 0.65 m}) against a 1-block ledge
 *       while grounded + holding Forward + pressing Space -> smooth hand-on-ledge climb up (further away
 *       executes a normal jump).</li>
 *   <li><b>1-Block Vault ({@code VAULT_1B})</b>: flush ({@code <= 0.72 m}) against a standalone 1-block
 *       obstacle with clear air on top AND clear air behind -> smooth hand-plant vault straight over to far side.</li>
 *   <li><b>2-Block Wall Climb ({@code CLIMB_2B})</b>: facing a 2-block wall ({@code <= 42 deg}, {@code <= 0.78 m}),
 *       jump and press Space a second time mid-air ({@code ledgeTop - feetY in [0.25, 1.65] m}, strictly rejecting
 *       3-block walls!) -> double-hand ledge grab &amp; haul-up onto the 2-block top.</li>
 * </ol>
 */
public final class ParkourController {
	public static final double PLAYER_HALF_WIDTH_M = 0.30;
	public static final double MANTLE_MAX_DIST_M = 0.65;
	public static final double VAULT_MAX_DIST_M = 0.72;
	public static final double CLIMB_2B_MAX_DIST_M = 0.78;
	public static final double CLIMB_2B_MIN_LEDGE_ABOVE_FEET_M = 0.25;
	public static final double CLIMB_2B_MAX_LEDGE_ABOVE_FEET_M = 1.65;
	public static final double CLIMB_2B_MAX_YAW_DOT = Math.cos(Math.toRadians(42.0));

	public static final float MANTLE_DURATION_S = 0.42f;
	public static final float VAULT_DURATION_S = 0.48f;
	public static final float CLIMB_2B_DURATION_S = 0.94f;
	public static final long EFFORT_GRUNT_COOLDOWN_MS = 8000L;
	private static final float POST_COOLDOWN_S = 0.16f;
	private static final float POST_LANDING_GRACE_S = 0.40f;

	public enum MoveKind {
		NONE(Sector0Messages.BODY_ACTION_NONE, -1, 0.0f, 0.0f, 0.0f),
		MANTLE_1B(Sector0Messages.BODY_ACTION_MANTLE_1B, Sector0Messages.MOVEMENT_EVENT_MANTLE_1B, MANTLE_DURATION_S, 8.0f, 6.0f),
		VAULT_1B(Sector0Messages.BODY_ACTION_VAULT_1B, Sector0Messages.MOVEMENT_EVENT_VAULT_1B, VAULT_DURATION_S, 11.0f, 9.0f),
		CLIMB_2B(Sector0Messages.BODY_ACTION_CLIMB_2B, Sector0Messages.MOVEMENT_EVENT_CLIMB_2B, CLIMB_2B_DURATION_S, 16.0f, 18.0f);

		private final int bodyActionKind;
		private final int movementEventKind;
		private final float durationS;
		private final float legStaminaCost;
		private final float armStaminaCost;

		MoveKind(int bodyActionKind, int movementEventKind, float durationS, float legStaminaCost, float armStaminaCost) {
			this.bodyActionKind = bodyActionKind;
			this.movementEventKind = movementEventKind;
			this.durationS = durationS;
			this.legStaminaCost = legStaminaCost;
			this.armStaminaCost = armStaminaCost;
		}

		public int bodyActionKind() {
			return bodyActionKind;
		}

		public int movementEventKind() {
			return movementEventKind;
		}

		public float durationS() {
			return durationS;
		}

		public float legStaminaCost() {
			return legStaminaCost;
		}

		public float armStaminaCost() {
			return armStaminaCost;
		}
	}

	public record ProbeResult(
		MoveKind kind,
		int blockX,
		int blockY,
		int blockZ,
		int ledgeTopY,
		double apexX,
		double apexY,
		double apexZ,
		double targetX,
		double targetY,
		double targetZ,
		float dirX,
		float dirZ
	) {
		public static final ProbeResult NONE = new ProbeResult(
			MoveKind.NONE, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, -1
		);

		public boolean isValid() {
			return kind != MoveKind.NONE;
		}
	}

	private MoveKind activeKind = MoveKind.NONE;
	private float elapsedS;
	private float renderElapsedS;
	private long lastRenderNs;
	private float durationS;
	private double startX;
	private double startY;
	private double startZ;
	private double apexX;
	private double apexY;
	private double apexZ;
	private double targetX;
	private double targetY;
	private double targetZ;
	private float dirX;
	private float dirZ = -1.0f;
	private boolean hasLedgeAnchors;
	private final double[] ledgeLeftWorld = new double[3];
	private final double[] ledgeRightWorld = new double[3];
	private float cooldownS;
	private float landingGraceS;
	private boolean airborneReleasedSpace;
	private boolean gruntEvaluatedThisMove;
	private long lastEffortGruntMs;
	private int gruntSequence;

	/**
	 * Probes grounded 1-block obstacle ahead: returns {@link MoveKind#VAULT_1B} for standalone open-back
	 * obstacles ({@code <= 0.72 m}), {@link MoveKind#MANTLE_1B} for close solid-backed ledges ({@code <= 0.65 m}),
	 * or {@link ProbeResult#NONE} when far away / ceiling blocked (allowing a normal jump!).
	 */
	public static ProbeResult probeGrounded(
		double px,
		double py,
		double pz,
		float yawDeg,
		boolean forwardPressed,
		SolidBlockQuery solid
	) {
		if (!forwardPressed || solid == null
			|| !Double.isFinite(px) || !Double.isFinite(py) || !Double.isFinite(pz)
			|| !Float.isFinite(yawDeg)) {
			return ProbeResult.NONE;
		}
		double yawRad = Math.toRadians(yawDeg);
		double fx = -Math.sin(yawRad);
		double fz = Math.cos(yawRad);
		int[] step = dominantCardinal(fx, fz);
		int selfBx = (int) Math.floor(px);
		int selfBz = (int) Math.floor(pz);
		int baseY = (int) Math.floor(py + 0.05);

		// Ceiling above player's own column must be clear to rise 1 block
		if (solid.isSolid(selfBx, baseY + 2, selfBz)) {
			return ProbeResult.NONE;
		}

		for (int i = 0; i < 8; i++) {
			double d = 0.34 + i * 0.10;
			int bx = (int) Math.floor(px + fx * d);
			int bz = (int) Math.floor(pz + fz * d);
			if (bx == selfBx && bz == selfBz) {
				continue;
			}
			if (!solid.isSolid(bx, baseY, bz)) {
				continue;
			}
			double frontDist = horizontalDistToBlockFront(px, pz, bx, bz, fx, fz);
			if (frontDist > VAULT_MAX_DIST_M) {
				return ProbeResult.NONE;
			}
			// Must have full 2-block standing headroom above obstacle
			if (solid.isSolid(bx, baseY + 1, bz) || solid.isSolid(bx, baseY + 2, bz)) {
				return ProbeResult.NONE;
			}

			int farX = bx + step[0];
			int farZ = bz + step[1];
			boolean farClear = !solid.isSolid(farX, baseY, farZ)
				&& !solid.isSolid(farX, baseY + 1, farZ)
				&& !solid.isSolid(farX, baseY + 2, farZ);

			// Preserve player's lateral offset along the obstacle edge for natural feel
			double crossX = step[0] == 0 ? clampToBlockInterior(px, bx) : (bx + 0.5);
			double crossZ = step[1] == 0 ? clampToBlockInterior(pz, bz) : (bz + 0.5);

			if (farClear) {
				double farTx = step[0] == 0 ? crossX : (farX + 0.5);
				double farTz = step[1] == 0 ? crossZ : (farZ + 0.5);
				double farTy = solid.isSolid(farX, baseY - 1, farZ) ? (baseY + 0.02) : (baseY + 0.14);
				return new ProbeResult(
					MoveKind.VAULT_1B, bx, baseY, bz, baseY + 1,
					crossX, baseY + 1.18, crossZ,
					farTx, farTy, farTz,
					(float) fx, (float) fz
				);
			}

			if (frontDist > MANTLE_MAX_DIST_M) {
				return ProbeResult.NONE;
			}
			double tx = step[0] == 0 ? crossX : (bx + 0.5 - step[0] * 0.12);
			double tz = step[1] == 0 ? crossZ : (bz + 0.5 - step[1] * 0.12);
			return new ProbeResult(
				MoveKind.MANTLE_1B, bx, baseY, bz, baseY + 1,
				(px + tx) * 0.5, baseY + 1.05, (pz + tz) * 0.5,
				tx, baseY + 1.01, tz,
				(float) fx, (float) fz
			);
		}
		return ProbeResult.NONE;
	}

	/**
	 * Probes a 2-block wall ahead while airborne (triggered on the player's second Space press near the wall).
	 * Strictly requires looking toward the wall ({@code <= 42 deg}) and {@code ledgeTop - feetY in [0.25, 1.65] m},
	 * guaranteeing 3-block walls are always rejected while 2-block walls respond smoothly across the jump arc.
	 */
	public static ProbeResult probeAirborneClimb2B(
		double px,
		double py,
		double pz,
		float yawDeg,
		SolidBlockQuery solid
	) {
		if (solid == null || !Double.isFinite(px) || !Double.isFinite(py) || !Double.isFinite(pz)
			|| !Float.isFinite(yawDeg)) {
			return ProbeResult.NONE;
		}
		double yawRad = Math.toRadians(yawDeg);
		double fx = -Math.sin(yawRad);
		double fz = Math.cos(yawRad);
		int selfBx = (int) Math.floor(px);
		int selfBz = (int) Math.floor(pz);

		for (int i = 0; i < 8; i++) {
			double d = 0.34 + i * 0.10;
			int bx = (int) Math.floor(px + fx * d);
			int bz = (int) Math.floor(pz + fz * d);
			if (bx == selfBx && bz == selfBz) {
				continue;
			}
			// Verify look vector points toward this wall face within <= 42 degrees!
			int wdx = Integer.compare(bx, selfBx);
			int wdz = Integer.compare(bz, selfBz);
			if (wdx != 0 && wdz != 0) {
				if (Math.abs(fx) >= Math.abs(fz)) {
					wdz = 0;
				} else {
					wdx = 0;
				}
			}
			double wallFaceDot = fx * wdx + fz * wdz;
			if (wallFaceDot < CLIMB_2B_MAX_YAW_DOT) {
				continue;
			}
			int[] step = new int[] {wdx, wdz};
			double frontDist = horizontalDistToBlockFront(px, pz, bx, bz, fx, fz);
			if (frontDist > CLIMB_2B_MAX_DIST_M) {
				continue;
			}
			int minTop = (int) Math.ceil(py + CLIMB_2B_MIN_LEDGE_ABOVE_FEET_M);
			int maxTop = (int) Math.floor(py + CLIMB_2B_MAX_LEDGE_ABOVE_FEET_M);
			for (int ledgeTopY = minTop; ledgeTopY <= maxTop; ledgeTopY++) {
				double rel = ledgeTopY - py;
				if (rel < CLIMB_2B_MIN_LEDGE_ABOVE_FEET_M || rel > CLIMB_2B_MAX_LEDGE_ABOVE_FEET_M) {
					continue;
				}
				int topBlockY = ledgeTopY - 1;
				int lowerBlockY = ledgeTopY - 2;
				if (!solid.isSolid(bx, topBlockY, bz) || !solid.isSolid(bx, lowerBlockY, bz)) {
					continue;
				}
				if (solid.isSolid(bx, ledgeTopY, bz)
					|| solid.isSolid(bx, ledgeTopY + 1, bz)
					|| solid.isSolid(selfBx, ledgeTopY, selfBz)) {
					continue;
				}
				double crossX = step[0] == 0 ? clampToBlockInterior(px, bx) : (bx + 0.5 - step[0] * 0.10);
				double crossZ = step[1] == 0 ? clampToBlockInterior(pz, bz) : (bz + 0.5 - step[1] * 0.10);
				double edgeX = step[0] == 0 ? crossX : (bx + 0.5 - step[0] * 0.62);
				double edgeZ = step[1] == 0 ? crossZ : (bz + 0.5 - step[1] * 0.62);
				return new ProbeResult(
					MoveKind.CLIMB_2B, bx, topBlockY, bz, ledgeTopY,
					edgeX, ledgeTopY - 0.12, edgeZ,
					crossX, ledgeTopY + 0.01, crossZ,
					(float) fx, (float) fz
				);
			}
		}
		return ProbeResult.NONE;
	}

	/**
	 * Tracks Space release while airborne so holding Space from a normal jump never auto-triggers
	 * {@code CLIMB_2B} — the player must explicitly press Space a second time mid-air.
	 */
	public void updateAirborneSpaceState(boolean onGround, boolean spaceDown) {
		if (onGround) {
			airborneReleasedSpace = false;
		} else if (!spaceDown) {
			airborneReleasedSpace = true;
		}
	}

	public boolean isReadyForAirborneDoubleSpace() {
		return airborneReleasedSpace && !isActive() && cooldownS <= 0.0f;
	}

	public boolean canStart() {
		return !isActive() && cooldownS <= 0.0f;
	}

	public boolean start(ProbeResult probe, double curX, double curY, double curZ) {
		return start(probe, curX, curY, curZ, 0.0f);
	}

	public boolean start(ProbeResult probe, double curX, double curY, double curZ, float totalGearKg) {
		if (probe == null || !probe.isValid() || !canStart()) {
			return false;
		}
		float safeKg = Float.isFinite(totalGearKg) ? Math.clamp(totalGearKg, 0.0f, 35.0f) : 0.0f;
		float weightScale = probe.kind() == MoveKind.CLIMB_2B
			? (1.0f + Math.clamp(safeKg / 26.0f, 0.0f, 0.22f))
			: (1.0f + Math.clamp(safeKg / 45.0f, 0.0f, 0.10f));
		this.activeKind = probe.kind();
		this.elapsedS = 0.0f;
		this.renderElapsedS = 0.0f;
		this.lastRenderNs = System.nanoTime();
		this.durationS = probe.kind().durationS() * weightScale;
		this.startX = curX;
		this.startY = curY;
		this.startZ = curZ;
		this.apexX = probe.apexX();
		this.apexY = probe.apexY();
		this.apexZ = probe.apexZ();
		this.targetX = probe.targetX();
		this.targetY = probe.targetY();
		this.targetZ = probe.targetZ();
		this.dirX = probe.dirX();
		this.dirZ = probe.dirZ();
		this.hasLedgeAnchors = computeLedgeHandAnchorsWorld(probe, curX, curZ, this.ledgeLeftWorld, this.ledgeRightWorld);
		this.airborneReleasedSpace = false;
		this.gruntEvaluatedThisMove = false;
		return true;
	}

	/**
	 * Computes world-space left and right palm contact points anchored directly onto the top front rim
	 * of the probed block ({@code Y = ledgeTopY + 0.035}) so 2-bone arm IK plants hands physically onto
	 * the obstacle edge while the body rises, pulls up, or vaults over.
	 */
	public static boolean computeLedgeHandAnchorsWorld(
		ProbeResult probe,
		double playerX,
		double playerZ,
		double[] outLeftWorld,
		double[] outRightWorld
	) {
		if (probe == null || !probe.isValid() || outLeftWorld == null || outRightWorld == null
			|| outLeftWorld.length < 3 || outRightWorld.length < 3) {
			return false;
		}
		int[] step = dominantCardinal(probe.dirX(), probe.dirZ());
		double rightX = -step[1];
		double rightZ = step[0];
		double edgeY = probe.ledgeTopY() + 0.035;
		double centerX;
		double centerZ;
		if (step[0] != 0) {
			centerX = step[0] > 0 ? (probe.blockX() + 0.10) : (probe.blockX() + 0.90);
			centerZ = clampToBlockInterior(playerZ, probe.blockZ());
		} else {
			centerX = clampToBlockInterior(playerX, probe.blockX());
			centerZ = step[1] > 0 ? (probe.blockZ() + 0.10) : (probe.blockZ() + 0.90);
		}
		if (probe.kind() == MoveKind.VAULT_1B) {
			// Speed-vault plants the left palm squarely on top of the barrier block!
			double insetX = centerX + step[0] * 0.24;
			double insetZ = centerZ + step[1] * 0.24;
			outLeftWorld[0] = insetX - rightX * 0.14;
			outLeftWorld[1] = edgeY;
			outLeftWorld[2] = insetZ - rightZ * 0.14;
			outRightWorld[0] = insetX + rightX * 0.28;
			outRightWorld[1] = edgeY + 0.25;
			outRightWorld[2] = insetZ + rightZ * 0.28;
			return true;
		}
		double halfSpan = 0.24;
		outLeftWorld[0] = centerX - rightX * halfSpan;
		outLeftWorld[1] = edgeY;
		outLeftWorld[2] = centerZ - rightZ * halfSpan;
		outRightWorld[0] = centerX + rightX * halfSpan;
		outRightWorld[1] = edgeY;
		outRightWorld[2] = centerZ + rightZ * halfSpan;
		return true;
	}

	/**
	 * Pure occasional effort-grunt predicate (rate-limited with {@value #EFFORT_GRUNT_COOLDOWN_MS} ms cooldown
	 * so parkour effort vocals feel organic and restrained, never repetitive).
	 */
	public static boolean shouldTriggerEffortGrunt(
		MoveKind kind,
		long nowMs,
		long lastGruntMs,
		float legStamina01,
		float totalGearKg,
		int rollSeed
	) {
		if (kind == null || kind == MoveKind.NONE) {
			return false;
		}
		if (lastGruntMs > 0L && (nowMs - lastGruntMs) < EFFORT_GRUNT_COOLDOWN_MS) {
			return false;
		}
		float chance = switch (kind) {
			case CLIMB_2B -> 0.55f;
			case VAULT_1B -> 0.30f;
			case MANTLE_1B -> 0.24f;
			default -> 0.0f;
		};
		if (Float.isFinite(legStamina01) && legStamina01 < 0.45f) {
			chance += 0.16f;
		}
		if (Float.isFinite(totalGearKg) && totalGearKg >= 12.0f) {
			chance += 0.12f;
		}
		int bucket = Math.floorMod(rollSeed * 1103515245 + 12345, 100);
		return bucket < Math.round(Math.clamp(chance, 0.0f, 0.85f) * 100.0f);
	}

	/**
	 * Polls once per parkour move at the physical exertion peak (pull-up heave for {@code CLIMB_2B},
	 * palm push-off for {@code MANTLE_1B}/{@code VAULT_1B}) and returns true when an occasional grunt should play.
	 */
	public boolean pollEffortGruntAtExertionPeak(long nowMs, float legStamina01, float totalGearKg) {
		if (!isActive() || gruntEvaluatedThisMove) {
			return false;
		}
		float peakThreshold = activeKind == MoveKind.CLIMB_2B ? 0.26f : 0.14f;
		if (progress01() < peakThreshold) {
			return false;
		}
		gruntEvaluatedThisMove = true;
		gruntSequence++;
		int seed = gruntSequence * 31 + (int) (nowMs & 0xFFFFL);
		if (shouldTriggerEffortGrunt(activeKind, nowMs, lastEffortGruntMs, legStamina01, totalGearKg, seed)) {
			lastEffortGruntMs = nowMs;
			return true;
		}
		return false;
	}

	public void cancel() {
		if (activeKind != MoveKind.NONE) {
			activeKind = MoveKind.NONE;
			elapsedS = 0.0f;
			renderElapsedS = 0.0f;
			durationS = 0.0f;
			hasLedgeAnchors = false;
			cooldownS = POST_COOLDOWN_S;
			landingGraceS = POST_LANDING_GRACE_S;
		}
	}

	public void reset() {
		activeKind = MoveKind.NONE;
		elapsedS = 0.0f;
		renderElapsedS = 0.0f;
		lastRenderNs = 0L;
		durationS = 0.0f;
		hasLedgeAnchors = false;
		cooldownS = 0.0f;
		landingGraceS = 0.0f;
		airborneReleasedSpace = false;
	}

	/**
	 * Monotonic high-FPS render-frame clock advance (144+ Hz) so parkour skeletal animations,
	 * world-locked hand IK, and camera tilt match the smoothness of locomotion instead of 20 Hz ticks.
	 */
	public void stepRenderFrame(long nowNs) {
		if (activeKind == MoveKind.NONE || durationS <= 1e-4f) {
			lastRenderNs = nowNs;
			return;
		}
		if (lastRenderNs == 0L || nowNs <= lastRenderNs) {
			lastRenderNs = nowNs;
			renderElapsedS = Math.max(renderElapsedS, elapsedS);
			return;
		}
		float dtS = Math.clamp((nowNs - lastRenderNs) * 1e-9f, 0.0f, 0.05f);
		lastRenderNs = nowNs;
		// Advance smoothly ahead of the 20 Hz tick floor, capped at +0.055 s lead so we never overshoot the tick arc.
		float maxLead = Math.min(durationS, elapsedS + 0.055f);
		renderElapsedS = Math.clamp(Math.max(elapsedS, renderElapsedS + dtS), 0.0f, maxLead);
	}

	public boolean copyLedgeHandAnchorsWorld(double[] outLeftWorld, double[] outRightWorld) {
		if (!isActive() || !hasLedgeAnchors || outLeftWorld == null || outRightWorld == null
			|| outLeftWorld.length < 3 || outRightWorld.length < 3) {
			return false;
		}
		System.arraycopy(ledgeLeftWorld, 0, outLeftWorld, 0, 3);
		System.arraycopy(ledgeRightWorld, 0, outRightWorld, 0, 3);
		return true;
	}

	/**
	 * Advances cooldown/grace timers and, when active, returns the interpolated world position {@code [x, y, z]}
	 * along the 2-phase cubic arc (or {@code null} when inactive or aborted due to sudden ceiling collision).
	 */
	public double[] step(float dtS, SolidBlockQuery solid) {
		float dt = Float.isFinite(dtS) ? Math.clamp(dtS, 0.0f, 0.10f) : 0.0f;
		if (cooldownS > 0.0f) {
			cooldownS = Math.max(0.0f, cooldownS - dt);
		}
		if (landingGraceS > 0.0f) {
			landingGraceS = Math.max(0.0f, landingGraceS - dt);
		}
		if (activeKind == MoveKind.NONE || durationS <= 1e-4f) {
			return null;
		}
		elapsedS += dt;
		renderElapsedS = Math.max(renderElapsedS, Math.min(elapsedS, durationS));
		float p = Math.clamp(elapsedS / durationS, 0.0f, 1.0f);
		double[] pos = evaluatePositionAt(p);
		// Anti-clip safety: abort cleanly if a solid block occupies head space at the interpolated point
		if (solid != null && solid.isSolid((int) Math.floor(pos[0]), (int) Math.floor(pos[1] + 1.55), (int) Math.floor(pos[2]))) {
			cancel();
			return null;
		}
		if (elapsedS >= durationS) {
			activeKind = MoveKind.NONE;
			elapsedS = 0.0f;
			renderElapsedS = 0.0f;
			durationS = 0.0f;
			hasLedgeAnchors = false;
			cooldownS = POST_COOLDOWN_S;
			landingGraceS = POST_LANDING_GRACE_S;
			return new double[] {targetX, targetY, targetZ};
		}
		return pos;
	}

	public double[] evaluatePositionAt(float progress01) {
		float p = Math.clamp(Float.isFinite(progress01) ? progress01 : 0.0f, 0.0f, 1.0f);
		float split = activeKind == MoveKind.CLIMB_2B ? 0.62f : 0.48f;
		if (p <= split) {
			float u = smoothstep(p / split);
			return new double[] {
				lerp(startX, apexX, u),
				lerp(startY, apexY, u),
				lerp(startZ, apexZ, u)
			};
		}
		float u = smoothstep((p - split) / (1.0f - split));
		return new double[] {
			lerp(apexX, targetX, u),
			lerp(apexY, targetY, u),
			lerp(apexZ, targetZ, u)
		};
	}

	public boolean isActive() {
		return activeKind != MoveKind.NONE;
	}

	public MoveKind activeKind() {
		return activeKind;
	}

	public int activeBodyActionKind() {
		return activeKind.bodyActionKind();
	}

	public float progress01() {
		if (activeKind == MoveKind.NONE || durationS <= 1e-4f) {
			return 0.0f;
		}
		return Math.clamp(Math.max(elapsedS, renderElapsedS) / durationS, 0.0f, 1.0f);
	}

	public float dirX() {
		return dirX;
	}

	public float dirZ() {
		return dirZ;
	}

	public boolean isLandingAudioSuppressed() {
		return isActive() || landingGraceS > 0.0f;
	}

	/** Subtle 1P camera lift/nod during parkour (degrees, positive = pitch down). */
	public float cameraPitchOffsetDeg() {
		if (!isActive()) {
			return 0.0f;
		}
		float p = progress01();
		float arch = (float) Math.sin(p * Math.PI);
		return switch (activeKind) {
			case MANTLE_1B -> 6.5f * arch - 2.5f * (float) Math.sin(p * Math.PI * 2.0);
			case VAULT_1B -> 8.5f * arch;
			case CLIMB_2B -> -8.0f * (float) Math.sin(Math.min(p / 0.45f, 1.0f) * Math.PI)
				+ 10.5f * smoothstep(Math.clamp((p - 0.38f) / 0.42f, 0.0f, 1.0f)) * (1.0f - smoothstep(Math.clamp((p - 0.78f) / 0.22f, 0.0f, 1.0f)));
			default -> 0.0f;
		};
	}

	/** Expressive 1P camera shoulder bank during vault/climb (degrees). */
	public float cameraRollOffsetDeg() {
		if (!isActive()) {
			return 0.0f;
		}
		float p = progress01();
		float arch = (float) Math.sin(p * Math.PI);
		return switch (activeKind) {
			case MANTLE_1B -> -3.8f * arch;
			case VAULT_1B -> -9.5f * arch;
			case CLIMB_2B -> 4.2f * (float) Math.sin(p * Math.PI * 2.0);
			default -> 0.0f;
		};
	}

	private static double horizontalDistToBlockFront(
		double px, double pz, int bx, int bz, double fx, double fz
	) {
		double cx = Math.clamp(px, bx, bx + 1.0);
		double cz = Math.clamp(pz, bz, bz + 1.0);
		double dx = cx - px;
		double dz = cz - pz;
		double raw = Math.hypot(dx, dz);
		if (dx * fx + dz * fz < -0.05 && raw > 0.05) {
			return Double.POSITIVE_INFINITY;
		}
		return Math.max(0.0, raw - PLAYER_HALF_WIDTH_M);
	}

	private static int[] dominantCardinal(double fx, double fz) {
		if (Math.abs(fx) >= Math.abs(fz)) {
			return new int[] {fx >= 0.0 ? 1 : -1, 0};
		}
		return new int[] {0, fz >= 0.0 ? 1 : -1};
	}

	private static double clampToBlockInterior(double p, int b) {
		return Math.clamp(p, b + 0.24, b + 0.76);
	}

	private static float smoothstep(float x) {
		float u = Math.clamp(x, 0.0f, 1.0f);
		return u * u * (3.0f - 2.0f * u);
	}

	private static double lerp(double a, double b, double t) {
		return a + (b - a) * t;
	}
}
