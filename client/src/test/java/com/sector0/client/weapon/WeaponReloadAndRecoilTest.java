package com.sector0.client.weapon;

import static org.junit.jupiter.api.Assertions.*;

import com.sector0.client.medical.MedicalAssetRegistry.GeoAnimationSet;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import com.sector0.client.render.ArticulatedPlayerPose;
import com.sector0.client.render.ArticulatedPlayerPose.Pose11;
import com.sector0.client.render.ArticulatedPlayerPose.PoseInput;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;

final class WeaponReloadAndRecoilTest {

	@Test
	void singleMagInvariantHoldsAcrossEveryTimestampOfReloadClipsForBothRifles() throws IOException {
		Path weaponsRoot = Path.of("..", "assets", "weapons");
		for (String rifle : List.of("ak12_2023", "m4a1_block2")) {
			String json = Files.readString(weaponsRoot.resolve(rifle).resolve(rifle + ".animation.json"));
			GeoAnimationSet animSet = GeoAnimationSet.parse(json);
			for (String clipName : List.of("reload_tactical", "reload_empty")) {
				var clip = animSet.findClip(clipName).orElseThrow(() -> new AssertionError("Missing clip " + clipName));
				for (float t = 0.0f; t <= clip.lengthSec(); t += 0.02f) {
					Map<String, BoneMotion> bones = animSet.sampleAll(clipName, t);
					BoneMotion mag = bones.getOrDefault("slot_mag", BoneMotion.ZERO);
					BoneMotion extra = bones.getOrDefault("slot_mag_extra", BoneMotion.ZERO);
					boolean magVisible = mag.scaleX() > 0.05f;
					boolean extraVisible = extra.scaleX() > 0.05f;
					assertFalse(
						magVisible && extraVisible,
						rifle + " " + clipName + " shows BOTH slot_mag and slot_mag_extra simultaneously at t=" + t
							+ " (magScale=" + mag.scaleX() + ", extraScale=" + extra.scaleX() + ")"
					);
				}
			}
		}
	}

	@Test
	void sprintAlwaysUsesLowReadyNeverHighPortAnd3pArmsMoveInPhase() {
		WeaponClientState ws = new WeaponClientState();
		ws.syncHeldItemFromPlayer("ak12_2023", new String[] {"", "", "", "", "mag_ak12_30"}, 1, 30, 30, false, 1);
		ws.setSprintActive(true);
		ws.setTacSprinting(true);
		for (int i = 0; i < 12; i++) {
			ws.physics().stepMovementKinematics(0.05f, true, false, 0.0f, 5.8f, 0.0f, true);
		}
		assertEquals(
			"run_loop",
			WeaponWorldRenderer.selectBaseLocomotionClipForTest(ws, ws.physics()),
			"Sprint must ALWAYS select low-ready run_loop (never high-port tac_sprint_loop)"
		);

		// 3P sprint & tacSprint must stay low-ready and keep left/right arms moving coherently in phase (no bore seesaw!)
		float minSpanDelta = Float.POSITIVE_INFINITY;
		float maxSpanDelta = Float.NEGATIVE_INFINITY;
		for (float walkPos = 0.0f; walkPos < 10.0f; walkPos += 0.5f) {
			Pose11 p = ArticulatedPlayerPose.solve(new PoseInput(
				walkPos, 1.0f, 0.0f, 0.0f, 1.0f, true, true, false, false,
				true, true, false, false, false, false, false, false, false, 0,
				0, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f
			));
			assertTrue(p.leftArmUpper().rotXDeg() >= -60.0f,
				"3P sprint must stay low-ready (not upward high-port -84 deg), got lArmUX=" + p.leftArmUpper().rotXDeg());
			float diff = p.leftArmUpper().rotXDeg() - p.rightArmUpper().rotXDeg();
			minSpanDelta = Math.min(minSpanDelta, diff);
			maxSpanDelta = Math.max(maxSpanDelta, diff);
		}
		assertTrue(
			(maxSpanDelta - minSpanDelta) <= 4.0f,
			"3P sprint left/right arm pitch delta must stay coherent without seesawing boreDir, swing=" + (maxSpanDelta - minSpanDelta)
		);
	}

	@Test
	void proneFirearmTracksHeadPitchAndKickAndAirbornePoseIsDynamic() {
		Pose11 proneUp = ArticulatedPlayerPose.solve(new PoseInput(
			0.0f, 0.0f, 0.0f, -25.0f, 1.0f, true, true, false, false,
			false, false, false, true, false, false, false, false, false, 0,
			0, 0.0f, 0.0f, 0.0f, 0.0f, 1.0f, 0.0f, 0.0f, 0.0f
		));
		Pose11 proneDown = ArticulatedPlayerPose.solve(new PoseInput(
			0.0f, 0.0f, 0.0f, 20.0f, 1.0f, true, true, false, false,
			false, false, false, true, false, false, false, false, false, 0,
			0, 0.0f, 0.0f, 0.0f, 0.0f, 1.0f, 0.0f, 0.0f, 0.0f
		));
		Pose11 proneKick = ArticulatedPlayerPose.solve(new PoseInput(
			0.0f, 0.0f, 0.0f, 0.0f, 1.0f, true, true, false, false,
			false, false, false, true, false, false, false, false, false, 0,
			0, 0.0f, 0.0f, 0.0f, 0.0f, 1.0f, 0.0f, 0.0f, 1.0f
		));
		assertTrue(
			Math.abs(proneUp.leftArmUpper().rotXDeg() - proneDown.leftArmUpper().rotXDeg()) >= 12.0f,
			"3P prone rifle arms must track headPitch smoothly"
		);
		assertNotEquals(proneUp.rightArmLower().rotXDeg(), proneKick.rightArmLower().rotXDeg(),
			"3P prone rifle must react to fireKick");

		// Airborne pose must NOT be a frozen static statue across time!
		Pose11 airA = ArticulatedPlayerPose.solve(new PoseInput(
			0.0f, 0.2f, 0.0f, 0.0f, 0.10f, false, false, false, false,
			false, false, false, false, false, false, false, true, false, 0,
			0, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f
		));
		Pose11 airB = ArticulatedPlayerPose.solve(new PoseInput(
			0.0f, 0.2f, 0.0f, 0.0f, 0.45f, false, false, false, false,
			false, false, false, false, false, false, false, true, false, 0,
			0, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f
		));
		assertTrue(
			Math.abs(airA.rightLegUpper().rotXDeg() - airB.rightLegUpper().rotXDeg()) > 4.0f
				|| Math.abs(airA.rightLegLower().rotXDeg() - airB.rightLegLower().rotXDeg()) > 4.0f,
			"Airborne jump pose must animate dynamically (never a frozen statue)"
		);

		// Calm hipfire visual recoil pitch scale must match ADS control (<= 0.60 instead of 1.0 double-stack)
		assertTrue(WeaponWorldRenderer.computeVisualRecoilPitchScale(0.0f) <= 0.60f,
			"Hipfire visual recoil pitch scale must be damped to match ADS control");
	}
}
