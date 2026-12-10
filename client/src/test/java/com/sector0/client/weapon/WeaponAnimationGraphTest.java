package com.sector0.client.weapon;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.medical.MedicalAssetRegistry.AnimationClip;
import com.sector0.client.medical.MedicalAssetRegistry.GeoAnimationSet;
import com.sector0.client.medical.MedicalAssetRegistry.LerpMode;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModelLoader;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;

import static org.junit.jupiter.api.Assertions.*;

final class WeaponAnimationGraphTest {
	private static final List<String> REQUIRED_BASE_CLIPS = List.of(
		"idle", "walk_forward", "walk_backward", "walk_strafe_l", "walk_strafe_r", "walk_aiming",
		"run_start", "run_loop", "tac_sprint_start", "tac_sprint_loop", "run_end",
		"crouch_idle", "prone_idle", "crawl_loop"
	);
	private static final List<String> REQUIRED_ACTION_CLIPS = List.of(
		"draw_first", "draw", "put_away", "reload_tactical", "reload_empty",
		"mag_check", "inspect", "inspect_empty", "fire_mode_switch", "tactical_toggle",
		"melee_bash", "attach_swap", "roll_tuck"
	);
	private static final List<String> REQUIRED_ADDITIVE_CLIPS = List.of(
		"fire", "fire_ads", "fire_last_round", "dry_fire", "ads_in", "ads_out",
		"jump_start", "land_soft", "land_heavy", "wall_retract", "cover_mount"
	);

	@Test
	void catmullRomAndHoldOnLastFrameParseAndInterpolateSmoothly() {
		String json = """
			{
			  "format_version": "1.8.0",
			  "animations": {
			    "smooth_action": {
			      "loop": "hold_on_last_frame",
			      "animation_length": 0.6,
			      "sound_effects": {
			        "0.15": { "effect": "mag_out" },
			        "0.45": "mag_in"
			      },
			      "bones": {
			        "weapon_body": {
			          "rotation": {
			            "0.0": { "vector": [0, 0, 0], "lerp_mode": "catmullrom" },
			            "0.2": { "vector": [20, 0, 0], "lerp_mode": "catmullrom" },
			            "0.4": { "vector": [25, 0, 0], "lerp_mode": "catmullrom" },
			            "0.6": { "vector": [10, 0, 0], "lerp_mode": "catmullrom" }
			          }
			        }
			      }
			    }
			  }
			}
			""";
		GeoAnimationSet set = GeoAnimationSet.parse(json);
		AnimationClip clip = set.findClip("smooth_action").orElseThrow();
		assertFalse(clip.loop());
		assertTrue(clip.holdOnLastFrame());
		assertEquals(2, clip.soundEffects().size());
		assertEquals("mag_out", clip.soundEffects().get(0).effectId());
		assertEquals("mag_in", clip.soundEffects().get(1).effectId());
		assertEquals(LerpMode.CATMULLROM, clip.bones().get("weapon_body").rotationDeg().get(1).lerpMode());

		// At t=0.3 (midpoint between 20 and 25 deg), Catmull-Rom arches higher than piecewise-linear 22.5 deg!
		BoneMotion mid = clip.sampleBone("weapon_body", 0.30f);
		float midDeg = (float) Math.toDegrees(mid.rotXRad());
		assertTrue(Math.abs(midDeg - 22.5f) > 0.4f, "Catmull-Rom midpoint should curve smoothly above linear 22.5 deg, got " + midDeg);

		// Past clip length, hold_on_last_frame holds final 10 deg pose.
		BoneMotion held = clip.sampleBone("weapon_body", 1.25f);
		assertEquals(10.0f, (float) Math.toDegrees(held.rotXRad()), 1e-3f);

		// Sound cues fire strictly once when crossed across steps.
		WeaponAnimationGraph graph = new WeaponAnimationGraph();
		graph.triggerAction("smooth_action", 0.0f, 1.0f);
		List<String> fired = new ArrayList<>();
		for (int i = 0; i < 12; i++) {
			fired.addAll(graph.stepAndEvaluate(set, 0.06f, 0.0f).triggeredSoundEffects());
		}
		assertEquals(List.of("mag_out", "mag_in"), fired);
		assertTrue(graph.isActionActive(), "hold_on_last_frame clip stays active until canceled");
	}

	@Test
	void threeLayerCompositeBlendsLocomotionActionAndAdditiveAndDampsCameraInAds() {
		String json = """
			{
			  "format_version": "1.8.0",
			  "animations": {
			    "idle": {
			      "loop": true,
			      "animation_length": 1.0,
			      "bones": {
			        "weapon_body": { "position": { "0.0": [0, 0, 0], "1.0": [0, 0, 0] } },
			        "left_forearm": { "position": { "0.0": [0, 0, 0], "1.0": [0, 0, 0] } }
			      }
			    },
			    "reload_tactical": {
			      "animation_length": 0.8,
			      "bones": {
			        "camera": {
			          "rotation": { "0.0": [0, 0, 0], "0.4": [10, -4, 6], "0.8": [0, 0, 0] }
			        },
			        "left_forearm": {
			          "position": { "0.0": [0, 0, 0], "0.4": [1.5, -2.5, 1.0], "0.8": [0, 0, 0] }
			        },
			        "slot_mag_extra": {
			          "scale": { "0.0": [0, 0, 0], "0.25": [1, 1, 1], "0.65": [1, 1, 1], "0.8": [0, 0, 0] }
			        }
			      }
			    },
			    "fire": {
			      "animation_length": 0.14,
			      "bones": {
			        "bolt_carrier": {
			          "position": { "0.0": [0, 0, 0], "0.05": [0, 0, 3.0], "0.14": [0, 0, 0] }
			        }
			      }
			    }
			  }
			}
			""";
		GeoAnimationSet set = GeoAnimationSet.parse(json);
		WeaponAnimationGraph hipGraph = new WeaponAnimationGraph();
		hipGraph.triggerAction("reload_tactical", 0.08f, 1.0f);
		WeaponAnimationGraph.EvaluatedPose hipMid = null;
		for (int i = 0; i < 8; i++) {
			hipMid = hipGraph.stepAndEvaluate(set, 0.05f, 0.0f);
		}
		assertNotNull(hipMid);
		assertTrue(hipMid.showExtraMag(), "slot_mag_extra scale=1 must enable showExtraMag");
		assertEquals(10.0f, hipMid.cameraPitchDeg(), 0.25f);
		assertEquals(1.5f, hipMid.boneMotions().get("left_forearm").dx(), 0.05f);

		// Same action in full ADS (ads=1.0) damps camera pitch/yaw/roll to 30% (1 - 0.70).
		WeaponAnimationGraph adsGraph = new WeaponAnimationGraph();
		adsGraph.triggerAction("reload_tactical", 0.08f, 1.0f);
		WeaponAnimationGraph.EvaluatedPose adsMid = null;
		for (int i = 0; i < 8; i++) {
			adsMid = adsGraph.stepAndEvaluate(set, 0.05f, 1.0f);
		}
		assertNotNull(adsMid);
		assertEquals(3.0f, adsMid.cameraPitchDeg(), 0.15f);

		// Additive fire impulse overlays bolt_carrier cleanly on top of base/action.
		hipGraph.triggerAdditive("fire", 1.0f);
		WeaponAnimationGraph.EvaluatedPose fired = hipGraph.stepAndEvaluate(set, 0.05f, 0.0f);
		assertTrue(fired.boneMotions().get("bolt_carrier").dz() > 2.5f);
	}

	@Test
	void bothRiflesShipFullCodTaczClipSuiteWithCameraArmsAndSoundCues() throws Exception {
		Path repoRoot = Path.of("..").toAbsolutePath().normalize();
		for (String rifle : List.of("ak12_2023", "m4a1_block2")) {
			Path animPath = repoRoot.resolve("assets/weapons").resolve(rifle).resolve(rifle + ".animation.json");
			assertTrue(Files.exists(animPath), "missing animation file: " + animPath);
			GeoAnimationSet set = GeoAnimationSet.parse(Files.readString(animPath));

			for (String clipName : REQUIRED_BASE_CLIPS) {
				assertTrue(set.findClip(clipName).isPresent(), rifle + " missing base clip: " + clipName);
			}
			for (String clipName : REQUIRED_ACTION_CLIPS) {
				AnimationClip clip = set.findClip(clipName)
					.orElseThrow(() -> new AssertionError(rifle + " missing action clip: " + clipName));
				assertTrue(clip.bones().containsKey("camera"), rifle + "." + clipName + " must animate camera bone");
				assertTrue(clip.bones().containsKey("right_arm_root"), rifle + "." + clipName + " must animate right_arm_root");
				assertTrue(clip.bones().containsKey("right_forearm"), rifle + "." + clipName + " must animate right_forearm");
				assertTrue(clip.bones().containsKey("left_arm_root"), rifle + "." + clipName + " must animate left_arm_root");
				assertTrue(clip.bones().containsKey("left_forearm"), rifle + "." + clipName + " must animate left_forearm");
				boolean hasNonLinear = clip.bones().values().stream()
					.flatMap(bt -> java.util.stream.Stream.concat(bt.position().stream(), bt.rotationDeg().stream()))
					.anyMatch(kf -> kf.lerpMode() != LerpMode.LINEAR);
				assertTrue(hasNonLinear, rifle + "." + clipName + " must use Catmull-Rom or cubic non-linear keyframes");
			}
			for (String clipName : REQUIRED_ADDITIVE_CLIPS) {
				assertTrue(set.findClip(clipName).isPresent(), rifle + " missing additive clip: " + clipName);
			}

			// Tactical & empty reloads must show slot_mag_extra and declare timed sound_effects cues!
			for (String reloadClip : List.of("reload_tactical", "reload_empty")) {
				AnimationClip clip = set.findClip(reloadClip).orElseThrow();
				assertTrue(clip.bones().containsKey("slot_mag_extra"), rifle + "." + reloadClip + " must animate slot_mag_extra");
				assertFalse(clip.soundEffects().isEmpty(), rifle + "." + reloadClip + " must declare sound_effects cues");
			}
		}
	}

	@Test
	void twoBoneArmIkRespectsSegmentLengthsAndElbowBendDirection() {
		org.joml.Vector3f shoulder = new org.joml.Vector3f(0.18f, -0.25f, 0.30f);
		org.joml.Vector3f wrist = new org.joml.Vector3f(0.02f, -0.05f, -0.08f);
		org.joml.Vector3f poleDownRight = new org.joml.Vector3f(0.45f, -0.85f, 0.20f);
		float l1 = 0.28f;
		float l2 = 0.28f;
		FirstPersonArmRenderer.TwoBoneArmPose pose = FirstPersonArmRenderer.solveTwoBoneArmIk(
			shoulder, wrist, poleDownRight, l1, l2
		);
		assertEquals(l1, shoulder.distance(pose.elbow()), 1e-3f, "upper arm length preserved");
		assertEquals(l2, pose.elbow().distance(pose.wrist()), 1e-3f, "forearm length preserved");
		assertEquals(wrist.x, pose.wrist().x, 1e-3f);
		assertEquals(wrist.y, pose.wrist().y, 1e-3f);
		assertEquals(wrist.z, pose.wrist().z, 1e-3f);
		// Elbow must bend downward below the shoulder-to-wrist midpoint!
		float midY = 0.5f * (shoulder.y + wrist.y);
		assertTrue(pose.elbow().y < midY, "elbow should drop naturally below shoulder-wrist line");

		// Unreachable distant target remains finite and clamped to l1 + l2.
		FirstPersonArmRenderer.TwoBoneArmPose stretched = FirstPersonArmRenderer.solveTwoBoneArmIk(
			shoulder, new org.joml.Vector3f(0.0f, 0.0f, -5.0f), poleDownRight, l1, l2
		);
		assertTrue(Float.isFinite(stretched.elbow().x) && Float.isFinite(stretched.wrist().z));
		assertTrue(shoulder.distance(stretched.wrist()) <= l1 + l2 + 1e-3f);
	}

	@Test
	void hotbarQueueHandlesRapidSwitchCancelAndOneTimeDrawFirst() {
		WeaponClientState ws = new WeaponClientState();
		ws.syncHeldItemFromPlayer(
			"ak12_2023", new String[] {"", "", "", "", "mag_ak12_30"},
			1, 29, 30, false, 1, 1, 7777L
		);
		// First equip of nonce 7777 plays DRAW_FIRST once and marks nonce as drawn.
		assertEquals(WeaponClientState.WeaponActionAnim.DRAW_FIRST, ws.actionAnim());
		assertTrue(ws.hasPlayedDrawFirst(7777L));

		// Rapid switch 1 -> 2 -> 3 during put_away (0.38 s) defers cleanly without deadlock and lands on slot 3!
		assertTrue(ws.requestHotbarSwitch(1, 2, true, false));
		assertEquals(2, ws.pendingHotbarSlot());
		assertEquals(-1, ws.tickHotbarQueue(0.10f));
		assertTrue(ws.requestHotbarSwitch(1, 3, true, false));
		assertEquals(3, ws.pendingHotbarSlot());
		assertEquals(-1, ws.tickHotbarQueue(0.15f)); // 0.25 s < 0.38 s (+50% holster)
		assertEquals(3, ws.tickHotbarQueue(0.18f));  // 0.43 s >= 0.38 s
		assertEquals(-1, ws.pendingHotbarSlot());
		// PUT_AWAY stays clamped at stowed pose until slot swaps (prevents 1-frame teleport back to idle!)
		assertEquals(WeaponClientState.WeaponActionAnim.PUT_AWAY, ws.actionAnim());

		// Switching back to current slot cancels put_away cleanly.
		assertTrue(ws.requestHotbarSwitch(1, 4, true, false));
		assertTrue(ws.requestHotbarSwitch(1, 1, true, false));
		assertEquals(-1, ws.pendingHotbarSlot());
		assertEquals(-1, ws.tickHotbarQueue(0.50f));

		// Re-equipping same weapon nonce 7777 plays fast EQUIP (draw), NOT DRAW_FIRST again!
		ws.syncHeldItemFromPlayer("", null);
		ws.syncHeldItemFromPlayer(
			"ak12_2023", new String[] {"", "", "", "", "mag_ak12_30"},
			1, 29, 30, false, 1, 1, 7777L
		);
		assertEquals(WeaponClientState.WeaponActionAnim.EQUIP, ws.actionAnim());
	}

	@Test
	void combatRollCameraFlipsSmoothly360AndStopsAtSolidWalls() {
		WeaponProceduralPhysics phys = new WeaponProceduralPhysics();
		// Upright forward combat roll performs full smooth 360-deg somersault pitch
		assertTrue(phys.tryStartCombatRoll(false, 0.0f, 1.0f, 0.0f, -1.0f));
		float maxPitch = 0.0f;
		for (int step = 0; step < 27; step++) {
			phys.stepMovementKinematics(0.02f, false, false, 0.0f, 0.0f, 0.0f, true);
			maxPitch = Math.max(maxPitch, phys.rollCameraPitchDeg());
			assertTrue(Math.abs(phys.rollCameraRollDeg()) <= 25.0f);
		}
		assertTrue(maxPitch > 330.0f, "standing forward combat roll must flip 1P camera smoothly ~360 deg, peak=" + maxPitch);

		// Prone left barrel roll performs full smooth +360-deg camera roll (LEFT bank in Camera.rotateZ)
		phys.reset();
		assertTrue(phys.tryStartCombatRoll(true, -1.0f, 0.0f, -1.0f, 0.0f));
		float maxRoll = 0.0f;
		for (int step = 0; step < 27; step++) {
			phys.stepMovementKinematics(0.02f, false, true, 0.0f, 0.0f, 0.0f, true);
			maxRoll = Math.max(maxRoll, phys.rollCameraRollDeg());
		}
		assertTrue(maxRoll > 330.0f, "prone left barrel roll must rotate 1P camera smoothly ~+360 deg LEFT, max=" + maxRoll);

		// Prone right barrel roll performs full smooth -360-deg camera roll (RIGHT bank in Camera.rotateZ)
		phys.reset();
		assertTrue(phys.tryStartCombatRoll(true, 1.0f, 0.0f, 1.0f, 0.0f));
		float minRoll = 0.0f;
		for (int step = 0; step < 27; step++) {
			phys.stepMovementKinematics(0.02f, false, true, 0.0f, 0.0f, 0.0f, true);
			minRoll = Math.min(minRoll, phys.rollCameraRollDeg());
		}
		assertTrue(minRoll < -330.0f, "prone right barrel roll must rotate 1P camera smoothly ~-360 deg RIGHT, min=" + minRoll);

		// Solid wall at bx >= 2 must halt +X roll displacement before cylinder enters x = 2.0
		double[] safe = WeaponProceduralPhysics.clampRollDisplacementAgainstWalls(
			1.55, 0.0, 0.5, 0.80, 0.0,
			(bx, by, bz) -> bx >= 2 && by >= 0 && by <= 3
		);
		assertTrue(1.55 + safe[0] <= 2.0 - 0.30, "roll displacement must stop cleanly before solid wall, ended at " + (1.55 + safe[0]));
	}

	@Test
	void firstPersonTacSprintLocksLeftHandOnHandguardAndReloadTracksLiveMag() throws Exception {
		Path repoRoot = Path.of("..").toAbsolutePath().normalize();
		float invU = 1.08f / 32.0f;
		org.joml.Matrix4f mirrorScale = new org.joml.Matrix4f().scaling(-invU, invU, invU);

		for (String rifle : List.of("ak12_2023", "m4a1_block2")) {
			boolean isM4 = "m4a1_block2".equals(rifle);
			var geo = com.sector0.client.model.GeoModelLoader.parse(
				Files.readString(repoRoot.resolve("assets/weapons").resolve(rifle).resolve(rifle + ".geo.json"))
			);
			GeoAnimationSet anims = GeoAnimationSet.parse(
				Files.readString(repoRoot.resolve("assets/weapons").resolve(rifle).resolve(rifle + ".animation.json"))
			);

			// 1) Tac-sprint: left fist MUST remain strictly locked to hand_left_ik (zero detachment!)
			WeaponAnimationGraph tacGraph = new WeaponAnimationGraph();
			tacGraph.setBaseLocomotion("tac_sprint_loop", 0.0f);
			for (int i = 0; i < 12; i++) {
				WeaponAnimationGraph.EvaluatedPose pose = tacGraph.stepAndEvaluate(anims, 0.05f, 0.0f);
				var rawBones = WeaponWorldRenderer.resolveRawGeoBones(geo, pose.boneMotions());
				var expectedLeftIk = WeaponWorldRenderer.resolveBoneOffsetLocalMeters(
					geo, rawBones, mirrorScale, "hand_left_ik", 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f
				).add(-0.006f, -0.024f, 0.006f);
				var targets = WeaponWorldRenderer.computeFirstPersonArmTargets(
					geo, rawBones, mirrorScale, invU,
					null, false, isM4,
					0.0f, 0.0f, false, WeaponClientState.WeaponActionAnim.IDLE, 0.0f,
					pose, pose.boneMotions(), null
				);
				float err = targets.leftFistM().distance(expectedLeftIk);
				assertTrue(err < 1e-3f, rifle + " tac_sprint left fist detached by " + err + " m");
			}

			// 2) Reload tactical & empty: slot_mag scale-hiding works, extra mag stays in viewport, and left fist stays locked onto active mag!
			for (String clipName : List.of("reload_tactical", "reload_empty")) {
				boolean dry = "reload_empty".equals(clipName);
				WeaponClientState.WeaponActionAnim actEnum = dry
					? WeaponClientState.WeaponActionAnim.RELOAD_DRY
					: WeaponClientState.WeaponActionAnim.RELOAD_TACTICAL;
				WeaponAnimationGraph relGraph = new WeaponAnimationGraph();
				AnimationClip clip = anims.findClip(clipName).orElseThrow();
				relGraph.triggerActionWithTargetDuration(clipName, 0.06f, clip.lengthSec());
				boolean sawPrimaryHidden = false;
				boolean sawExtraVisible = false;
				// Fine-step (10 ms) check ensures zero single-frame dual-mag overlap and clean hand lock
				int steps = Math.max(40, (int) Math.ceil(clip.lengthSec() / 0.01f));
				float stepDt = clip.lengthSec() / (float) steps;
				for (int step = 0; step < steps; step++) {
					WeaponAnimationGraph.EvaluatedPose pose = relGraph.stepAndEvaluate(anims, stepDt, 0.0f);
					if (!relGraph.isActionActive()) {
						break;
					}
					float p = relGraph.lastActionProgress01();
					boolean primaryHidden = WeaponWorldRenderer.isBoneScaleHidden(pose.boneMotions().get("slot_mag"));
					assertFalse(!primaryHidden && pose.showExtraMag(),
						rifle + " " + clipName + " dual-visible slot_mag + slot_mag_extra overlap at p=" + p);
					if (primaryHidden) {
						sawPrimaryHidden = true;
					}
					if (pose.showExtraMag()) {
						sawExtraVisible = true;
					}
					if (step % 10 != 0) {
						continue;
					}
					var rawBones = WeaponWorldRenderer.resolveRawGeoBones(geo, pose.boneMotions());
					var targets = WeaponWorldRenderer.computeFirstPersonArmTargets(
						geo, rawBones, mirrorScale, invU,
						null, false, isM4,
						0.0f, 0.0f, true, actEnum, p,
						pose, pose.boneMotions(), null
					);
					// During clean mag-grip windows (outside off-screen pouch plunge & bottom palm-slap strike),
					// left fist stays firmly locked onto the active magazine body!
					boolean inGripWindow = (!dry && ((p >= 0.10f && p <= 0.18f) || (p >= 0.40f && p <= 0.53f)))
						|| (dry && ((p >= 0.09f && p <= 0.15f) || (p >= 0.35f && p <= 0.44f)));
					if (inGripWindow) {
						boolean useExtra = pose.showExtraMag() && (primaryHidden || p >= (dry ? 0.27f : 0.32f));
						String tracked = useExtra ? "slot_mag_extra" : "slot_mag";
						float magGripYGeo = isM4 ? -2.4f : -2.8f;
						var magBody = WeaponWorldRenderer.resolveBoneOffsetLocalMeters(
							geo, rawBones, mirrorScale, tracked, 0.0f, magGripYGeo, 0.0f, 0.0f, 0.0f, 0.0f
						);
						float dist = targets.leftFistM().distance(magBody);
						assertTrue(dist < 0.030f, rifle + " " + clipName + " p=" + p + " leftFist detached from " + tracked + " by " + dist + " m");
					}
				}
				assertTrue(sawPrimaryHidden, rifle + " " + clipName + " must scale-hide slot_mag during swap");
				assertTrue(sawExtraVisible, rifle + " " + clipName + " must show slot_mag_extra during swap");
			}
		}
	}

	@Test
	void dynamicReloadDurationScalesM4A1AccuratelyAndTransitionClipsWireCleanly() throws Exception {
		Path repoRoot = Path.of("..").toAbsolutePath().normalize();
		GeoAnimationSet m4Anims = GeoAnimationSet.parse(
			Files.readString(repoRoot.resolve("assets/weapons/m4a1_block2/m4a1_block2.animation.json"))
		);
		GeoAnimationSet akAnims = GeoAnimationSet.parse(
			Files.readString(repoRoot.resolve("assets/weapons/ak12_2023/ak12_2023.animation.json"))
		);
		// Verify 1:1 durations directly against weapons_catalog.json SSOT + [0, lengthSec()] bounds across all clips
		JsonObject catalog = JsonParser.parseString(
			Files.readString(repoRoot.resolve("assets/weapons/weapons_catalog.json"))
		).getAsJsonObject();
		float m4TacCatalog = 0.0f, m4DryCatalog = 0.0f, akTacCatalog = 0.0f, akDryCatalog = 0.0f;
		for (JsonElement el : catalog.getAsJsonArray("weapons")) {
			JsonObject w = el.getAsJsonObject();
			String id = w.get("id").getAsString();
			if ("m4a1_block2".equals(id)) {
				m4TacCatalog = w.get("reload_tactical_s").getAsFloat();
				m4DryCatalog = w.get("reload_dry_s").getAsFloat();
			} else if ("ak12_2023".equals(id)) {
				akTacCatalog = w.get("reload_tactical_s").getAsFloat();
				akDryCatalog = w.get("reload_dry_s").getAsFloat();
			}
		}
		assertTrue(m4TacCatalog > 0.0f && akDryCatalog > 0.0f, "Catalog reload durations must be present");
		AnimationClip m4Tac = m4Anims.findClip("reload_tactical").orElseThrow();
		assertEquals(m4TacCatalog, m4Tac.lengthSec(), 0.02f);
		assertEquals(m4DryCatalog, m4Anims.findClip("reload_empty").orElseThrow().lengthSec(), 0.02f);
		assertEquals(akTacCatalog, akAnims.findClip("reload_tactical").orElseThrow().lengthSec(), 0.02f);
		assertEquals(akDryCatalog, akAnims.findClip("reload_empty").orElseThrow().lengthSec(), 0.02f);
		for (GeoAnimationSet rifleAnims : new GeoAnimationSet[] { m4Anims, akAnims }) {
			assertEquals(WeaponClientState.DRAW_DURATION_S, rifleAnims.findClip("draw").orElseThrow().lengthSec(), 0.02f);
			assertEquals(WeaponClientState.DRAW_FIRST_DURATION_S, rifleAnims.findClip("draw_first").orElseThrow().lengthSec(), 0.02f);
			assertEquals(WeaponClientState.PUT_AWAY_DURATION_S, rifleAnims.findClip("put_away").orElseThrow().lengthSec(), 0.02f);
			assertEquals(1.55f, rifleAnims.findClip("mag_check").orElseThrow().lengthSec(), 0.02f);
			assertEquals(2.40f, rifleAnims.findClip("inspect").orElseThrow().lengthSec(), 0.02f);
			for (String clipName : rifleAnims.clipNames()) {
				AnimationClip c = rifleAnims.findClip(clipName).orElseThrow();
				for (var bEntry : c.bones().entrySet()) {
					var track = bEntry.getValue();
					for (var kfs : List.of(track.rotationDeg(), track.position(), track.scale())) {
						for (var kf : kfs) {
							assertTrue(kf.timeSec() >= -1e-4f && kf.timeSec() <= c.lengthSec() + 1e-3f,
								clipName + "." + bEntry.getKey() + " OOB keyframe t=" + kf.timeSec() + " len=" + c.lengthSec());
						}
					}
				}
				for (var sfx : c.soundEffects()) {
					assertTrue(sfx.timeSec() >= -1e-4f && sfx.timeSec() <= c.lengthSec() + 1e-3f,
						clipName + " OOB sound_effect " + sfx.effectId() + " t=" + sfx.timeSec() + " len=" + c.lengthSec());
				}
			}
		}

		// M4A1 tactical reload: 1:1 native timing (2.05 s) AND dynamic extended-mag scaling (~2.38 s, 1.16x)
		WeaponAnimationGraph g = new WeaponAnimationGraph();
		g.triggerActionWithTargetDuration("reload_tactical", 0.06f, m4TacCatalog);
		for (int i = 0; i < 20; i++) {
			g.stepAndEvaluate(m4Anims, 0.10f, 0.0f);
		}
		assertTrue(g.isActionActive(), "M4A1 1:1 tactical reload should still be active at 2.00 s");
		g.stepAndEvaluate(m4Anims, 0.10f, 0.0f);
		assertFalse(g.isActionActive(), "M4A1 1:1 tactical reload should complete cleanly by 2.10 s");

		WeaponAnimationGraph gExt = new WeaponAnimationGraph();
		float extReloadS = m4TacCatalog * 1.16f;
		gExt.triggerActionWithTargetDuration("reload_tactical", 0.06f, extReloadS);
		for (int i = 0; i < 23; i++) {
			gExt.stepAndEvaluate(m4Anims, 0.10f, 0.0f);
		}
		assertTrue(gExt.isActionActive(), "M4A1 extended-mag reload should still be active at 2.30 s");
		gExt.stepAndEvaluate(m4Anims, 0.10f, 0.0f);
		assertFalse(gExt.isActionActive(), "M4A1 extended-mag reload should complete cleanly by 2.40 s");

		// Base locomotion transition clips: idle -> run_start -> run_loop -> tac_sprint_start -> tac_sprint_loop -> run_end -> idle
		WeaponAnimationGraph loc = new WeaponAnimationGraph();
		WeaponWorldRenderer.applyBaseLocomotionWithTransitions(loc, "run_loop");
		assertEquals("run_start", loc.currentBaseClip());
		assertEquals("run_loop", loc.queuedBaseLoopClip());
		for (int i = 0; i < 8; i++) {
			loc.stepAndEvaluate(m4Anims, 0.05f, 0.0f);
		}
		assertEquals("run_loop", loc.currentBaseClip());

		WeaponWorldRenderer.applyBaseLocomotionWithTransitions(loc, "tac_sprint_loop");
		assertEquals("tac_sprint_start", loc.currentBaseClip());
		assertEquals("tac_sprint_loop", loc.queuedBaseLoopClip());
		for (int i = 0; i < 8; i++) {
			loc.stepAndEvaluate(m4Anims, 0.05f, 0.0f);
		}
		assertEquals("tac_sprint_loop", loc.currentBaseClip());

		WeaponWorldRenderer.applyBaseLocomotionWithTransitions(loc, "idle");
		assertEquals("run_end", loc.currentBaseClip());
		assertEquals("idle", loc.queuedBaseLoopClip());
		for (int i = 0; i < 10; i++) {
			loc.stepAndEvaluate(m4Anims, 0.05f, 0.0f);
		}
		assertEquals("idle", loc.currentBaseClip());

		// Multi-beat sound_effects cues: mag_release + mag_out, mag_in + mag_slap, bolt_back + bolt_forward all fire!
		WeaponClientState ws = new WeaponClientState();
		ws.syncHeldItemFromPlayer("ak12_2023", new String[] {"", "", "", "", "mag_ak12_30"}, 0, 0, 30, false, 1, 1, 9001L);
		ws.drainPendingFoleyCues();
		ws.startActionAnim(WeaponClientState.WeaponActionAnim.RELOAD_DRY, akDryCatalog);
		int totalCues = 0;
		for (int i = 0; i < 56; i++) {
			WeaponAnimationGraph.EvaluatedPose p = ws.animationGraph().stepAndEvaluate(akAnims, 0.05f, 0.0f);
			ws.updateCameraBoneFromGraph(p);
			totalCues += ws.drainPendingFoleyCues().size();
		}
		assertTrue(totalCues >= 6, "All 6 distinct AK dry-reload beats (mag_release, mag_out, mag_in, mag_slap, bolt_back, bolt_forward) must emit foley, got " + totalCues);

		// Verify M4A1 dry reload emits all 5 beats including bolt_release
		WeaponClientState wsM4 = new WeaponClientState();
		wsM4.syncHeldItemFromPlayer("m4a1_block2", new String[] {"", "", "", "", "mag_pmag_30"}, 0, 0, 30, false, 1, 1, 9002L);
		wsM4.drainPendingFoleyCues();
		wsM4.startActionAnim(WeaponClientState.WeaponActionAnim.RELOAD_DRY, m4DryCatalog);
		int m4Cues = 0;
		for (int i = 0; i < 52; i++) {
			WeaponAnimationGraph.EvaluatedPose p = wsM4.animationGraph().stepAndEvaluate(m4Anims, 0.05f, 0.0f);
			wsM4.updateCameraBoneFromGraph(p);
			m4Cues += wsM4.drainPendingFoleyCues().size();
		}
		assertTrue(m4Cues >= 5, "All 5 distinct M4 dry-reload beats (mag_release, mag_out, mag_in, mag_slap, bolt_release) must emit foley, got " + m4Cues);

		// Held additive transitions (ads_in, wall_retract, cover_mount) must NOT stack on repeated toggles
		// AND must fade out completely to zero residual weapon_body bias on state exit!
		ws.animationGraph().reset();
		for (int rep = 0; rep < 8; rep++) {
			ws.setAdsActive(true);
			ws.updateWallObstruction(0.55f, WeaponProceduralPhysics.ObstructionPose.RETRACTED);
			ws.setLocalMounted(true);
			ws.stepVisualTimers(0.05f, 1.0f, 1.0f, 0.0f, false, false);
			ws.animationGraph().stepAndEvaluate(akAnims, 0.05f, 0.0f);
			assertTrue(ws.animationGraph().activeAdditiveCount() <= 3,
				"Held additives must deduplicate and never stack, got " + ws.animationGraph().activeAdditiveCount());

			ws.setAdsActive(false);
			ws.updateWallObstruction(0.0f, WeaponProceduralPhysics.ObstructionPose.CLEAR);
			ws.setLocalMounted(false);
			ws.stepVisualTimers(0.05f, 1.0f, 1.0f, 0.0f, false, false);
			for (int k = 0; k < 8; k++) {
				ws.animationGraph().stepAndEvaluate(akAnims, 0.05f, 0.0f);
			}
			assertEquals(0, ws.animationGraph().activeAdditiveCount(),
				"Exiting ADS/wall/mount must expire all held & one-shot additives with zero leak");
		}
		// Compare cleared hipfire pose directly against a clean baseline graph to prove zero stuck bias!
		WeaponAnimationGraph cleanBaseline = new WeaponAnimationGraph();
		ws.animationGraph().reset();
		ws.updateWallObstruction(0.60f, WeaponProceduralPhysics.ObstructionPose.RETRACTED);
		ws.stepVisualTimers(0.05f, 1.0f, 1.0f, 0.0f, false, false);
		for (int i = 0; i < 6; i++) {
			ws.animationGraph().stepAndEvaluate(akAnims, 0.05f, 0.0f);
			cleanBaseline.stepAndEvaluate(akAnims, 0.05f, 0.0f);
		}
		// While obstructed, wall_retract must visibly pull weapon_body back (+dz)
		var retractedPose = ws.animationGraph().stepAndEvaluate(akAnims, 0.05f, 0.0f);
		var baselineDuring = cleanBaseline.stepAndEvaluate(akAnims, 0.05f, 0.0f);
		assertTrue(
			retractedPose.boneMotions().get("weapon_body").dz() > baselineDuring.boneMotions().get("weapon_body").dz() + 1.0f,
			"wall_retract must retract weapon_body while near wall"
		);
		// Walk away from wall -> additive fades out and returns strictly to clean baseline!
		ws.updateWallObstruction(0.0f, WeaponProceduralPhysics.ObstructionPose.CLEAR);
		ws.stepVisualTimers(0.05f, 1.0f, 1.0f, 0.0f, false, false);
		WeaponAnimationGraph.EvaluatedPose clearedPose = null;
		WeaponAnimationGraph.EvaluatedPose baselineAfter = null;
		for (int i = 0; i < 6; i++) {
			clearedPose = ws.animationGraph().stepAndEvaluate(akAnims, 0.05f, 0.0f);
			baselineAfter = cleanBaseline.stepAndEvaluate(akAnims, 0.05f, 0.0f);
		}
		assertEquals(0, ws.animationGraph().activeAdditiveCount());
		assertEquals(baselineAfter.boneMotions().get("weapon_body").dz(), clearedPose.boneMotions().get("weapon_body").dz(), 1e-4f);
		assertEquals(baselineAfter.boneMotions().get("weapon_body").rotYRad(), clearedPose.boneMotions().get("weapon_body").rotYRad(), 1e-4f);
		assertEquals(baselineAfter.boneMotions().get("weapon_body").rotZRad(), clearedPose.boneMotions().get("weapon_body").rotZRad(), 1e-4f);
	}

	@Test
	void ak12HasSculptedChargingHandleClipFreeRightHandRackAndOffScreenMagSwap() throws Exception {
		Path repoRoot = Path.of("..").toAbsolutePath().normalize();
		GeoModel akGeo = GeoModelLoader.parse(
			Files.readString(repoRoot.resolve("assets/weapons/ak12_2023/ak12_2023.geo.json"))
		);
		GeoModel m4Geo = GeoModelLoader.parse(
			Files.readString(repoRoot.resolve("assets/weapons/m4a1_block2/m4a1_block2.geo.json"))
		);
		GeoAnimationSet akAnims = GeoAnimationSet.parse(
			Files.readString(repoRoot.resolve("assets/weapons/ak12_2023/ak12_2023.animation.json"))
		);
		GeoAnimationSet m4Anims = GeoAnimationSet.parse(
			Files.readString(repoRoot.resolve("assets/weapons/m4a1_block2/m4a1_block2.animation.json"))
		);

		// 1) AK-12 charging_handle must have real visible 3D geometry (2-cube sculpted handle = 12 quads)
		GeoModel.GeoBone akHandle = akGeo.findBone("charging_handle").orElseThrow();
		assertTrue(akHandle.quads().size() >= 12,
			"AK-12 charging_handle must be modeled with >= 12 quads, got " + akHandle.quads().size());

		float invU = 1.0f / 32.0f;
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);

		// 2) During AK-12 dry-reload bolt rack (p=0.72), right hand grips OUTSIDE the right receiver wall (x > +0.055 m)
		//    while left hand has already returned to handguard (NEVER crossing receiver!).
		WeaponAnimationGraph akG = new WeaponAnimationGraph();
		akG.triggerActionWithTargetDuration("reload_empty", 0.02f, 2.60f);
		WeaponAnimationGraph.EvaluatedPose akRackPose = null;
		for (int i = 0; i < 37; i++) {
			akRackPose = akG.stepAndEvaluate(akAnims, 0.05f, 0.0f);
		}
		var akRackBones = WeaponWorldRenderer.resolveRawGeoBones(akGeo, akRackPose.boneMotions());
		var akTargets = WeaponWorldRenderer.computeFirstPersonArmTargets(
			akGeo, akRackBones, mirrorScale, invU, null, false, false,
			0.0f, 0.0f, true, WeaponClientState.WeaponActionAnim.RELOAD_DRY,
			akG.lastActionProgress01(), akRackPose, akRackPose.boneMotions(), null
		);
		var receiverAtHandleZM = WeaponWorldRenderer.resolveBoneOffsetLocalMeters(
			akGeo, akRackBones, mirrorScale, "weapon_body", 0.0f, 1.98f, -3.20f, 0.0f, 0.0f, 0.0f
		);
		var handLeftIkM = WeaponWorldRenderer.resolveBoneOffsetLocalMeters(
			akGeo, akRackBones, mirrorScale, "hand_left_ik", 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f
		);
		assertTrue(akTargets.rightFistM().x > receiverAtHandleZM.x + 0.038f
			&& akTargets.rightFistM().distance(receiverAtHandleZM) > 0.055f,
			"AK-12 right hand must grip outer steel charging_handle outside receiver, rightX=" + akTargets.rightFistM().x + " recvX=" + receiverAtHandleZM.x);
		assertTrue(akTargets.leftFistM().distance(handLeftIkM) < 0.030f,
			"AK-12 left hand must return to handguard during right-hand bolt rack, dist=" + akTargets.leftFistM().distance(handLeftIkM));

		// 3) Both M4A1 & AK-12 tactical reloads plunge left fist completely below 1P camera bottom edge during pouch swap
		WeaponAnimationGraph m4G = new WeaponAnimationGraph();
		m4G.triggerActionWithTargetDuration("reload_tactical", 0.02f, 2.05f);
		WeaponAnimationGraph.EvaluatedPose m4DropPose = null;
		for (int i = 0; i < 12; i++) {
			m4DropPose = m4G.stepAndEvaluate(m4Anims, 0.05f, 0.0f);
		}
		var m4DropBones = WeaponWorldRenderer.resolveRawGeoBones(m4Geo, m4DropPose.boneMotions());
		var m4DropTargets = WeaponWorldRenderer.computeFirstPersonArmTargets(
			m4Geo, m4DropBones, mirrorScale, invU, null, false, true,
			0.0f, 0.0f, true, WeaponClientState.WeaponActionAnim.RELOAD_TACTICAL,
			m4G.lastActionProgress01(), m4DropPose, m4DropPose.boneMotions(), null
		);
		assertTrue(m4DropTargets.leftFistM().y < -0.40f,
			"M4A1 left hand must exit bottom of 1P screen during mag swap, got y=" + m4DropTargets.leftFistM().y);
	}

	@Test
	void fourNewWeaponsShipCompleteClipsSingleMagSwapAndAwmBoltCycleIk() throws Exception {
		Path repoRoot = Path.of("..").toAbsolutePath().normalize();
		float invU = 1.0f / 32.0f;
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);

		for (String weapon : List.of("awm_338", "svds", "glock17", "deagle_50")) {
			Path animPath = repoRoot.resolve("assets/weapons").resolve(weapon).resolve(weapon + ".animation.json");
			assertTrue(Files.exists(animPath), "missing animation file: " + animPath);
			GeoAnimationSet set = GeoAnimationSet.parse(Files.readString(animPath));
			for (String clipName : REQUIRED_BASE_CLIPS) {
				assertTrue(set.findClip(clipName).isPresent(), weapon + " missing base clip: " + clipName);
			}
			for (String clipName : REQUIRED_ACTION_CLIPS) {
				assertTrue(set.findClip(clipName).isPresent(), weapon + " missing action clip: " + clipName);
			}
			for (String clipName : REQUIRED_ADDITIVE_CLIPS) {
				assertTrue(set.findClip(clipName).isPresent(), weapon + " missing additive clip: " + clipName);
			}
			for (String reloadClip : List.of("reload_tactical", "reload_empty")) {
				AnimationClip clip = set.findClip(reloadClip).orElseThrow();
				assertFalse(clip.soundEffects().isEmpty(), weapon + "." + reloadClip + " missing sound_effects");
				// Verify single-mag invariant: slot_mag and slot_mag_extra are NEVER simultaneously visible!
				for (int step = 0; step <= 60; step++) {
					float t = (step / 60.0f) * clip.lengthSec();
					BoneMotion sm = clip.sampleBone("slot_mag", t);
					BoneMotion sme = clip.sampleBone("slot_mag_extra", t);
					boolean primaryVis = sm == null || sm.scaleX() > 0.05f;
					boolean extraVis = sme != null && sme.scaleX() > 0.05f;
					assertFalse(primaryVis && extraVis,
						weapon + "." + reloadClip + " showed dual mags simultaneously at t=" + t);
				}
			}
		}

		// Verify AWM bolt_cycle drives right hand cleanly onto the outer right-side bolt knob!
		Path awmDir = repoRoot.resolve("assets/weapons/awm_338");
		GeoModel awmGeo = GeoModelLoader.parse(Files.readString(awmDir.resolve("awm_338.geo.json")));
		GeoAnimationSet awmAnims = GeoAnimationSet.parse(Files.readString(awmDir.resolve("awm_338.animation.json")));
		assertTrue(awmAnims.findClip("bolt_cycle").isPresent(), "awm_338 must include bolt_cycle clip");
		WeaponAnimationGraph awmG = new WeaponAnimationGraph();
		awmG.triggerAction("bolt_cycle", 0.02f, 1.0f);
		WeaponAnimationGraph.EvaluatedPose midPose = null;
		for (int i = 0; i < 10; i++) {
			midPose = awmG.stepAndEvaluate(awmAnims, 0.05f, 0.0f);
		}
		assertNotNull(midPose);
		BoneMotion chMid = midPose.boneMotions().get("charging_handle");
		assertNotNull(chMid, "AWM bolt_cycle must animate charging_handle");
		assertTrue(chMid.rotZRad() < -0.5f,
			"AWM bolt handle must lift UPWARD (-Z rotation), got rotZRad=" + chMid.rotZRad());
		var awmBones = WeaponWorldRenderer.resolveRawGeoBones(awmGeo, midPose.boneMotions());
		var awmTargets = WeaponWorldRenderer.computeFirstPersonArmTargets(
			"awm_338", awmGeo, awmBones, mirrorScale, invU, null, false, false,
			0.0f, 0.0f, true, WeaponClientState.WeaponActionAnim.BOLT_CYCLE,
			awmG.lastActionProgress01(), midPose, midPose.boneMotions(), null
		);
		assertTrue(awmTargets.rightFistM().x > 0.025f && awmTargets.rightFistM().y > 0.07f,
			"AWM bolt_cycle right hand must track lifted bolt knob above receiver, got " + awmTargets.rightFistM());

		// Verify 6-caliber ammo-box & magazine lookups cover all 4 new calibers (BackpackScreen & 3P mag packing)
		assertEquals(WeaponAssetRegistry.AMMO_ID_338_FMJ, WeaponAssetRegistry.defaultAmmoIdForAmmoBox(WeaponAssetRegistry.ID_AMMO_BOX_338));
		assertEquals(WeaponAssetRegistry.AMMO_ID_762X54_LPS, WeaponAssetRegistry.defaultAmmoIdForAmmoBox(WeaponAssetRegistry.ID_AMMO_BOX_762X54));
		assertEquals(WeaponAssetRegistry.AMMO_ID_9X19_PST, WeaponAssetRegistry.defaultAmmoIdForAmmoBox(WeaponAssetRegistry.ID_AMMO_BOX_9X19));
		assertEquals(WeaponAssetRegistry.AMMO_ID_50AE_JHP, WeaponAssetRegistry.defaultAmmoIdForAmmoBox(WeaponAssetRegistry.ID_AMMO_BOX_50AE));
		assertEquals(WeaponAssetRegistry.ID_AMMO_BOX_338, WeaponAssetRegistry.ammoBoxIdForWeaponOrMag("mag_awm_5"));
		assertEquals("mag_deagle_7", WeaponAssetRegistry.defaultMagIdForAmmoBox(WeaponAssetRegistry.ID_AMMO_BOX_50AE));
	}

	@Test
	void sprintClipsTiltCrossChestLeftInMirroredViewAndBodyShouldersStayStable() throws Exception {
		Path repoRoot = Path.of("..").toAbsolutePath().normalize();
		for (String weapon : List.of("ak12_2023", "m4a1_block2", "awm_338", "svds", "glock17", "deagle_50")) {
			GeoAnimationSet anims = GeoAnimationSet.parse(
				Files.readString(repoRoot.resolve("assets/weapons/" + weapon + "/" + weapon + ".animation.json"))
			);
			WeaponAnimationGraph g = new WeaponAnimationGraph();
			WeaponWorldRenderer.applyBaseLocomotionWithTransitions(g, "run_loop");
			WeaponAnimationGraph.EvaluatedPose pose = null;
			for (int i = 0; i < 8; i++) {
				pose = g.stepAndEvaluate(anims, 0.05f, 0.0f);
			}
			assertNotNull(pose);
			BoneMotion wb = pose.boneMotions().get("weapon_body");
			assertNotNull(wb, weapon + " run_loop must drive weapon_body");
			assertTrue(wb.rotYRad() < -0.15f,
				weapon + " run_loop must tilt muzzle LEFT (negative raw rotYRad before X-mirror), got " + wb.rotYRad());
			assertTrue(wb.rotZRad() < -0.10f,
				weapon + " run_loop must roll top rail LEFT (negative raw rotZRad before X-mirror), got " + wb.rotZRad());
		}

		// Verify Pass A body-shoulder anchoring welds onto real torso edges when looking down & blends out cleanly in 8x ADS
		Vector3f defR = new Vector3f(0.28f, -0.34f, -0.06f);
		Vector3f defL = new Vector3f(-0.26f, -0.35f, -0.18f);
		Vector3f lookDownR = new Vector3f(0.37f, -0.31f, -0.22f);
		Vector3f lookDownL = new Vector3f(-0.37f, -0.25f, -0.23f);
		Vector3f outR = new Vector3f();
		Vector3f outL = new Vector3f();
		WeaponWorldRenderer.resolveFirstPersonBodyAnchoredShoulders(
			defR, defL, lookDownR, lookDownL, 90.0f, 0.0f, 0.0f, 0.0f, true, outR, outL
		);
		float expectedInvFov = WeaponWorldRenderer.computeHandInvFovRatioFromBaseFov(90.0f);
		assertEquals(lookDownL.x * expectedInvFov, outL.x, 1e-4f, "Look-down left shoulder must match Pass A torso pixel X");
		assertEquals(lookDownL.z, outL.z, 1e-4f, "Look-down left shoulder must keep real Z on visible torso side");
		assertEquals(lookDownR.x * expectedInvFov, outR.x, 1e-4f, "Look-down right shoulder must match Pass A torso pixel X");

		// In full ADS, shoulders must blend back cleanly to compact ADS defaults (never exploding on 8x FOV zoom)
		WeaponWorldRenderer.resolveFirstPersonBodyAnchoredShoulders(
			defR, defL, lookDownR, lookDownL, 90.0f, 1.0f, 0.0f, 0.0f, true, outR, outL
		);
		assertEquals(defR.x, outR.x, 1e-4f);
		assertEquals(defL.x, outL.x, 1e-4f);
	}
}
