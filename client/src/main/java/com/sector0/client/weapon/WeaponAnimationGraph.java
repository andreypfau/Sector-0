package com.sector0.client.weapon;

import com.sector0.client.medical.MedicalAssetRegistry.AnimationClip;
import com.sector0.client.medical.MedicalAssetRegistry.GeoAnimationSet;
import com.sector0.client.medical.MedicalAssetRegistry.SoundEffectCue;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;

import java.util.ArrayList;
import java.util.Collections;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;

/**
 * 3-layer compositing 1P firearm animation graph:
 * <ol>
 *   <li>{@code BaseLocomotionLayer}: looping stance/movement clips with {@code 0.08–0.18 s} crossfades;</li>
 *   <li>{@code ActionLayer}: discrete reloads, draws, holsters, inspects, melee bash, mode switches overriding
 *       arms/mag/bolt while smoothly blending {@code weapon_root}/{@code weapon_body};</li>
 *   <li>{@code AdditiveLayer}: impulse overlays ({@code fire}, {@code fire_ads}, {@code land_heavy}, etc.).</li>
 * </ol>
 * Also extracts the {@code camera} bone (attenuated by {@code 1 - ads * 0.70}), tracks {@code slot_mag_extra}
 * visibility, and emits one-shot {@code sound_effects} cues precisely as playback crosses each timestamp.
 */
public final class WeaponAnimationGraph {
	public static final float DEFAULT_CROSSFADE_S = 0.18f;
	public static final float ADS_CAMERA_DAMP_FACTOR = 0.70f;
	private static final float UNITS_PER_METER = 32.0f;
	private static final int MAX_CONCURRENT_ADDITIVES = 6;

	private static final Set<String> ACTION_OVERRIDE_BONES = Set.of(
		"right_arm_root",
		"right_forearm",
		"left_arm_root",
		"left_forearm",
		"slot_mag",
		"slot_mag_extra",
		"bolt_carrier",
		"charging_handle",
		"bolt_catch",
		"eject_port_flap",
		"trigger",
		"fire_selector",
		"mag_release"
	);

	public record EvaluatedPose(
		Map<String, BoneMotion> boneMotions,
		float cameraPitchDeg,
		float cameraYawDeg,
		float cameraRollDeg,
		float cameraOffsetXM,
		float cameraOffsetYM,
		float cameraOffsetZM,
		boolean showExtraMag,
		List<String> triggeredSoundEffects
	) {
		public static final EvaluatedPose EMPTY = new EvaluatedPose(
			Map.of(), 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, false, List.of()
		);
	}

	private static final class AdditiveInstance {
		final String clipName;
		final float weight01;
		float timeS;
		float prevTimeS;
		boolean started;
		boolean fadingOut;
		float fadeOutElapsedS;
		float fadeOutDurationS;

		AdditiveInstance(String clipName, float weight01) {
			this.clipName = clipName;
			this.weight01 = Math.clamp(Float.isFinite(weight01) ? weight01 : 1.0f, 0.0f, 1.5f);
			this.timeS = 0.0f;
			this.prevTimeS = -1.0f;
			this.started = false;
			this.fadingOut = false;
			this.fadeOutElapsedS = 0.0f;
			this.fadeOutDurationS = 0.0f;
		}
	}

	private String baseClip = "idle";
	private String queuedBaseLoopClip = null;
	private float baseTimeS = 0.0f;
	private String prevBaseClip = null;
	private float prevBaseTimeS = 0.0f;
	private Map<String, BoneMotion> prevBasePoseSnapshot = null;
	private Map<String, BoneMotion> lastEvaluatedBasePose = new LinkedHashMap<>();
	private float baseCrossfadeElapsedS = 0.0f;
	private float baseCrossfadeDurationS = 0.0f;

	private String actionClip = null;
	private float actionTimeS = 0.0f;
	private float actionPrevTimeS = -1.0f;
	private float actionSpeedScale = 1.0f;
	private float actionTargetDurationS = 0.0f;
	private float actionFadeInS = DEFAULT_CROSSFADE_S;
	private float actionFadeOutElapsedS = 0.0f;
	private float actionFadeOutDurationS = 0.0f;
	private boolean actionCanceling = false;
	private boolean actionStarted = false;
	private float lastActionProgress01 = 0.0f;
	private BoneMotion lastBaseWeaponBody = BoneMotion.ZERO;

	private final List<AdditiveInstance> additives = new ArrayList<>();

	public void reset() {
		baseClip = "idle";
		queuedBaseLoopClip = null;
		baseTimeS = 0.0f;
		prevBaseClip = null;
		prevBaseTimeS = 0.0f;
		prevBasePoseSnapshot = null;
		lastEvaluatedBasePose.clear();
		baseCrossfadeElapsedS = 0.0f;
		baseCrossfadeDurationS = 0.0f;
		clearActionImmediate();
		lastBaseWeaponBody = BoneMotion.ZERO;
		additives.clear();
	}

	public BoneMotion lastBaseWeaponBody() {
		return lastBaseWeaponBody;
	}

	public String currentBaseClip() {
		return baseClip;
	}

	/**
	 * True while the locomotion layer is still inside a sprint clip ({@code run_start}, {@code run_loop},
	 * {@code run_end}, {@code tac_sprint_*}) or actively crossfading out of one so weapons NEVER fire
	 * bullets before the rifle finishes raising forward out of low-ready sprint!
	 */
	public boolean isSprintTransitionBlockingFire() {
		if (isSprintLocomotionClip(baseClip)) {
			return true;
		}
		return prevBaseClip != null
			&& isSprintLocomotionClip(prevBaseClip)
			&& baseCrossfadeDurationS > 1e-4f
			&& baseCrossfadeElapsedS < baseCrossfadeDurationS * 0.92f;
	}

	private static boolean isSprintLocomotionClip(String clip) {
		if (clip == null) {
			return false;
		}
		return "run_start".equals(clip)
			|| "run_loop".equals(clip)
			|| "run_end".equals(clip)
			|| "tac_sprint_start".equals(clip)
			|| "tac_sprint_loop".equals(clip);
	}

	public String queuedBaseLoopClip() {
		return queuedBaseLoopClip;
	}

	public String currentActionClip() {
		return actionClip;
	}

	public boolean isActionActive() {
		return actionClip != null && !actionCanceling;
	}

	public float lastActionProgress01() {
		return lastActionProgress01;
	}

	public void setBaseLocomotion(String clipName, float crossfadeS) {
		String target = (clipName == null || clipName.isBlank()) ? "idle" : clipName;
		if (target.equals(baseClip) || (queuedBaseLoopClip != null && target.equals(queuedBaseLoopClip))) {
			return;
		}
		queuedBaseLoopClip = null;
		switchBaseClipImmediate(target, crossfadeS);
	}

	/**
	 * Plays a one-shot locomotion transition clip (e.g., {@code run_start}, {@code tac_sprint_start},
	 * {@code run_end}) before automatically crossfading into {@code loopClip}.
	 */
	public void setBaseLocomotionWithIntro(String introClip, String loopClip, float crossfadeS) {
		String targetLoop = (loopClip == null || loopClip.isBlank()) ? "idle" : loopClip;
		if (introClip == null || introClip.isBlank() || introClip.equals(targetLoop)) {
			setBaseLocomotion(targetLoop, crossfadeS);
			return;
		}
		if (introClip.equals(baseClip) && targetLoop.equals(queuedBaseLoopClip)) {
			return;
		}
		queuedBaseLoopClip = targetLoop;
		switchBaseClipImmediate(introClip, crossfadeS);
	}

	private void switchBaseClipImmediate(String target, float crossfadeS) {
		float fade = Float.isFinite(crossfadeS) ? Math.clamp(crossfadeS, 0.0f, 0.35f) : DEFAULT_CROSSFADE_S;
		if (fade > 1e-4f) {
			prevBaseClip = baseClip;
			prevBaseTimeS = baseTimeS;
			// Snapshot the EXACT rendered base pose (even mid-crossfade!) so rapid strafe/walk/stop/reload
			// transitions ALWAYS glide smoothly from the current barrel position and NEVER teleport!
			prevBasePoseSnapshot = lastEvaluatedBasePose.isEmpty()
				? null
				: new LinkedHashMap<>(lastEvaluatedBasePose);
			baseCrossfadeElapsedS = 0.0f;
			baseCrossfadeDurationS = fade;
		} else {
			prevBaseClip = null;
			prevBasePoseSnapshot = null;
			baseCrossfadeDurationS = 0.0f;
		}
		baseClip = target;
		baseTimeS = 0.0f;
	}

	public void triggerAction(String clipName, float crossfadeS, float speedScale) {
		if (clipName == null || clipName.isBlank()) {
			return;
		}
		actionClip = clipName;
		actionTimeS = 0.0f;
		actionPrevTimeS = -1.0f;
		actionSpeedScale = Float.isFinite(speedScale) ? Math.clamp(speedScale, 0.25f, 4.0f) : 1.0f;
		actionTargetDurationS = 0.0f;
		actionFadeInS = Float.isFinite(crossfadeS) ? Math.clamp(crossfadeS, 0.0f, 0.30f) : DEFAULT_CROSSFADE_S;
		actionFadeOutElapsedS = 0.0f;
		actionFadeOutDurationS = 0.0f;
		actionCanceling = false;
		actionStarted = false;
		lastActionProgress01 = 0.0f;
	}

	/**
	 * Triggers an action clip whose playback speed is scaled dynamically from the resolved clip's own
	 * {@code lengthSec()} to match {@code targetDurationS} (never hardcoding AK-12 lengths for M4A1).
	 */
	public void triggerActionWithTargetDuration(String clipName, float crossfadeS, float targetDurationS) {
		triggerAction(clipName, crossfadeS, 1.0f);
		if (Float.isFinite(targetDurationS) && targetDurationS > 0.05f) {
			this.actionTargetDurationS = targetDurationS;
		}
	}

	public void cancelAction(float crossfadeS) {
		if (actionClip == null) {
			return;
		}
		float fade = Float.isFinite(crossfadeS) ? Math.clamp(crossfadeS, 0.0f, 0.25f) : 0.08f;
		if (fade <= 1e-4f) {
			clearActionImmediate();
		} else {
			actionCanceling = true;
			actionFadeOutElapsedS = 0.0f;
			actionFadeOutDurationS = fade;
		}
	}

	public int activeAdditiveCount() {
		return additives.size();
	}

	public void triggerAdditive(String clipName, float weight01) {
		if (clipName == null || clipName.isBlank()) {
			return;
		}
		if (additives.size() >= MAX_CONCURRENT_ADDITIVES) {
			additives.removeFirst();
		}
		additives.add(new AdditiveInstance(clipName, weight01));
	}

	/**
	 * Smoothly fades out and removes any active additive instances matching {@code clipName}.
	 */
	public void cancelAdditive(String clipName, float fadeOutS) {
		if (clipName == null || clipName.isBlank()) {
			return;
		}
		float fade = Float.isFinite(fadeOutS) ? Math.clamp(fadeOutS, 0.0f, 0.35f) : 0.10f;
		Iterator<AdditiveInstance> it = additives.iterator();
		while (it.hasNext()) {
			AdditiveInstance inst = it.next();
			if (clipName.equals(inst.clipName)) {
				if (fade <= 1e-4f) {
					it.remove();
				} else if (!inst.fadingOut) {
					inst.fadingOut = true;
					inst.fadeOutElapsedS = 0.0f;
					inst.fadeOutDurationS = fade;
				}
			}
		}
	}

	/**
	 * Drives a stateful {@code hold_on_last_frame} additive clip (e.g. {@code ads_in}, {@code wall_retract},
	 * {@code cover_mount}) with deduplication so repeated state transitions never stack and exiting the state
	 * cleanly fades the clip out to zero residual bias.
	 */
	public void setHeldAdditive(String clipName, boolean active, float weight01, float fadeOutS) {
		if (clipName == null || clipName.isBlank()) {
			return;
		}
		if (active) {
			boolean alreadyHeld = false;
			Iterator<AdditiveInstance> it = additives.iterator();
			while (it.hasNext()) {
				AdditiveInstance inst = it.next();
				if (clipName.equals(inst.clipName)) {
					if (!inst.fadingOut && !alreadyHeld) {
						alreadyHeld = true;
					} else {
						it.remove();
					}
				}
			}
			if (!alreadyHeld) {
				triggerAdditive(clipName, weight01);
			}
		} else {
			cancelAdditive(clipName, fadeOutS);
		}
	}

	public EvaluatedPose stepAndEvaluate(GeoAnimationSet clips, float dtS, float adsProgress01) {
		if (clips == null) {
			return EvaluatedPose.EMPTY;
		}
		float dt = Float.isFinite(dtS) ? Math.clamp(dtS, 0.0f, 0.25f) : 0.0f;
		float ads = Float.isFinite(adsProgress01) ? Math.clamp(adsProgress01, 0.0f, 1.0f) : 0.0f;
		List<String> triggeredSounds = new ArrayList<>(4);

		// 1) Advance BaseLocomotionLayer (chaining any intro transition into its queued loop) and blend crossfade.
		baseTimeS += dt;
		Optional<AnimationClip> curBaseOpt = resolveClip(clips, baseClip);
		if (queuedBaseLoopClip != null) {
			if (curBaseOpt.isEmpty() || curBaseOpt.get().loop()
				|| baseTimeS >= Math.max(0.02f, curBaseOpt.get().lengthSec() - 0.03f)) {
				String nextLoop = queuedBaseLoopClip;
				queuedBaseLoopClip = null;
				switchBaseClipImmediate(nextLoop, 0.08f);
				curBaseOpt = resolveClip(clips, baseClip);
			}
		}
		Map<String, BoneMotion> composite = new LinkedHashMap<>();
		if (curBaseOpt.isPresent()) {
			composite.putAll(sampleBaseClipNormalized(curBaseOpt.get(), baseTimeS));
		}
		if ((prevBaseClip != null || prevBasePoseSnapshot != null) && baseCrossfadeDurationS > 1e-4f) {
			prevBaseTimeS += dt;
			baseCrossfadeElapsedS += dt;
			float alpha = Math.clamp(baseCrossfadeElapsedS / baseCrossfadeDurationS, 0.0f, 1.0f);
			float smoothAlpha = alpha * alpha * (3.0f - 2.0f * alpha);
			if (alpha < 1.0f) {
				Map<String, BoneMotion> prevPose = prevBasePoseSnapshot;
				if (prevPose == null && prevBaseClip != null) {
					Optional<AnimationClip> prevOpt = resolveClip(clips, prevBaseClip);
					if (prevOpt.isPresent()) {
						prevPose = sampleBaseClipNormalized(prevOpt.get(), prevBaseTimeS);
					}
				}
				if (prevPose != null) {
					composite = blendPoseMaps(prevPose, composite, smoothAlpha);
				}
			} else {
				prevBaseClip = null;
				prevBasePoseSnapshot = null;
				baseCrossfadeDurationS = 0.0f;
			}
		}

		lastEvaluatedBasePose.clear();
		lastEvaluatedBasePose.putAll(composite);
		lastBaseWeaponBody = composite.getOrDefault("weapon_body", BoneMotion.ZERO);

		// 2) Advance ActionLayer, emit sound cues, and composite onto base.
		boolean showExtraMag = false;
		if (actionClip != null) {
			Optional<AnimationClip> actOpt = resolveClip(clips, actionClip);
			if (actOpt.isEmpty()) {
				clearActionImmediate();
			} else {
				AnimationClip act = actOpt.get();
				boolean holdLast = act.holdOnLastFrame() || "put_away".equals(actionClip);
				float effectiveSpeed = (actionTargetDurationS > 0.05f && act.lengthSec() > 0.05f)
					? Math.clamp(act.lengthSec() / actionTargetDurationS, 0.28f, 2.5f)
					: actionSpeedScale;
				float prevT = actionStarted ? actionTimeS : -1e-4f;
				if (!actionCanceling) {
					actionTimeS += dt * effectiveSpeed;
					if (holdLast && act.lengthSec() > 1e-4f) {
						actionTimeS = Math.min(actionTimeS, act.lengthSec());
					}
				}
				actionStarted = true;
				lastActionProgress01 = act.lengthSec() > 1e-4f
					? Math.clamp(actionTimeS / act.lengthSec(), 0.0f, 1.0f)
					: 0.0f;
				collectSoundCues(act, prevT, actionTimeS, triggeredSounds);
				actionPrevTimeS = actionTimeS;

				float actWeight = 1.0f;
				if (actionFadeInS > 1e-4f && actionTimeS < actionFadeInS) {
					float u = Math.clamp(actionTimeS / actionFadeInS, 0.0f, 1.0f);
					actWeight = u * u * (3.0f - 2.0f * u);
				}
				if (actionCanceling) {
					actionFadeOutElapsedS += dt;
					float remain = 1.0f - Math.clamp(actionFadeOutElapsedS / Math.max(1e-4f, actionFadeOutDurationS), 0.0f, 1.0f);
					actWeight *= remain * remain * (3.0f - 2.0f * remain);
				} else if (!act.loop() && !holdLast && act.lengthSec() > 1e-4f) {
					float tailStart = Math.max(0.0f, act.lengthSec() - 0.08f);
					if (actionTimeS > tailStart) {
						float u = Math.clamp((actionTimeS - tailStart) / Math.max(1e-4f, act.lengthSec() - tailStart), 0.0f, 1.0f);
						actWeight *= 1.0f - (u * u * (3.0f - 2.0f * u));
					}
				}

				if (actWeight > 1e-4f) {
					Map<String, BoneMotion> actPose = act.sampleAll(actionTimeS);
					for (var entry : actPose.entrySet()) {
						String bone = entry.getKey();
						BoneMotion am = entry.getValue();
						if ("camera".equals(bone)) {
							BoneMotion curCam = composite.getOrDefault("camera", BoneMotion.ZERO);
							composite.put("camera", addMotion(curCam, am, actWeight));
							continue;
						}
						BoneMotion baseM = composite.getOrDefault(bone, BoneMotion.ZERO);
						float w = ACTION_OVERRIDE_BONES.contains(bone) ? Math.min(1.0f, actWeight * 1.15f) : actWeight;
						composite.put(bone, lerpMotion(baseM, am, Math.clamp(w, 0.0f, 1.0f)));
					}
					BoneMotion extraMag = actPose.get("slot_mag_extra");
					if (extraMag != null && (extraMag.scaleX() > 0.05f || extraMag.scaleY() > 0.05f || extraMag.scaleZ() > 0.05f)) {
						showExtraMag = true;
					}
				}

				boolean finished = actionCanceling
					? (actionFadeOutElapsedS >= actionFadeOutDurationS)
					: (!act.loop() && !holdLast && actionTimeS >= act.lengthSec());
				if (finished) {
					clearActionImmediate();
				}
			}
		}

		// 3) Advance AdditiveLayer clips and sum onto composite.
		Iterator<AdditiveInstance> it = additives.iterator();
		while (it.hasNext()) {
			AdditiveInstance inst = it.next();
			Optional<AnimationClip> addOpt = resolveClip(clips, inst.clipName);
			if (addOpt.isEmpty()) {
				it.remove();
				continue;
			}
			AnimationClip clip = addOpt.get();
			float prevT = inst.started ? inst.timeS : -1e-4f;
			inst.timeS += dt;
			inst.started = true;
			collectSoundCues(clip, prevT, inst.timeS, triggeredSounds);
			inst.prevTimeS = inst.timeS;

			float effWeight = inst.weight01;
			if (inst.fadingOut) {
				inst.fadeOutElapsedS += dt;
				float remain = 1.0f - Math.clamp(inst.fadeOutElapsedS / Math.max(1e-4f, inst.fadeOutDurationS), 0.0f, 1.0f);
				effWeight *= remain * remain * (3.0f - 2.0f * remain);
			}
			if (effWeight > 1e-4f) {
				Map<String, BoneMotion> addPose = clip.sampleAll(inst.timeS);
				for (var entry : addPose.entrySet()) {
					String bone = entry.getKey();
					BoneMotion cur = composite.getOrDefault(bone, BoneMotion.ZERO);
					composite.put(bone, addMotion(cur, entry.getValue(), effWeight));
				}
			}

			boolean expired = inst.fadingOut
				? (inst.fadeOutElapsedS >= inst.fadeOutDurationS)
				: (!clip.loop() && !clip.holdOnLastFrame() && inst.timeS >= clip.lengthSec());
			if (expired) {
				it.remove();
			}
		}

		// 4) Extract camera bone and damp proportionally in ADS (1 - ads * 0.70).
		BoneMotion cam = composite.remove("camera");
		float camScale = 1.0f - ads * ADS_CAMERA_DAMP_FACTOR;
		float camPitchDeg = 0.0f;
		float camYawDeg = 0.0f;
		float camRollDeg = 0.0f;
		float camOffX = 0.0f;
		float camOffY = 0.0f;
		float camOffZ = 0.0f;
		if (cam != null) {
			camPitchDeg = finiteOrZero((float) Math.toDegrees(cam.rotXRad()) * camScale);
			camYawDeg = finiteOrZero((float) Math.toDegrees(cam.rotYRad()) * camScale);
			camRollDeg = finiteOrZero((float) Math.toDegrees(cam.rotZRad()) * camScale);
			camOffX = finiteOrZero((-cam.dx() / UNITS_PER_METER) * camScale);
			camOffY = finiteOrZero((cam.dy() / UNITS_PER_METER) * camScale);
			camOffZ = finiteOrZero((cam.dz() / UNITS_PER_METER) * camScale);
		}

		return new EvaluatedPose(
			Collections.unmodifiableMap(composite),
			camPitchDeg,
			camYawDeg,
			camRollDeg,
			camOffX,
			camOffY,
			camOffZ,
			showExtraMag,
			triggeredSounds.isEmpty() ? List.of() : List.copyOf(triggeredSounds)
		);
	}

	private void clearActionImmediate() {
		actionClip = null;
		actionTimeS = 0.0f;
		actionPrevTimeS = -1.0f;
		actionTargetDurationS = 0.0f;
		actionFadeOutElapsedS = 0.0f;
		actionFadeOutDurationS = 0.0f;
		actionCanceling = false;
		actionStarted = false;
		lastActionProgress01 = 0.0f;
	}

	private static boolean isSprintBaseClip(String name) {
		return "run_start".equals(name) || "run_loop".equals(name) || "run_end".equals(name)
			|| "tac_sprint_start".equals(name) || "tac_sprint_loop".equals(name);
	}

	/**
	 * Normalizes legacy right-tilted sprint clips to cross-chest LEFT tilt in mirrored view space
	 * ({@code mirrorScale} flips X, turning positive raw geo {@code rotY/rotZ} into right tilt), while leaving
	 * any user-authored left-tilted sprint clip ({@code peakRotY <= 2 deg}) untouched.
	 */
	private static Map<String, BoneMotion> sampleBaseClipNormalized(AnimationClip clip, float timeSec) {
		Map<String, BoneMotion> sampled = clip.sampleAll(timeSec);
		if (!isSprintBaseClip(clip.name())) {
			return sampled;
		}
		var track = clip.bones().get("weapon_body");
		if (track == null) {
			track = clip.bones().get("weapon_root");
		}
		if (track == null || track.rotationDeg().isEmpty()) {
			return sampled;
		}
		float peakAbsY = 0.0f;
		float signedPeakY = 0.0f;
		for (var kf : track.rotationDeg()) {
			float ay = Math.abs(kf.y());
			if (ay > peakAbsY) {
				peakAbsY = ay;
				signedPeakY = kf.y();
			}
		}
		if (signedPeakY <= 2.0f) {
			return sampled;
		}
		Map<String, BoneMotion> out = new LinkedHashMap<>(sampled);
		for (String rootName : new String[] {"weapon_body", "weapon_root"}) {
			BoneMotion bm = out.get(rootName);
			if (bm != null) {
				out.put(rootName, new BoneMotion(
					bm.dx(), bm.dy(), bm.dz(),
					bm.rotXRad(), -bm.rotYRad(), -bm.rotZRad(),
					bm.scaleX(), bm.scaleY(), bm.scaleZ()
				));
			}
		}
		return out;
	}

	private static Optional<AnimationClip> resolveClip(GeoAnimationSet clips, String name) {
		Optional<AnimationClip> direct = clips.findClip(name);
		if (direct.isPresent()) {
			return direct;
		}
		return switch (name) {
			case "reload_empty" -> clips.findClip("reload_dry");
			case "reload_dry" -> clips.findClip("reload_empty");
			case "draw" -> clips.findClip("equip");
			case "draw_first" -> clips.findClip("draw").or(() -> clips.findClip("equip"));
			default -> Optional.empty();
		};
	}

	private static void collectSoundCues(AnimationClip clip, float prevT, float curT, List<String> out) {
		List<SoundEffectCue> cues = clip.soundEffects();
		if (cues.isEmpty()) {
			return;
		}
		for (SoundEffectCue cue : cues) {
			float ct = cue.timeSec();
			if (ct > prevT && ct <= curT) {
				out.add(cue.effectId());
			}
		}
	}

	private static Map<String, BoneMotion> blendPoseMaps(
		Map<String, BoneMotion> a,
		Map<String, BoneMotion> b,
		float alpha
	) {
		Map<String, BoneMotion> out = new LinkedHashMap<>(a.size() + b.size());
		for (var e : a.entrySet()) {
			BoneMotion bm = b.getOrDefault(e.getKey(), BoneMotion.ZERO);
			out.put(e.getKey(), lerpMotion(e.getValue(), bm, alpha));
		}
		for (var e : b.entrySet()) {
			if (!out.containsKey(e.getKey())) {
				out.put(e.getKey(), lerpMotion(BoneMotion.ZERO, e.getValue(), alpha));
			}
		}
		return out;
	}

	private static BoneMotion lerpMotion(BoneMotion a, BoneMotion b, float t) {
		float w = Math.clamp(t, 0.0f, 1.0f);
		return new BoneMotion(
			finiteOrZero(a.dx() + (b.dx() - a.dx()) * w),
			finiteOrZero(a.dy() + (b.dy() - a.dy()) * w),
			finiteOrZero(a.dz() + (b.dz() - a.dz()) * w),
			finiteOrZero(a.rotXRad() + (b.rotXRad() - a.rotXRad()) * w),
			finiteOrZero(a.rotYRad() + (b.rotYRad() - a.rotYRad()) * w),
			finiteOrZero(a.rotZRad() + (b.rotZRad() - a.rotZRad()) * w),
			finiteOrOne(a.scaleX() + (b.scaleX() - a.scaleX()) * w),
			finiteOrOne(a.scaleY() + (b.scaleY() - a.scaleY()) * w),
			finiteOrOne(a.scaleZ() + (b.scaleZ() - a.scaleZ()) * w)
		);
	}

	private static BoneMotion addMotion(BoneMotion base, BoneMotion delta, float weight) {
		float w = Float.isFinite(weight) ? weight : 0.0f;
		return new BoneMotion(
			finiteOrZero(base.dx() + delta.dx() * w),
			finiteOrZero(base.dy() + delta.dy() * w),
			finiteOrZero(base.dz() + delta.dz() * w),
			finiteOrZero(base.rotXRad() + delta.rotXRad() * w),
			finiteOrZero(base.rotYRad() + delta.rotYRad() * w),
			finiteOrZero(base.rotZRad() + delta.rotZRad() * w),
			finiteOrOne(base.scaleX() * (1.0f + (delta.scaleX() - 1.0f) * w)),
			finiteOrOne(base.scaleY() * (1.0f + (delta.scaleY() - 1.0f) * w)),
			finiteOrOne(base.scaleZ() * (1.0f + (delta.scaleZ() - 1.0f) * w))
		);
	}

	private static float finiteOrZero(float v) {
		return Float.isFinite(v) ? v : 0.0f;
	}

	private static float finiteOrOne(float v) {
		return Float.isFinite(v) ? v : 1.0f;
	}
}
