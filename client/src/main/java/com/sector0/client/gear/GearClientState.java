package com.sector0.client.gear;

import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.PlayerGearSync;
import com.sector0.client.render.ArticulatedPlayerPose.BonePose;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Per-player smooth animation kinematics, secondary spring physics, audio foley scheduler, and
 * pure testable pose math for Block 5 volumetric armor, insertable plates, backpacks, and NVG.
 */
public final class GearClientState {
	public enum GearFoleyKind {
		VEST_VELCRO,
		HELMET_BUCKLE,
		PLATE_SLIDE_CERAMIC,
		PLATE_SLIDE_STEEL,
		PLATE_SLIDE_UHMWPE,
		BACKPACK_ZIP_OPEN,
		BACKPACK_ZIP_CLOSE,
		RATTLE_HEAVY
	}

	public record GearFoleyEvent(int entityId, GearFoleyKind kind, float gain, float pitch) {
	}

	/**
	 * Backpack world-local pull-off-back arc in torso coordinates (meters, {@code +Y=UP, -Z=FRONT, -X=RIGHT}).
	 * At {@code pullT=0}, pack rests cleanly on the back with vest clearance; at {@code pullT=1}, pack sits
	 * open in front of the torso with {@code flap_top} hinged to {@code -105 deg} and zero torso/vest clipping.
	 */
	public record BackpackArcPose(
		float txM,
		float tyM,
		float tzM,
		float pitchDeg,
		float yawDeg,
		float rollDeg,
		float flapOpenDeg,
		float strapHide01
	) {
	}

	/**
	 * 5A tactile plate-swap kinematics for vest flap & sliding ballistic plate.
	 */
	public record PlateSwapKinematics(
		float flapOpenDeg,
		float plateSlideY_u,
		float plateSlideZ_u,
		boolean showNewPlate,
		boolean plateVisible
	) {
	}

	/**
	 * Third-person two-handed arm pose override while donning/doffing armor, swapping plates,
	 * or swinging/holding the backpack open in front of the chest.
	 */
	public record ThirdPersonGearArms(
		BonePose rightArmUpper,
		BonePose rightArmLower,
		BonePose leftArmUpper,
		BonePose leftArmLower,
		float torsoPitchBiasDeg,
		float headPitchBiasDeg
	) {
	}

	public static final class EntityGearAnim {
		public int lastActionKind = Sector0Messages.GEAR_ACTION_NONE;
		public float smoothActionT;
		public float targetActionT;
		public float backpackPullT;
		public float backpackFlapDeg;
		public float frontFlapDeg;
		public float backFlapDeg;
		public float nvgFlip01;
		public float packSpringPos;
		public float packSpringVel;
		public float prevWalkPhase;
		public float rattleCooldownS;
		public boolean firedStage1;
		public boolean firedStage2;
		public boolean firedStage3;
		public String previewGearId = "";
		public String prevHelmetId = "";
		public String prevVestId = "";
		public String prevBackpackId = "";
	}

	private final Map<Integer, EntityGearAnim> perEntity = new ConcurrentHashMap<>();
	private final List<GearFoleyEvent> pendingFoley = new ArrayList<>();
	private long lastFrameNs;
	private volatile long lastRenderFrameNs;

	// Local UI/preview hint when player initiates an action before the next 20 Hz server tick arrives
	private volatile String pendingLocalItemHint = "";

	public synchronized void clear() {
		perEntity.clear();
		pendingFoley.clear();
		lastFrameNs = 0L;
		lastRenderFrameNs = 0L;
		pendingLocalItemHint = "";
	}

	public void setPendingLocalItemHint(String itemId) {
		this.pendingLocalItemHint = itemId == null ? "" : itemId;
	}

	public String pendingLocalItemHint() {
		return pendingLocalItemHint;
	}

	public EntityGearAnim stateFor(int entityId) {
		return perEntity.computeIfAbsent(entityId, k -> new EntityGearAnim());
	}

	public synchronized List<GearFoleyEvent> drainPendingFoley() {
		if (pendingFoley.isEmpty()) {
			return List.of();
		}
		List<GearFoleyEvent> copy = List.copyOf(pendingFoley);
		pendingFoley.clear();
		return copy;
	}

	public float stepFrameDeltaSec() {
		long now = System.nanoTime();
		float dt = lastFrameNs == 0L ? 0.016f : Math.clamp((now - lastFrameNs) * 1e-9f, 0.001f, 0.05f);
		lastFrameNs = now;
		return dt;
	}

	public boolean isRenderFrameDriven(long nowNs) {
		long prev = lastRenderFrameNs;
		return prev != 0L && (nowNs - prev) < 150_000_000L;
	}

	/**
	 * Steps all visible players' gear equip/plate/backpack/NVG animations at full monitor refresh rate
	 * (60–144+ FPS) so helmet/vest/plate/backpack actions stay silky-smooth instead of stepping at 20 Hz.
	 */
	public void stepRenderFrame(
		long frameNs,
		com.sector0.client.state.ClientWorldState worldState,
		net.minecraft.client.Minecraft mc
	) {
		if (worldState == null || mc == null || mc.level == null || mc.isPaused()) {
			lastRenderFrameNs = 0L;
			return;
		}
		long prev = lastRenderFrameNs;
		lastRenderFrameNs = frameNs;
		float dtS = prev == 0L ? (1.0f / 60.0f) : Math.clamp((frameNs - prev) * 1e-9f, 0.0005f, 0.05f);
		for (var p : mc.level.players()) {
			var sync = worldState.playerGear(p.getId()).orElse(null);
			float walkSpeed = p.walkAnimation.speed();
			float walkPhase = p.walkAnimation.position();
			boolean sprinting = p.isSprinting();
			float totalKg = sync != null ? sync.totalGearKgQ() / 100.0f : 0.0f;
			tickEntity(p.getId(), sync, dtS, walkSpeed, walkPhase, sprinting, 0.0f, totalKg);
		}
	}

	/**
	 * Advances per-entity smooth gear animation state, secondary pack spring physics, and milestone audio foley.
	 */
	public void tickEntity(
		int entityId,
		PlayerGearSync sync,
		float dtS,
		float walkSpeed01,
		float walkPhase,
		boolean sprinting,
		float landingImpulse,
		float totalGearKg
	) {
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		float safeDt = Math.min(dtS, 0.05f);
		EntityGearAnim st = stateFor(entityId);
		if (sync == null) {
			st.lastActionKind = Sector0Messages.GEAR_ACTION_NONE;
			st.smoothActionT = 0.0f;
			st.backpackPullT = moveToward(st.backpackPullT, 0.0f, safeDt * 3.0f);
			st.backpackFlapDeg = moveToward(st.backpackFlapDeg, 0.0f, safeDt * 280.0f);
			st.frontFlapDeg = moveToward(st.frontFlapDeg, 0.0f, safeDt * 320.0f);
			st.backFlapDeg = moveToward(st.backFlapDeg, 0.0f, safeDt * 320.0f);
			st.nvgFlip01 = moveToward(st.nvgFlip01, 0.0f, safeDt * 4.5f);
			return;
		}

		int act = sync.activeActionKind();
		float serverT = Math.clamp(sync.activeActionProgressQ() / 255.0f, 0.0f, 1.0f);
		if (act != st.lastActionKind) {
			st.lastActionKind = act;
			st.smoothActionT = act == Sector0Messages.GEAR_ACTION_NONE ? 0.0f : serverT;
			st.targetActionT = st.smoothActionT;
			st.firedStage1 = false;
			st.firedStage2 = false;
			st.firedStage3 = false;
			if (!sync.helmetId().isEmpty()) {
				st.prevHelmetId = sync.helmetId();
			}
			if (!sync.vestId().isEmpty()) {
				st.prevVestId = sync.vestId();
			}
			if (!sync.backpackId().isEmpty()) {
				st.prevBackpackId = sync.backpackId();
			}
		} else if (act != Sector0Messages.GEAR_ACTION_NONE) {
			float dur = actionDurationSec(act);
			float baseRate = 1.0f / Math.max(dur, 0.15f);
			// Advance monotonically at full monitor FPS — NEVER yank smoothActionT backward toward stale 20 Hz serverT!
			st.targetActionT = Math.max(serverT, st.targetActionT);
			float drift = st.smoothActionT - st.targetActionT;
			float rateScale = drift > 0.14f ? 0.45f : (drift < -0.06f ? 1.35f : 1.0f);
			float predicted = Math.min(1.0f, st.smoothActionT + safeDt * baseRate * rateScale);
			if (st.targetActionT > predicted) {
				float catchup = Math.clamp(safeDt * 8.0f, 0.0f, 0.35f);
				predicted += (st.targetActionT - predicted) * catchup;
			}
			st.smoothActionT = Math.clamp(predicted, 0.0f, 1.0f);
		} else {
			st.smoothActionT = 0.0f;
			st.targetActionT = 0.0f;
		}

		// Fire milestone foley cues at crisp animation beats
		emitMilestoneFoley(entityId, st, sync, act, st.smoothActionT);

		// Backpack pull-off-back and flap hinge (-105 deg open)
		boolean bpOpenFlag = (sync.gearFlags() & Sector0Messages.GEAR_FLAG_BACKPACK_OPEN) != 0;
		float targetPull;
		float targetFlapDeg;
		if (act == Sector0Messages.GEAR_ACTION_OPEN_BACKPACK) {
			targetPull = smoothstep(0.05f, 0.72f, st.smoothActionT);
			targetFlapDeg = 105.0f * smoothstep(0.46f, 0.96f, st.smoothActionT);
		} else if (act == Sector0Messages.GEAR_ACTION_CLOSE_BACKPACK) {
			targetFlapDeg = 105.0f * (1.0f - smoothstep(0.02f, 0.44f, st.smoothActionT));
			targetPull = 1.0f - smoothstep(0.32f, 0.96f, st.smoothActionT);
		} else if (bpOpenFlag && !sync.backpackId().isEmpty()) {
			targetPull = 1.0f;
			targetFlapDeg = 105.0f;
		} else {
			targetPull = 0.0f;
			targetFlapDeg = 0.0f;
		}
		float lerpFast = Math.clamp(1.0f - (float) Math.exp(-22.0f * safeDt), 0.0f, 1.0f);
		st.backpackPullT += (targetPull - st.backpackPullT) * lerpFast;
		st.backpackFlapDeg += (targetFlapDeg - st.backpackFlapDeg) * lerpFast;

		// Vest plate carrier flap animations
		float targetFrontFlap = (sync.gearFlags() & Sector0Messages.GEAR_FLAG_FRONT_FLAP_OPEN) != 0 ? 112.0f : 0.0f;
		float targetBackFlap = (sync.gearFlags() & Sector0Messages.GEAR_FLAG_BACK_FLAP_OPEN) != 0 ? 112.0f : 0.0f;
		if (act == Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE || act == Sector0Messages.GEAR_ACTION_REMOVE_FRONT_PLATE) {
			PlateSwapKinematics kin = computePlateSwapKinematics(
				st.smoothActionT, act == Sector0Messages.GEAR_ACTION_REMOVE_FRONT_PLATE, false
			);
			targetFrontFlap = kin.flapOpenDeg();
		} else if (act == Sector0Messages.GEAR_ACTION_SWAP_BACK_PLATE || act == Sector0Messages.GEAR_ACTION_REMOVE_BACK_PLATE) {
			PlateSwapKinematics kin = computePlateSwapKinematics(
				st.smoothActionT, act == Sector0Messages.GEAR_ACTION_REMOVE_BACK_PLATE, true
			);
			targetBackFlap = kin.flapOpenDeg();
		}
		st.frontFlapDeg += (targetFrontFlap - st.frontFlapDeg) * lerpFast;
		st.backFlapDeg += (targetBackFlap - st.backFlapDeg) * lerpFast;

		// NVG helmet mount flip-down (0 = stowed up, 1 = lowered over eyes)
		boolean nvgOn = (sync.gearFlags() & Sector0Messages.GEAR_FLAG_NVG_ACTIVE) != 0;
		st.nvgFlip01 = moveToward(st.nvgFlip01, nvgOn ? 1.0f : 0.0f, safeDt * 4.2f);

		// Secondary damped spring for worn backpack bounce (±2.5 deg on stride & landing)
		float drive = 0.0f;
		if (st.backpackPullT < 0.15f && !sync.backpackId().isEmpty()) {
			float strideWave = (float) Math.sin(walkPhase * 2.0f);
			drive = strideWave * Math.clamp(walkSpeed01, 0.0f, 1.0f) * (sprinting ? 1.0f : 0.55f);
			if (landingImpulse > 0.05f) {
				st.packSpringVel -= Math.min(landingImpulse, 1.5f) * 8.5f;
			}
		}
		float omega = 14.0f;
		float zeta = 0.42f;
		float acc = omega * omega * (drive - st.packSpringPos) - 2.0f * zeta * omega * st.packSpringVel;
		st.packSpringVel += acc * safeDt;
		st.packSpringPos = Math.clamp(st.packSpringPos + st.packSpringVel * safeDt, -1.6f, 1.6f);

		// Heavy-kit stride rattle when carrying > 26 kg and briskly moving
		st.rattleCooldownS = Math.max(0.0f, st.rattleCooldownS - safeDt);
		if (totalGearKg > 26.0f && walkSpeed01 > 0.45f && st.rattleCooldownS <= 0.0f) {
			double prevStep = Math.floor(st.prevWalkPhase / Math.PI);
			double curStep = Math.floor(walkPhase / Math.PI);
			if (curStep != prevStep) {
				float gain = Math.clamp(0.18f + (totalGearKg - 26.0f) * 0.012f, 0.18f, 0.46f)
					* (sprinting ? 1.15f : 0.72f);
				pushFoley(entityId, GearFoleyKind.RATTLE_HEAVY, gain, 0.94f + (entityId % 5) * 0.03f);
				st.rattleCooldownS = sprinting ? 0.34f : 0.52f;
			}
		}
		st.prevWalkPhase = walkPhase;
	}

	private void emitMilestoneFoley(
		int entityId,
		EntityGearAnim st,
		PlayerGearSync sync,
		int act,
		float t
	) {
		switch (act) {
			case Sector0Messages.GEAR_ACTION_EQUIP_HELMET, Sector0Messages.GEAR_ACTION_UNEQUIP_HELMET -> {
				if (!st.firedStage1 && t >= (act == Sector0Messages.GEAR_ACTION_EQUIP_HELMET ? 0.62f : 0.22f)) {
					st.firedStage1 = true;
					pushFoley(entityId, GearFoleyKind.HELMET_BUCKLE, 0.68f, 1.0f);
				}
			}
			case Sector0Messages.GEAR_ACTION_EQUIP_VEST, Sector0Messages.GEAR_ACTION_UNEQUIP_VEST -> {
				if (!st.firedStage1 && t >= 0.18f) {
					st.firedStage1 = true;
					pushFoley(entityId, GearFoleyKind.VEST_VELCRO, 0.72f, 0.96f);
				}
				if (!st.firedStage2 && t >= 0.74f) {
					st.firedStage2 = true;
					pushFoley(entityId, GearFoleyKind.VEST_VELCRO, 0.76f, 1.05f);
				}
			}
			case Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE,
				Sector0Messages.GEAR_ACTION_SWAP_BACK_PLATE,
				Sector0Messages.GEAR_ACTION_REMOVE_FRONT_PLATE,
				Sector0Messages.GEAR_ACTION_REMOVE_BACK_PLATE -> {
				boolean removing = act == Sector0Messages.GEAR_ACTION_REMOVE_FRONT_PLATE
					|| act == Sector0Messages.GEAR_ACTION_REMOVE_BACK_PLATE;
				if (!st.firedStage1 && t >= 0.08f) {
					st.firedStage1 = true;
					pushFoley(entityId, GearFoleyKind.VEST_VELCRO, 0.78f, 1.02f);
				}
				if (!st.firedStage2 && t >= (removing ? 0.36f : 0.50f)) {
					st.firedStage2 = true;
					String plateId = (act == Sector0Messages.GEAR_ACTION_SWAP_BACK_PLATE
						|| act == Sector0Messages.GEAR_ACTION_REMOVE_BACK_PLATE)
						? sync.backPlateId()
						: sync.frontPlateId();
					if (plateId == null || plateId.isEmpty()) {
						plateId = pendingLocalItemHint;
					}
					pushFoley(entityId, plateSlideKindFor(plateId), 0.80f, 1.0f);
				}
				if (!st.firedStage3 && t >= 0.84f) {
					st.firedStage3 = true;
					pushFoley(entityId, GearFoleyKind.VEST_VELCRO, 0.82f, 0.93f);
				}
			}
			case Sector0Messages.GEAR_ACTION_OPEN_BACKPACK -> {
				if (!st.firedStage1 && t >= 0.44f) {
					st.firedStage1 = true;
					pushFoley(entityId, GearFoleyKind.BACKPACK_ZIP_OPEN, 0.74f, 1.0f);
				}
			}
			case Sector0Messages.GEAR_ACTION_CLOSE_BACKPACK -> {
				if (!st.firedStage1 && t >= 0.12f) {
					st.firedStage1 = true;
					pushFoley(entityId, GearFoleyKind.BACKPACK_ZIP_CLOSE, 0.74f, 1.0f);
				}
			}
			case Sector0Messages.GEAR_ACTION_EQUIP_BACKPACK, Sector0Messages.GEAR_ACTION_UNEQUIP_BACKPACK -> {
				if (!st.firedStage1 && t >= 0.35f) {
					st.firedStage1 = true;
					pushFoley(entityId, GearFoleyKind.VEST_VELCRO, 0.58f, 0.88f);
				}
			}
			default -> {}
		}
	}

	private synchronized void pushFoley(int entityId, GearFoleyKind kind, float gain, float pitch) {
		if (pendingFoley.size() < 24) {
			pendingFoley.add(new GearFoleyEvent(entityId, kind, gain, pitch));
		}
	}

	public static GearFoleyKind plateSlideKindFor(String plateId) {
		GearAssetRegistry.GearSpec spec = GearAssetRegistry.lookupSpec(plateId).orElse(null);
		if (spec == null) {
			return GearFoleyKind.PLATE_SLIDE_CERAMIC;
		}
		return switch (spec.material()) {
			case GearAssetRegistry.MAT_STEEL -> GearFoleyKind.PLATE_SLIDE_STEEL;
			case GearAssetRegistry.MAT_UHMWPE -> GearFoleyKind.PLATE_SLIDE_UHMWPE;
			default -> GearFoleyKind.PLATE_SLIDE_CERAMIC;
		};
	}

	public static float actionDurationSec(int actionKind) {
		return switch (actionKind) {
			case Sector0Messages.GEAR_ACTION_EQUIP_HELMET -> 0.65f;
			case Sector0Messages.GEAR_ACTION_UNEQUIP_HELMET -> 0.55f;
			case Sector0Messages.GEAR_ACTION_EQUIP_VEST -> 1.20f;
			case Sector0Messages.GEAR_ACTION_UNEQUIP_VEST -> 1.00f;
			case Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE,
				Sector0Messages.GEAR_ACTION_SWAP_BACK_PLATE -> 2.20f;
			case Sector0Messages.GEAR_ACTION_REMOVE_FRONT_PLATE,
				Sector0Messages.GEAR_ACTION_REMOVE_BACK_PLATE -> 1.35f;
			case Sector0Messages.GEAR_ACTION_OPEN_BACKPACK -> 0.50f;
			case Sector0Messages.GEAR_ACTION_CLOSE_BACKPACK -> 0.45f;
			case Sector0Messages.GEAR_ACTION_EQUIP_BACKPACK -> 0.85f;
			case Sector0Messages.GEAR_ACTION_UNEQUIP_BACKPACK -> 0.75f;
			default -> 0.50f;
		};
	}

	/**
	 * Computes the non-clipping 3P pull-off-back trajectory around the right hip ({@code -X = RIGHT, -Z = FRONT})
	 * so the volumetric backpack clears the torso and vest smoothly before settling open in front of the chest.
	 */
	public static BackpackArcPose computeBackpackPullArc(float pullT, float flapDeg, boolean hasVest) {
		float t = Math.clamp(Float.isFinite(pullT) ? pullT : 0.0f, 0.0f, 1.0f);
		float s = smoothstep(0.0f, 1.0f, t);
		float rearBaseZ = hasVest ? 0.085f : 0.0f;
		float frontTargetZ = hasVest ? -0.58f : -0.50f;
		// Parabolic lateral swing strictly clear of the right shoulder/vest (-X = RIGHT in entity frame)
		float swingOut = (float) Math.sin(s * Math.PI);
		float tx = -0.38f * swingOut;
		float ty = 0.06f * s - 0.04f * swingOut;
		float tz = lerp(rearBaseZ, frontTargetZ, s);
		// Rotate 180 deg around Y as pack comes around right side so the top flap faces toward the player
		float yawDeg = 180.0f * s;
		// Slight ergonomic tilt back toward chest while open so player looks right into the hollow interior
		float pitchDeg = 18.0f * smoothstep(0.55f, 1.0f, s);
		float rollDeg = -14.0f * swingOut;
		float safeFlap = Math.clamp(Float.isFinite(flapDeg) ? flapDeg : 0.0f, 0.0f, 115.0f);
		float strapHide = smoothstep(0.12f, 0.35f, s);
		return new BackpackArcPose(tx, ty, tz, pitchDeg, yawDeg, rollDeg, safeFlap, strapHide);
	}

	/**
	 * Computes 5A plate-swap animation curves:
	 * <ol>
	 *   <li>{@code 0.00..0.18}: Rip Velcro flap open ({@code 0 -> 115 deg}).</li>
	 *   <li>{@code 0.18..0.46}: Extract existing plate downward & outward ({@code -9 u} Y, {@code -4.5 u} Z).</li>
	 *   <li>{@code 0.48..0.82}: Slide replacement plate firmly upward into pocket (or stay empty on remove).</li>
	 *   <li>{@code 0.82..1.00}: Slap Velcro flap shut with crisp overshoot settle.</li>
	 * </ol>
	 */
	public static PlateSwapKinematics computePlateSwapKinematics(float rawT, boolean removing, boolean back) {
		float t = Math.clamp(Float.isFinite(rawT) ? rawT : 0.0f, 0.0f, 1.0f);
		float zDir = back ? 1.0f : -1.0f;
		if (removing) {
			float open = smoothstep(0.02f, 0.22f, t);
			float close = 1.0f - smoothstep(0.78f, 0.96f, t);
			float flapDeg = 114.0f * Math.min(open, close);
			float pullOut = smoothstep(0.14f, 0.42f, t);
			float stowAway = smoothstep(0.46f, 0.76f, t);
			float slideY = back ? (-5.4f * pullOut) : (3.0f * pullOut - 9.0f * stowAway);
			float slideZ = zDir * (9.2f * pullOut);
			boolean visible = t < 0.76f;
			return new PlateSwapKinematics(flapDeg, slideY, slideZ, false, visible);
		}
		float open = smoothstep(0.02f, 0.16f, t);
		float close = 1.0f - smoothstep(0.84f, 0.98f, t);
		float flapDeg = 115.0f * Math.min(open, close);
		if (t < 0.47f) {
			float pullOut = smoothstep(0.12f, 0.34f, t);
			float dropAway = smoothstep(0.32f, 0.46f, t);
			float slideY = back ? (-5.2f * pullOut) : (2.6f * pullOut - 8.2f * dropAway);
			return new PlateSwapKinematics(
				flapDeg,
				slideY,
				zDir * 9.2f * pullOut,
				false,
				t < 0.46f
			);
		}
		// New plate rises in front of worn chest vest (0.47..0.60), then slides straight into pocket (0.58..0.84)
		float present = smoothstep(0.47f, 0.58f, t);
		float insert = smoothstep(0.58f, 0.84f, t);
		float remain = 1.0f - insert;
		float detent = (t > 0.82f && t < 0.92f)
			? (float) Math.sin((t - 0.82f) / 0.10f * Math.PI) * 0.45f
			: 0.0f;
		float slideY = back
			? (-5.4f * remain + detent)
			: (lerp(-5.0f, 3.4f, present) * remain + detent);
		float slideZ = zDir * (9.5f * remain);
		return new PlateSwapKinematics(
			flapDeg,
			slideY,
			slideZ,
			true,
			true
		);
	}

	/**
	 * Subtle additive render-only downward glance (degrees) during on-chest front plate swap or open backpack
	 * so the local player naturally sees their own chest vest / open pack even from a horizontal gaze.
	 */
	public float computeFirstPersonGearGlancePitchDeg(int entityId, PlayerGearSync sync) {
		if (sync == null) {
			return 0.0f;
		}
		EntityGearAnim anim = stateFor(entityId);
		int act = sync.activeActionKind();
		float t = Math.clamp(anim.smoothActionT, 0.0f, 1.0f);
		if (act == Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE
			|| act == Sector0Messages.GEAR_ACTION_REMOVE_FRONT_PLATE) {
			float env = Math.min(smoothstep(0.0f, 0.14f, t), 1.0f - smoothstep(0.86f, 1.0f, t));
			return 16.0f * env;
		}
		if (anim.backpackPullT > 0.02f) {
			return 11.0f * smoothstep(0.0f, 1.0f, anim.backpackPullT);
		}
		return 0.0f;
	}

	/**
	 * Computes expressive 3P two-handed arm poses so external viewers & F5 clearly read every gear animation.
	 * Returns {@code null} when no gear action or open backpack is active.
	 */
	public static ThirdPersonGearArms computeThirdPersonGearArms(int actionKind, float rawT, boolean backpackOpen) {
		// Sign contract matching ArticulatedPlayerPose / ArticulatedPlayerRenderer.applyBone:
		//   rotXDeg < 0 = arm reaches FORWARD / UP (-Z); rotXDeg > 0 = arm swings BACKWARD (+Z).
		//   rightArm rotY < 0 = inward across chest; leftArm rotY > 0 = inward across chest.
		//   elFlex in [0..135] = natural forward forearm bend.
		float t = Math.clamp(Float.isFinite(rawT) ? rawT : 0.0f, 0.0f, 1.0f);
		// Smooth entry/exit envelope (0 at t=0 and t=1, 1.0 across [0.14..0.86]) eliminates 1-frame -58/-36 deg arm snaps!
		float env = smoothstep(0.0f, 0.14f, t) * (1.0f - smoothstep(0.86f, 1.0f, t));
		if (actionKind == Sector0Messages.GEAR_ACTION_EQUIP_HELMET
			|| actionKind == Sector0Messages.GEAR_ACTION_UNEQUIP_HELMET) {
			boolean equip = actionKind == Sector0Messages.GEAR_ACTION_EQUIP_HELMET;
			float lift = equip ? smoothstep(0.05f, 0.65f, t) : (1.0f - smoothstep(0.20f, 0.92f, t));
			float cinch = equip ? (float) Math.sin(smoothstep(0.65f, 0.95f, t) * Math.PI) : 0.0f;
			float shPitch = (-lerp(58.0f, 132.0f, lift) + cinch * 22.0f) * env;
			float elFlex = (lerp(58.0f, 92.0f, lift) + cinch * 18.0f) * env;
			return new ThirdPersonGearArms(
				BonePose.rot(shPitch, -16.0f * env, 16.0f * env),
				BonePose.flex(elFlex),
				BonePose.rot(shPitch, 16.0f * env, -16.0f * env),
				BonePose.flex(elFlex),
				-4.0f * lift * env,
				10.0f * lift * env
			);
		}
		if (actionKind == Sector0Messages.GEAR_ACTION_EQUIP_VEST
			|| actionKind == Sector0Messages.GEAR_ACTION_UNEQUIP_VEST) {
			boolean equip = actionKind == Sector0Messages.GEAR_ACTION_EQUIP_VEST;
			float phase = equip ? t : (1.0f - t);
			// Lift over head (0..0.48), drop onto chest (0.48..0.72), cinch side cummerbund (0.72..1.0)
			float overHead = (float) Math.sin(Math.clamp(phase / 0.65f, 0.0f, 1.0f) * Math.PI);
			float cinch = smoothstep(0.62f, 0.96f, phase);
			float shPitch = -(36.0f + 104.0f * overHead - 16.0f * cinch) * env;
			float shRoll = (26.0f * overHead - 12.0f * cinch) * env;
			float elFlex = (54.0f + 42.0f * overHead + 26.0f * cinch) * env;
			return new ThirdPersonGearArms(
				BonePose.rot(shPitch, -18.0f * cinch * env, shRoll),
				BonePose.flex(elFlex),
				BonePose.rot(shPitch, 18.0f * cinch * env, -shRoll),
				BonePose.flex(elFlex),
				(6.0f * cinch - 5.0f * overHead) * env,
				(18.0f * cinch - 8.0f * overHead) * env
			);
		}
		if (actionKind == Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE
			|| actionKind == Sector0Messages.GEAR_ACTION_REMOVE_FRONT_PLATE) {
			boolean removing = actionKind == Sector0Messages.GEAR_ACTION_REMOVE_FRONT_PLATE;
			float reachOut = removing
				? smoothstep(0.14f, 0.42f, t) * (1.0f - smoothstep(0.68f, 0.94f, t))
				: (t < 0.48f
					? smoothstep(0.12f, 0.34f, t) * (1.0f - smoothstep(0.36f, 0.47f, t))
					: smoothstep(0.48f, 0.58f, t) * (1.0f - smoothstep(0.60f, 0.86f, t)));
			float work = (float) Math.sin(t * Math.PI * 2.0f) * 6.0f;
			// Grip outer left/right edges of the ballistic plate so the broad flat IV face stays cleanly visible in 1P & 3P!
			return new ThirdPersonGearArms(
				BonePose.rot(-(36.0f + 18.0f * reachOut + work * 0.35f) * env, -11.0f * env, 10.0f * env),
				BonePose.flex((72.0f - 10.0f * reachOut + 5.0f * (1.0f - reachOut)) * env),
				BonePose.rot(-(38.0f + 16.0f * reachOut - work * 0.30f) * env, 11.0f * env, -10.0f * env),
				BonePose.flex((74.0f - 10.0f * reachOut) * env),
				6.0f * env,
				20.0f * env
			);
		}
		if (actionKind == Sector0Messages.GEAR_ACTION_SWAP_BACK_PLATE
			|| actionKind == Sector0Messages.GEAR_ACTION_REMOVE_BACK_PLATE) {
			float reach = (float) Math.sin(t * Math.PI);
			// Right arm reaches up over shoulder (-128 deg) with tight elbow bend onto upper rear pocket;
			// left arm reaches behind waist (+28 deg backward) to pull lower back flap.
			return new ThirdPersonGearArms(
				BonePose.rot(-(116.0f * reach + 24.0f * env), -22.0f * env, 20.0f * env),
				BonePose.flex(114.0f * reach + 26.0f * env),
				BonePose.rot(28.0f * reach, 14.0f * env, -14.0f * env),
				BonePose.flex(80.0f * reach + 24.0f * env),
				8.0f * reach,
				14.0f * reach
			);
		}
		if (actionKind == Sector0Messages.GEAR_ACTION_OPEN_BACKPACK
			|| actionKind == Sector0Messages.GEAR_ACTION_CLOSE_BACKPACK
			|| actionKind == Sector0Messages.GEAR_ACTION_EQUIP_BACKPACK
			|| actionKind == Sector0Messages.GEAR_ACTION_UNEQUIP_BACKPACK
			|| backpackOpen) {
			float hold = switch (actionKind) {
				case Sector0Messages.GEAR_ACTION_OPEN_BACKPACK -> smoothstep(0.0f, 0.85f, t);
				case Sector0Messages.GEAR_ACTION_CLOSE_BACKPACK -> 1.0f - smoothstep(0.15f, 1.0f, t);
				case Sector0Messages.GEAR_ACTION_EQUIP_BACKPACK, Sector0Messages.GEAR_ACTION_UNEQUIP_BACKPACK -> (float) Math.sin(t * Math.PI);
				default -> 1.0f;
			};
			float reachBack = (actionKind == Sector0Messages.GEAR_ACTION_OPEN_BACKPACK && t < 0.35f)
				? (float) Math.sin((t / 0.35f) * Math.PI)
				: 0.0f;
			// Scale baseline arm angles cleanly by hold (C0-continuous at t=0 -> 0 deg and into backpackOpen hold=1!)
			return new ThirdPersonGearArms(
				BonePose.rot(-46.0f * hold + 42.0f * reachBack, -22.0f * hold, 18.0f * reachBack - 6.0f * hold),
				BonePose.flex(82.0f * hold + 22.0f * reachBack),
				BonePose.rot(-44.0f * hold, 22.0f * hold, 6.0f * hold),
				BonePose.flex(86.0f * hold),
				8.0f * hold,
				22.0f * hold
			);
		}
		return null;
	}

	public static float smoothstep(float edge0, float edge1, float x) {
		if (edge1 <= edge0) {
			return x >= edge1 ? 1.0f : 0.0f;
		}
		float u = Math.clamp((x - edge0) / (edge1 - edge0), 0.0f, 1.0f);
		return u * u * (3.0f - 2.0f * u);
	}

	private static float lerp(float a, float b, float t) {
		return a + (b - a) * t;
	}

	private static float moveToward(float cur, float target, float maxDelta) {
		if (Math.abs(target - cur) <= maxDelta) {
			return target;
		}
		return cur + Math.signum(target - cur) * maxDelta;
	}
}
