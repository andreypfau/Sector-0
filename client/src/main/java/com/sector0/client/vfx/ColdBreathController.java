package com.sector0.client.vfx;

import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.PlayerBodyAnimSync;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.weapon.WeaponClientState;
import java.util.HashMap;
import java.util.Iterator;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.player.AbstractClientPlayer;
import net.minecraft.core.BlockPos;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.block.AbstractFurnaceBlock;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.CampfireBlock;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.Vec3;

/**
 * Block 4 living cold-weather mouth breath steam controller:
 * <ul>
 *   <li>Cold predicate: {@code baseTemp < 0.25} OR snowing OR ({@code isNight && baseTemp < 0.38 && y >= 95}),
 *       suppressed when indoors within 5 blocks of an active heat source (fire, campfire, lava, lit furnace, magma).</li>
 *   <li>Living respiratory cadence ({@code 0.28..0.85 Hz}) driven by exertion ({@code legStamina < 40%}), pain,
 *       and synced vocal groans/exertion breaths.</li>
 *   <li>Renders in both 1P and 3P ({@code <= 24 m}) and auto-drops cleanly below the 1P sightline during ADS.</li>
 * </ul>
 */
public final class ColdBreathController {
	public static final float BASE_BREATH_HZ = 0.28f;
	public static final float MAX_BREATH_HZ = 0.85f;
	public static final float COLD_TEMP_THRESHOLD = 0.25f;
	public static final float HIGH_ALT_NIGHT_TEMP_THRESHOLD = 0.38f;
	public static final double HIGH_ALT_MIN_Y = 95.0;
	public static final double PEER_MAX_RANGE_M = 24.0;
	public static final int HEAT_PROBE_RADIUS_BLOCKS = 5;

	private static final ColdBreathController SHARED = new ColdBreathController();

	public record MouthOffsetM(float forwardM, float verticalM) {
	}

	private static final class BreathTracker {
		float phase01;
		boolean cachedCold;
		long nextProbeTick;
		float pendingVocalExhale01;
		long lastSeenTick;
	}

	private final Map<Integer, BreathTracker> trackers = new HashMap<>();
	private long tickCounter;

	public static ColdBreathController shared() {
		return SHARED;
	}

	public void clear() {
		trackers.clear();
		tickCounter = 0L;
	}

	/**
	 * Pure cold-air predicate matching Spec §6.4:
	 * cold biome ({@code baseTemp < 0.25}), active snowfall, or cold high-altitude night
	 * ({@code isNight && baseTemp < 0.38 && y >= 95}), suppressed by warm indoor heat sources.
	 */
	public static boolean isColdEnvironment(
		float baseTemp,
		boolean snowingAtPos,
		boolean isNight,
		double y,
		boolean nearWarmHeatSource
	) {
		if (nearWarmHeatSource || !Float.isFinite(baseTemp) || !Double.isFinite(y)) {
			return false;
		}
		if (snowingAtPos || baseTemp < COLD_TEMP_THRESHOLD) {
			return true;
		}
		return isNight && baseTemp < HIGH_ALT_NIGHT_TEMP_THRESHOLD && y >= HIGH_ALT_MIN_Y;
	}

	/**
	 * Computes living respiratory cadence in {@code [0.28, 0.85] Hz} from diegetic leg stamina and pain.
	 */
	public static float computeBreathRateHz(float legStamina01, boolean legExhausted, float effectivePain01) {
		float stam = Float.isFinite(legStamina01) ? Math.clamp(legStamina01, 0.0f, 1.0f) : 1.0f;
		float pain = Float.isFinite(effectivePain01) ? Math.clamp(effectivePain01, 0.0f, 1.0f) : 0.0f;
		float exert = legExhausted ? 1.0f : Math.clamp((0.40f - stam) / 0.40f, 0.0f, 1.0f);
		float drive = Math.clamp(Math.max(exert, pain * 0.72f), 0.0f, 1.0f);
		return BASE_BREATH_HZ + (MAX_BREATH_HZ - BASE_BREATH_HZ) * drive;
	}

	/**
	 * Computes mouth steam emission offset relative to eye position.
	 * In 1P ADS ({@code adsProgress01 > 0.15}), drops cleanly below the sightline so scopes stay unobstructed.
	 */
	public static MouthOffsetM computeMouthEmitOffset(boolean firstPerson, float adsProgress01) {
		if (!firstPerson) {
			return new MouthOffsetM(0.15f, -0.10f);
		}
		float ads = Float.isFinite(adsProgress01) ? Math.clamp(adsProgress01, 0.0f, 1.0f) : 0.0f;
		float dropBlend = ads > 0.15f ? Math.clamp((ads - 0.15f) / 0.45f, 0.0f, 1.0f) : 0.0f;
		float fwd = 0.26f + 0.08f * dropBlend;
		float dy = -0.14f - 0.22f * dropBlend; // drops to -0.36 m below sightline during ADS
		return new MouthOffsetM(fwd, dy);
	}

	/** Requests an immediate synchronized cold breath puff when a player groans or exhales via {@code 0x3A}. */
	public void requestVocalExhale(int entityId, float intensity01) {
		BreathTracker t = trackers.get(entityId);
		if (t != null) {
			float s = Float.isFinite(intensity01) ? Math.clamp(intensity01, 0.25f, 1.0f) : 0.5f;
			t.pendingVocalExhale01 = Math.max(t.pendingVocalExhale01, s);
		}
	}

	public void tick(ClientLevel level, ClientWorldState worldState, VehicleAssetRegistry vehicleAssets, MuzzleBlastPool pool) {
		if (level == null || worldState == null || pool == null) {
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.player == null || mc.isPaused()) {
			return;
		}
		tickCounter++;
		Vec3 localPos = mc.player.position();
		boolean firstPersonCamera = mc.options != null && mc.options.getCameraType().isFirstPerson();
		boolean localSeatEnclosed = ConcussionController.isLocalPlayerEnclosed(worldState, vehicleAssets);
		WeaponClientState ws = worldState.weaponState();
		MedicalDetailedState detMed = worldState.localDetailedMedical().orElse(null);

		for (AbstractClientPlayer player : level.players()) {
			if (player == null || !player.isAlive() || player.isSpectator() || player.isUnderWater() || player.isInvisible()) {
				continue;
			}
			boolean isLocal = player == mc.player;
			if (isLocal && localSeatEnclosed) {
				continue;
			}
			if (!isLocal && player.position().distanceToSqr(localPos) > PEER_MAX_RANGE_M * PEER_MAX_RANGE_M) {
				continue;
			}
			int eid = player.getId();
			BreathTracker tracker = trackers.computeIfAbsent(eid, k -> {
				BreathTracker bt = new BreathTracker();
				bt.phase01 = ((k * 37) & 0xFF) / 255.0f;
				return bt;
			});
			tracker.lastSeenTick = tickCounter;

			if (tickCounter >= tracker.nextProbeTick) {
				tracker.nextProbeTick = tickCounter + 10L;
				tracker.cachedCold = probeColdAirAtPlayer(level, player);
			}
			if (!tracker.cachedCold) {
				tracker.pendingVocalExhale01 = 0.0f;
				continue;
			}

			float legStam01 = 1.0f;
			boolean legExh = false;
			float pain01 = 0.0f;
			if (isLocal) {
				legStam01 = ws.legStamina01();
				legExh = ws.isLegExhausted();
				pain01 = detMed != null ? detMed.effectivePain01() : 0.0f;
			} else {
				PlayerBodyAnimSync body = worldState.bodyAnimState(eid).orElse(null);
				if (body != null && (body.locomotionFlags() & (com.sector0.client.protocol.Sector0Messages.BODY_FLAG_SPRINTING
					| com.sector0.client.protocol.Sector0Messages.BODY_FLAG_TAC_SPRINTING)) != 0) {
					legStam01 = 0.25f;
				}
			}

			float hz = computeBreathRateHz(legStam01, legExh, pain01);
			tracker.phase01 += hz * 0.05f;
			boolean naturalExhale = false;
			if (tracker.phase01 >= 1.0f) {
				tracker.phase01 -= 1.0f;
				naturalExhale = true;
			}
			float vocalExhale = tracker.pendingVocalExhale01;
			tracker.pendingVocalExhale01 = 0.0f;
			if (!naturalExhale && vocalExhale <= 0.05f) {
				continue;
			}

			boolean renderAs1p = isLocal && firstPersonCamera;
			float adsT = renderAs1p ? ws.adsProgress01() : 0.0f;
			MouthOffsetM off = computeMouthEmitOffset(renderAs1p, adsT);
			Vec3 eye = player.getEyePosition();
			Vec3 look = player.getLookAngle();
			Vec3 vel = player.getDeltaMovement();
			float exert01 = Math.clamp(
				Math.max((hz - BASE_BREATH_HZ) / (MAX_BREATH_HZ - BASE_BREATH_HZ), vocalExhale),
				0.0f,
				1.0f
			);
			double mx = eye.x + look.x * off.forwardM();
			double my = eye.y + off.verticalM() + look.y * (off.forwardM() * 0.35);
			double mz = eye.z + look.z * off.forwardM();
			pool.spawnColdBreathPuff(
				mx, my, mz,
				(float) look.x, (float) look.y, (float) look.z,
				(float) (vel.x * 20.0), (float) (vel.y * 20.0), (float) (vel.z * 20.0),
				exert01,
				renderAs1p
			);
		}

		// Prune stale trackers periodically
		if ((tickCounter % 40L) == 0L) {
			Iterator<Map.Entry<Integer, BreathTracker>> it = trackers.entrySet().iterator();
			while (it.hasNext()) {
				if (tickCounter - it.next().getValue().lastSeenTick > 100L) {
					it.remove();
				}
			}
		}
	}

	private static boolean probeColdAirAtPlayer(ClientLevel level, AbstractClientPlayer player) {
		BlockPos pos = player.blockPosition();
		Biome biome = level.getBiome(pos).value();
		float baseTemp = biome.getBaseTemperature();
		boolean snowing = level.isRaining() && biome.getPrecipitationAt(pos, level.getSeaLevel()) == Biome.Precipitation.SNOW;
		boolean isNight = level.isDarkOutside();
		boolean nearHeat = !level.canSeeSky(pos.above()) && isNearWarmHeatSource(level, pos);
		return isColdEnvironment(baseTemp, snowing, isNight, player.getY(), nearHeat);
	}

	private static boolean isNearWarmHeatSource(ClientLevel level, BlockPos origin) {
		BlockPos.MutableBlockPos cursor = new BlockPos.MutableBlockPos();
		int ox = origin.getX();
		int oy = origin.getY();
		int oz = origin.getZ();
		int r = HEAT_PROBE_RADIUS_BLOCKS;
		for (int dx = -r; dx <= r; dx++) {
			for (int dy = -2; dy <= 3; dy++) {
				for (int dz = -r; dz <= r; dz++) {
					if (dx * dx + dy * dy + dz * dz > r * r) {
						continue;
					}
					cursor.set(ox + dx, oy + dy, oz + dz);
					BlockState st = level.getBlockState(cursor);
					if (isWarmHeatBlock(st)) {
						return true;
					}
				}
			}
		}
		return false;
	}

	private static boolean isWarmHeatBlock(BlockState st) {
		if (st.is(Blocks.FIRE) || st.is(Blocks.SOUL_FIRE) || st.is(Blocks.LAVA) || st.is(Blocks.MAGMA_BLOCK)) {
			return true;
		}
		if ((st.is(Blocks.CAMPFIRE) || st.is(Blocks.SOUL_CAMPFIRE))
			&& st.hasProperty(CampfireBlock.LIT) && st.getValue(CampfireBlock.LIT)) {
			return true;
		}
		return st.getBlock() instanceof AbstractFurnaceBlock
			&& st.hasProperty(AbstractFurnaceBlock.LIT) && st.getValue(AbstractFurnaceBlock.LIT);
	}
}
