package com.sector0.client.weapon;

import com.sector0.client.protocol.Sector0Messages.PlayerWeaponVisualSync;
import com.sector0.client.weapon.WeaponSpecLoader.AttachSlotKind;
import com.sector0.client.weapon.WeaponSpecLoader.TacticalMode;
import java.util.Collection;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;
import org.joml.Vector4f;

/**
 * Tarkov-style tactical flashlight and NVG IR-flood blinding solver (Spec §7.4).
 * Computes exact angular beam/view falloff, distance attenuation, ambient darkness sensitivity,
 * {@code 2.5×} NVG amplification, strict LOS wall occlusion, and asymmetric human pupil adaptation
 * ({@code 0.06 s} fast blinding attack, {@code 0.48 s} smooth recovery).
 */
public final class FlashlightGlareSolver {
	public static final float MAX_GLARE_DIST_M = 28.0f;
	public static final float BEAM_INNER_DEG = 8.0f;
	public static final float BEAM_OUTER_DEG = 26.0f;
	public static final float VIEW_INNER_DEG = 10.0f;
	public static final float VIEW_OUTER_DEG = 42.0f;
	public static final float BEAM_EXP = 1.6f;
	public static final float VIEW_EXP = 1.4f;
	public static final float DIST_EXP = 1.3f;
	public static final float DARK_AMBIENT_MIN = 0.15f;
	public static final float DARK_AMBIENT_MAX = 0.85f;
	public static final float DAYLIGHT_GLARE_FLOOR = 0.14f;
	public static final float NVG_GLARE_BOOST = 2.5f;
	public static final float PUPIL_ATTACK_S = 0.06f;
	public static final float PUPIL_RECOVERY_S = 0.48f;
	/** Instant sharp blinding sting when dark-adapted eyes get hit by a bright beam (~45 ms). */
	public static final float TARKOV_FLASH_ATTACK_S = 0.045f;
	/** Smooth decay as constricted pupils settle down to the steady flashlight diode (~0.24 s). */
	public static final float TARKOV_FLASH_DECAY_S = 0.24f;
	/** Duration (~0.95 s) of continuous exposure for pupils to adapt out of initial flash whiteout. */
	public static final float PUPIL_LIGHT_ADAPT_S = 0.95f;
	/** Duration (~4.5 s) in darkness for eyes to dark-adapt again so a fresh flash can re-blind. */
	public static final float PUPIL_DARK_READAPT_S = 4.5f;
	/** Steady localized glare fraction once eyes adapt (visible bright flashlight, no screen whiteout). */
	public static final float ADAPTED_STEADY_GLARE_FACTOR = 0.34f;
	/** Slightly stronger localized phosphor bloom under NVG auto-gating. */
	public static final float ADAPTED_STEADY_NVG_FACTOR = 0.42f;
	/** Minimum raw glare that triggers pupil constriction instead of ignoring faint daytime glints. */
	public static final float ADAPT_TRIGGER_THRESHOLD = 0.22f;

	// Calibrated 1000-lumen tactical LED retina saturation gain: yields >0.85 glare at 8 m dark,
	// <=0.16 at 8 m bright noon daylight, and 1.0 saturation at 15 m under NVG 2.5x boost.
	private static final float DIODE_GLARE_GAIN = 1.40f;
	private static final float COS_BEAM_INNER = (float) Math.cos(Math.toRadians(BEAM_INNER_DEG));
	private static final float COS_BEAM_OUTER = (float) Math.cos(Math.toRadians(BEAM_OUTER_DEG));
	private static final float COS_VIEW_INNER = (float) Math.cos(Math.toRadians(VIEW_INNER_DEG));
	private static final float COS_VIEW_OUTER = (float) Math.cos(Math.toRadians(VIEW_OUTER_DEG));

	public record GlareResult(
		float glare01,
		float screenU,
		float screenV,
		double emitterX,
		double emitterY,
		double emitterZ,
		boolean irOnly
	) {
		public static final GlareResult NONE = new GlareResult(0.0f, 0.5f, 0.5f, 0.0, 0.0, 0.0, false);

		public boolean isActive() {
			return glare01 > 0.002f;
		}
	}

	private FlashlightGlareSolver() {
	}

	/**
	 * Pure glare evaluation using exact Spec §7.4 geometry & environment terms.
	 *
	 * @param cosThetaBeam   dot(beamDir, normalize(viewerPos - emitterPos))
	 * @param cosThetaView   dot(viewerLookDir, normalize(emitterPos - viewerPos))
	 * @param distM          world distance between emitter and viewer camera in meters
	 * @param ambientLight01 viewer local ambient light in {@code [0, 1]} ({@code 0.05} dark, {@code 1.0} noon sun)
	 * @param nvgActive      true when viewer has NVG active (amplifies glare by {@code 2.5×} and reveals IR flood)
	 * @param isIrOnly       true for IR-only emitters ({@code tac_peq15} IR flood / IR laser)
	 * @param hasLineOfSight false if terrain or cover blocks LOS between emitter and camera (forces {@code 0.0})
	 */
	public static float evaluate(
		float cosThetaBeam,
		float cosThetaView,
		float distM,
		float ambientLight01,
		boolean nvgActive,
		boolean isIrOnly,
		boolean hasLineOfSight
	) {
		if (!hasLineOfSight) {
			return 0.0f;
		}
		if (isIrOnly && !nvgActive) {
			return 0.0f;
		}
		if (!Float.isFinite(cosThetaBeam) || !Float.isFinite(cosThetaView)
			|| !Float.isFinite(distM) || distM < 0.0f || distM >= MAX_GLARE_DIST_M) {
			return 0.0f;
		}

		float beamNorm = Math.clamp((cosThetaBeam - COS_BEAM_OUTER) / (COS_BEAM_INNER - COS_BEAM_OUTER), 0.0f, 1.0f);
		if (beamNorm <= 0.0f) {
			return 0.0f;
		}
		float viewNorm = Math.clamp((cosThetaView - COS_VIEW_OUTER) / (COS_VIEW_INNER - COS_VIEW_OUTER), 0.0f, 1.0f);
		if (viewNorm <= 0.0f) {
			return 0.0f;
		}
		float distNorm = Math.clamp(1.0f - distM / MAX_GLARE_DIST_M, 0.0f, 1.0f);
		if (distNorm <= 0.0f) {
			return 0.0f;
		}

		float fBeam = (float) Math.pow(beamNorm, BEAM_EXP);
		float fView = (float) Math.pow(viewNorm, VIEW_EXP);
		float fDist = (float) Math.pow(distNorm, DIST_EXP);

		float amb = Float.isFinite(ambientLight01) ? Math.clamp(ambientLight01, 0.0f, 1.0f) : 0.5f;
		float fDark = lerp(1.0f, DAYLIGHT_GLARE_FLOOR, smoothstep(DARK_AMBIENT_MIN, DARK_AMBIENT_MAX, amb));
		float nvgBoost = nvgActive ? NVG_GLARE_BOOST : 1.0f;

		float raw = fBeam * fView * fDist * fDark * nvgBoost * DIODE_GLARE_GAIN;
		return Math.clamp(raw, 0.0f, 1.0f);
	}

	/**
	 * Convenience world-vector overload computing {@code cosThetaBeam}, {@code cosThetaView}, and {@code distM}.
	 */
	public static float evaluateWorld(
		double emitterX, double emitterY, double emitterZ,
		float beamDirX, float beamDirY, float beamDirZ,
		double viewerX, double viewerY, double viewerZ,
		float viewDirX, float viewDirY, float viewDirZ,
		float ambientLight01,
		boolean nvgActive,
		boolean isIrOnly,
		boolean hasLineOfSight
	) {
		if (!hasLineOfSight || (isIrOnly && !nvgActive)) {
			return 0.0f;
		}
		double dx = viewerX - emitterX;
		double dy = viewerY - emitterY;
		double dz = viewerZ - emitterZ;
		double distSq = dx * dx + dy * dy + dz * dz;
		if (!Double.isFinite(distSq) || distSq < 1e-6 || distSq >= (double) MAX_GLARE_DIST_M * MAX_GLARE_DIST_M) {
			return 0.0f;
		}
		double dist = Math.sqrt(distSq);
		double invD = 1.0 / dist;
		float toViewerX = (float) (dx * invD);
		float toViewerY = (float) (dy * invD);
		float toViewerZ = (float) (dz * invD);

		float bLen = (float) Math.sqrt(beamDirX * beamDirX + beamDirY * beamDirY + beamDirZ * beamDirZ);
		float vLen = (float) Math.sqrt(viewDirX * viewDirX + viewDirY * viewDirY + viewDirZ * viewDirZ);
		if (bLen < 1e-5f || vLen < 1e-5f) {
			return 0.0f;
		}
		float cosBeam = (beamDirX * toViewerX + beamDirY * toViewerY + beamDirZ * toViewerZ) / bLen;
		float cosView = (viewDirX * (-toViewerX) + viewDirY * (-toViewerY) + viewDirZ * (-toViewerZ)) / vLen;
		return evaluate(cosBeam, cosView, (float) dist, ambientLight01, nvgActive, isIrOnly, true);
	}

	/**
	 * Output of one Tarkov-style pupil light/dark adaptation step:
	 * {@code glare01} drives the shader ({@code >0.36} = transient ~1 s blinding flash veil,
	 * {@code <=0.36} = steady visible flashlight diode + localized halo), and {@code adaptation01}
	 * tracks pupil constriction ({@code 0} = dark-adapted, {@code 1} = adapted to beam).
	 */
	public record PupilAdaptationStep(float glare01, float adaptation01) {}

	/**
	 * Asymmetric exponential pupil adaptation: fast {@code 0.06 s} attack when blinded,
	 * smooth {@code 0.48 s} afterimage decay when turning away or entering cover.
	 */
	public static float stepPupil(float currentGlare01, float targetGlare01, float dtS) {
		float cur = Float.isFinite(currentGlare01) ? Math.clamp(currentGlare01, 0.0f, 1.0f) : 0.0f;
		float tgt = Float.isFinite(targetGlare01) ? Math.clamp(targetGlare01, 0.0f, 1.0f) : 0.0f;
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return cur;
		}
		float tau = tgt > cur ? PUPIL_ATTACK_S : PUPIL_RECOVERY_S;
		float alpha = 1.0f - (float) Math.exp(-dtS / tau);
		float next = cur + (tgt - cur) * alpha;
		return next < 0.001f && tgt <= 0.0f ? 0.0f : Math.clamp(next, 0.0f, 1.0f);
	}

	/**
	 * Tarkov-style transient flashlight blinding with real pupil adaptation:
	 * sudden exposure in darkness triggers a sharp ~1 s blinding flash peak that smoothly decays
	 * down to a steady visible flashlight glare ({@code ~0.34 * target}) while the beam stays on you.
	 * Once out of the beam, pupils slowly dark-adapt over {@code ~4.5 s}.
	 */
	public static PupilAdaptationStep stepTarkovAdaptation(
		float currentGlare01,
		float currentAdapt01,
		float targetGlare01,
		boolean nvgActive,
		float dtS
	) {
		float cur = Float.isFinite(currentGlare01) ? Math.clamp(currentGlare01, 0.0f, 1.0f) : 0.0f;
		float adapt = Float.isFinite(currentAdapt01) ? Math.clamp(currentAdapt01, 0.0f, 1.0f) : 0.0f;
		float tgt = Float.isFinite(targetGlare01) ? Math.clamp(targetGlare01, 0.0f, 1.0f) : 0.0f;
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return new PupilAdaptationStep(cur, adapt);
		}
		float clampedDt = Math.min(dtS, 0.25f);
		float nextAdapt;
		if (tgt >= ADAPT_TRIGGER_THRESHOLD) {
			nextAdapt = Math.clamp(adapt + (clampedDt / PUPIL_LIGHT_ADAPT_S) * Math.max(0.65f, tgt), 0.0f, 1.0f);
		} else {
			nextAdapt = Math.clamp(adapt - (clampedDt / PUPIL_DARK_READAPT_S), 0.0f, 1.0f);
		}
		float steadyFactor = nvgActive ? ADAPTED_STEADY_NVG_FACTOR : ADAPTED_STEADY_GLARE_FACTOR;
		float flashRemain = (float) Math.pow(1.0f - nextAdapt, 1.6);
		float effectiveTarget = tgt * (steadyFactor + (1.0f - steadyFactor) * flashRemain);
		float tau = effectiveTarget > cur ? TARKOV_FLASH_ATTACK_S : TARKOV_FLASH_DECAY_S;
		float alpha = 1.0f - (float) Math.exp(-clampedDt / tau);
		float nextGlare = cur + (effectiveTarget - cur) * alpha;
		if (nextGlare < 0.001f && effectiveTarget <= 0.0f) {
			nextGlare = 0.0f;
		}
		return new PupilAdaptationStep(Math.clamp(nextGlare, 0.0f, 1.0f), nextAdapt);
	}

	/**
	 * Computes true local ambient brightness at the viewer's eyes in {@code [0, 1]} so dark indoor rooms
	 * blind strongly even at bright noon outdoors (low {@code skyLight} + low {@code blockLight} -> {@code ~0.0}).
	 */
	public static float computeLocalEyeAmbient01(int skyLight0to15, int blockLight0to15, float celestialNight01) {
		float skyFrac = Math.clamp(skyLight0to15 / 15.0f, 0.0f, 1.0f);
		float blockFrac = Math.clamp(blockLight0to15 / 15.0f, 0.0f, 1.0f);
		float night = Float.isFinite(celestialNight01) ? Math.clamp(celestialNight01, 0.0f, 1.0f) : 0.0f;
		float daySky = skyFrac * (1.0f - night);
		return Math.clamp(Math.max(daySky, blockFrac * 0.72f), 0.0f, 1.0f);
	}

	/**
	 * Returns true if the tactical attachment + mode emits a visible flashlight cone.
	 */
	public static boolean isVisibleFlashlightActive(String tacticalId, TacticalMode mode) {
		if (mode == null || (mode != TacticalMode.FLASHLIGHT && mode != TacticalMode.FLASHLIGHT_LASER)) {
			return false;
		}
		return !"tac_peq15".equals(tacticalId);
	}

	/**
	 * Returns true if the tactical attachment + mode emits an NVG-only IR flood/illuminator beam.
	 */
	public static boolean isIrFloodActive(String tacticalId, TacticalMode mode) {
		if (mode == null || (mode != TacticalMode.IR_FLOOD && mode != TacticalMode.LASER_IR)) {
			return false;
		}
		return "tac_peq15".equals(tacticalId) || mode == TacticalMode.IR_FLOOD;
	}

	/**
	 * Scans remote peers holding active flashlights or IR illuminators in the live world,
	 * checks block LOS via {@link ClientLevel#clip}, and returns the strongest glare source.
	 */
	public static GlareResult evaluatePeersInWorld(
		ClientLevel level,
		Collection<PlayerWeaponVisualSync> remoteVisuals,
		int localEntityId,
		Vec3 camPos,
		float camFwdX, float camFwdY, float camFwdZ,
		Matrix4f viewProj,
		float ambientLight01,
		boolean nvgActive
	) {
		if (level == null || remoteVisuals == null || remoteVisuals.isEmpty() || camPos == null) {
			return GlareResult.NONE;
		}
		GlareResult best = GlareResult.NONE;
		for (PlayerWeaponVisualSync vis : remoteVisuals) {
			if (vis == null || vis.entityId() == localEntityId || vis.weaponId().isEmpty()) {
				continue;
			}
			TacticalMode mode = TacticalMode.fromWireTag(vis.tacticalFlags() & 0x07);
			String tacId = vis.equippedAttachments().size() > AttachSlotKind.TACTICAL_SIDE.index()
				? vis.equippedAttachments().get(AttachSlotKind.TACTICAL_SIDE.index())
				: "";
			boolean visLight = isVisibleFlashlightActive(tacId, mode);
			boolean irFlood = isIrFloodActive(tacId, mode);
			if (!visLight && !(irFlood && nvgActive)) {
				continue;
			}
			Entity peer = level.getEntity(vis.entityId());
			if (peer == null || !peer.isAlive()) {
				continue;
			}
			Vec3 look = peer.getLookAngle();
			Vec3 emitter = peer.getEyePosition().add(look.scale(0.55)).add(0.0, -0.10, 0.0);
			double distSq = emitter.distanceToSqr(camPos);
			if (distSq < 0.04 || distSq >= (double) MAX_GLARE_DIST_M * MAX_GLARE_DIST_M) {
				continue;
			}
			boolean hasLos = hasBlockLineOfSight(level, emitter, camPos);
			float g = evaluateWorld(
				emitter.x, emitter.y, emitter.z,
				(float) look.x, (float) look.y, (float) look.z,
				camPos.x, camPos.y, camPos.z,
				camFwdX, camFwdY, camFwdZ,
				ambientLight01,
				nvgActive,
				!visLight && irFlood,
				hasLos
			);
			if (g > best.glare01()) {
				float su = 0.5f;
				float sv = 0.5f;
				if (viewProj != null) {
					Vector4f clip = new Vector4f(
						(float) (emitter.x - camPos.x),
						(float) (emitter.y - camPos.y),
						(float) (emitter.z - camPos.z),
						1.0f
					).mul(viewProj);
					if (Float.isFinite(clip.w) && clip.w > 1e-4f) {
						su = Math.clamp((clip.x / clip.w) * 0.5f + 0.5f, -0.25f, 1.25f);
						sv = Math.clamp((clip.y / clip.w) * 0.5f + 0.5f, -0.25f, 1.25f);
					}
				}
				best = new GlareResult(g, su, sv, emitter.x, emitter.y, emitter.z, !visLight && irFlood);
			}
		}
		return best;
	}

	private static boolean hasBlockLineOfSight(ClientLevel level, Vec3 from, Vec3 to) {
		HitResult hit = level.clip(new ClipContext(
			from, to, ClipContext.Block.VISUAL, ClipContext.Fluid.NONE, net.minecraft.world.phys.shapes.CollisionContext.empty()
		));
		return hit.getType() == HitResult.Type.MISS;
	}

	private static float smoothstep(float edge0, float edge1, float x) {
		float t = Math.clamp((x - edge0) / Math.max(edge1 - edge0, 1e-5f), 0.0f, 1.0f);
		return t * t * (3.0f - 2.0f * t);
	}

	private static float lerp(float a, float b, float t) {
		return a + (b - a) * t;
	}
}
