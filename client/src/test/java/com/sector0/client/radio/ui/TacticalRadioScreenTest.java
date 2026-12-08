package com.sector0.client.radio.ui;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.protocol.Sector0Limits;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.RadioDeviceControl;
import com.sector0.client.protocol.Sector0Messages.RadioStateSync;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentAssetRegistry.EquipmentAssets;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.radio.ui.TacticalRadioPipRenderer.PoseState;
import com.sector0.client.radio.ui.TacticalRadioPipRenderer.ProjectedBoneHit;
import com.sector0.client.radio.ui.TacticalRadioScreen.LiftPose;
import com.sector0.client.state.ClientWorldState;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.client.input.MouseButtonInfo;
import net.minecraft.client.resources.model.cuboid.CuboidModel;
import net.minecraft.client.resources.model.cuboid.CuboidModelElement;
import net.minecraft.client.resources.model.cuboid.UnbakedCuboidGeometry;
import org.junit.jupiter.api.Test;

class TacticalRadioScreenTest {
	@Test
	void liftAnimationInterpolatesFromHandPoseToCenterAndBackSmoothly() {
		float handX16x9 = TacticalRadioScreen.computeHandOffsetX(640, 360, false);
		float handX21x9 = TacticalRadioScreen.computeHandOffsetX(3440, 1440, false);
		assertEquals(0.1963f, handX16x9, 1e-3f);
		assertEquals(0.1461f, handX21x9, 1e-3f);
		assertEquals(-handX21x9, TacticalRadioScreen.computeHandOffsetX(3440, 1440, true), 1e-5f);

		LiftPose start = TacticalRadioScreen.computeLiftPose(0.0f, false);
		assertEquals(handX16x9, start.offsetXNorm(), 1e-4f);
		assertEquals(0.332f, start.offsetYNorm(), 1e-4f);
		assertEquals(0.561f, start.modelScale(), 1e-4f);
		assertEquals(-18.0f, start.yawDeg(), 1e-3f);
		assertEquals(-10.0f, start.pitchDeg(), 1e-3f);
		assertEquals(0.0f, start.bgDimAlpha(), 1e-4f);

		LiftPose mid = TacticalRadioScreen.computeLiftPose(0.5f, false);
		assertTrue(mid.offsetXNorm() > 0.0f && mid.offsetXNorm() < handX16x9);
		assertTrue(mid.offsetYNorm() > TacticalRadioScreen.CENTER_OFFSET_Y && mid.offsetYNorm() < 0.332f);
		assertTrue(mid.modelScale() > 0.561f && mid.modelScale() < 1.0f);
		assertTrue(mid.yawDeg() > -18.0f && mid.yawDeg() < -6.0f);
		assertTrue(mid.pitchDeg() > -10.0f && mid.pitchDeg() < 3.0f);
		assertTrue(mid.bgDimAlpha() > 0.0f && mid.bgDimAlpha() < 0.56f);

		LiftPose end = TacticalRadioScreen.computeLiftPose(1.0f, false);
		assertEquals(0.0f, end.offsetXNorm(), 1e-4f);
		assertEquals(TacticalRadioScreen.CENTER_OFFSET_Y, end.offsetYNorm(), 1e-4f);
		assertEquals(1.0f, end.modelScale(), 1e-4f);
		assertEquals(-6.0f, end.yawDeg(), 1e-3f);
		assertEquals(3.0f, end.pitchDeg(), 1e-3f);
		assertEquals(0.56f, end.bgDimAlpha(), 1e-4f);

		LiftPose closeMid = TacticalRadioScreen.computeLiftPose(0.5f, true);
		assertEquals(0.25f * 0.56f, closeMid.bgDimAlpha(), 1e-4f);
		assertTrue(closeMid.modelScale() > 0.561f && closeMid.modelScale() < 1.0f);
		assertTrue(closeMid.offsetXNorm() > 0.0f && closeMid.offsetXNorm() < handX16x9);

		LiftPose closeEnd = TacticalRadioScreen.computeLiftPose(0.0f, true);
		assertEquals(handX16x9, closeEnd.offsetXNorm(), 1e-4f);
		assertEquals(0.332f, closeEnd.offsetYNorm(), 1e-4f);
		assertEquals(0.561f, closeEnd.modelScale(), 1e-4f);
		assertEquals(0.0f, closeEnd.bgDimAlpha(), 1e-4f);
	}

	@Test
	void projectedBoneHitTestingResolvesAllEightControlsWithDepthZPriority() {
		EquipmentAssets assets = new EquipmentAssetRegistry().get(EquipmentAssetRegistry.ID_TACTICAL_RADIO);
		PoseState centerPose = new PoseState(
			-6.0f, 3.0f, 0.0f,
			0.0f, 0.0f, 0.0f,
			0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f,
			0xFF282D30, false, null
		);

		int vw = 640;
		int vh = 360;
		List<ProjectedBoneHit> hits = TacticalRadioPipRenderer.projectBoneHitboxes(
			assets.geo(), centerPose, 0, 0, vw, vh
		);
		assertEquals(8, hits.size(), "must project all 8 interactive controls");

		for (int i = 1; i < hits.size(); i++) {
			assertTrue(
				hits.get(i - 1).depthZ() >= hits.get(i).depthZ(),
				"hitboxes must be ordered front-to-back by depthZ"
			);
		}

		for (String expected : TacticalRadioPipRenderer.INTERACTIVE_BONES) {
			ProjectedBoneHit box = hits.stream()
				.filter(h -> h.boneName().equals(expected))
				.findFirst()
				.orElse(null);
			assertNotNull(box, "missing projected hitbox for " + expected);
			assertTrue(box.maxX() > box.minX() && box.maxY() > box.minY(), expected + " hitbox must be non-empty");
			assertTrue(box.minX() >= 0.0f && box.maxX() <= vw, expected + " X out of viewport");
			assertTrue(box.minY() >= 0.0f && box.maxY() <= vh, expected + " Y out of viewport");

			String resolved = TacticalRadioPipRenderer.hitTestBone(
				assets.geo(), centerPose, 0.0f, TacticalRadioScreen.CENTER_OFFSET_Y, 1.0f, 0, 0, vw, vh, box.centerX(), box.centerY()
			);
			assertEquals(expected, resolved, "clicking projected center of " + expected + " must resolve to itself");
		}

		// Body-anchored inspect sizing on 3440x1440 ultrawide: radio chassis spans ~58% of viewport height (excluding whip).
		float ultrawidePipScale = TacticalRadioPipRenderer.computePipScale(assets.geo(), 1440);
		float expectedBodyHeightPx = (5.97f / EquipmentAssetRegistry.EQUIPMENT_UNITS_PER_METER) * ultrawidePipScale;
		assertTrue(
			expectedBodyHeightPx >= 1440.0f * 0.55f && expectedBodyHeightPx <= 1440.0f * 0.61f,
			"radio chassis height on 1440p must be ~58% of screen height, got " + expectedBodyHeightPx
		);

		// Depth Z priority: at yaw +85 deg btn_power_side sits in front of body/btn_ptt_side;
		// at yaw -85 deg btn_ptt_side sits in front of body/btn_power_side!
		PoseState powerFront = new PoseState(
			85.0f, 3.0f, 0.0f, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF282D30, false, null
		);
		List<ProjectedBoneHit> powerFrontHits = TacticalRadioPipRenderer.projectBoneHitboxes(
			assets.geo(), powerFront, 0, 0, vw, vh
		);
		ProjectedBoneHit pwrAt85 = findHit(powerFrontHits, TacticalRadioPipRenderer.BONE_BTN_POWER_SIDE);
		ProjectedBoneHit pttAt85 = findHit(powerFrontHits, TacticalRadioPipRenderer.BONE_BTN_PTT_SIDE);
		assertTrue(pwrAt85.depthZ() > pttAt85.depthZ(), "btn_power_side must be in front at +85 deg yaw");
		assertEquals(
			TacticalRadioPipRenderer.BONE_BTN_POWER_SIDE,
			TacticalRadioPipRenderer.hitTestBone(
				assets.geo(), powerFront, 0.0f, TacticalRadioScreen.CENTER_OFFSET_Y, 1.0f, 0, 0, vw, vh, pwrAt85.centerX(), pwrAt85.centerY()
			)
		);

		PoseState pttFront = new PoseState(
			-85.0f, 3.0f, 0.0f, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF282D30, false, null
		);
		List<ProjectedBoneHit> pttFrontHits = TacticalRadioPipRenderer.projectBoneHitboxes(
			assets.geo(), pttFront, 0, 0, vw, vh
		);
		ProjectedBoneHit pwrAtNeg85 = findHit(pttFrontHits, TacticalRadioPipRenderer.BONE_BTN_POWER_SIDE);
		ProjectedBoneHit pttAtNeg85 = findHit(pttFrontHits, TacticalRadioPipRenderer.BONE_BTN_PTT_SIDE);
		assertTrue(pttAtNeg85.depthZ() > pwrAtNeg85.depthZ(), "btn_ptt_side must be in front at -85 deg yaw");
		assertEquals(
			TacticalRadioPipRenderer.BONE_BTN_PTT_SIDE,
			TacticalRadioPipRenderer.hitTestBone(
				assets.geo(), pttFront, 0.0f, TacticalRadioScreen.CENTER_OFFSET_Y, 1.0f, 0, 0, vw, vh, pttAtNeg85.centerX(), pttAtNeg85.centerY()
			)
		);

		// screen_glass quad projection alignment: TL, TR, BR, BL strictly ordered inside viewport.
		float[] quad = TacticalRadioPipRenderer.projectScreenGlassQuad(assets.geo(), centerPose, 0, 0, vw, vh);
		assertEquals(8, quad.length);
		float tlX = quad[0], tlY = quad[1];
		float trX = quad[2], trY = quad[3];
		float brX = quad[4], brY = quad[5];
		float blX = quad[6], blY = quad[7];
		assertTrue(trX > tlX && brX > blX, "screen_glass top/bottom horizontal ordering");
		assertTrue(blY > tlY && brY > trY, "screen_glass vertical ordering");
		assertTrue((trX - tlX) > (blY - tlY), "screen_glass width must exceed height (1.64 x 0.80 u)");
	}

	@Test
	void clickingSidePowerAndDraggingFreqKnobUpdatesStateAndBoneTransforms() {
		EquipmentAssets assets = new EquipmentAssetRegistry().get(EquipmentAssetRegistry.ID_TACTICAL_RADIO);
		RadioClientState radioState = new RadioClientState();
		radioState.onServerMessage(new RadioStateSync(
			true, false, 88_000, 0.75f, true, false, false, List.of(), List.of()
		));
		ClientWorldState worldState = new ClientWorldState();
		worldState.setLocalPlayerEntityId(7);
		List<ClientMessage> sentPackets = new ArrayList<>();
		List<Boolean> pttTransitions = new ArrayList<>();
		boolean[] incapacitated = {false};

		TacticalRadioScreen screen = new TacticalRadioScreen(
			radioState,
			worldState,
			assets,
			sentPackets::add,
			pttTransitions::add,
			() -> incapacitated[0]
		);
		screen.resize(640, 360);
		for (int i = 0; i < 25; i++) {
			screen.stepAnimation(0.02f, 320.0, 180.0);
		}

		// Verify inward press directions against Bedrock geometry / animation signs.
		PoseState restPose = screen.currentPoseState();
		assertFalse(restPose.powerOn());
		assertEquals(0.0f, restPose.powerPress01(), 1e-4f);
		Map<String, BoneMotion> pressedMotions = TacticalRadioPipRenderer.buildBoneMotions(new PoseState(
			-6.0f, 3.0f, 0.0f, 1.25f, -0.5f, 2.0f,
			1.0f, 1.0f, 1.0f, 1.0f, 1.0f, 1.0f,
			0xFF2EC858, true, null
		));
		assertEquals(0.12f, pressedMotions.get(TacticalRadioPipRenderer.BONE_BTN_POWER_SIDE).dx(), 1e-4f);
		assertEquals(-0.12f, pressedMotions.get(TacticalRadioPipRenderer.BONE_BTN_PTT_SIDE).dx(), 1e-4f);
		assertEquals(0.07f, pressedMotions.get(TacticalRadioPipRenderer.BONE_BTN_STEP_MINUS).dz(), 1e-4f);
		assertEquals(0.07f, pressedMotions.get(TacticalRadioPipRenderer.BONE_BTN_SCAN).dz(), 1e-4f);

		// While power == OFF, Left Alt and clicking PTT must NOT engage PTT.
		screen.keyPressed(new KeyEvent(InputConstants.KEY_LALT, 0, 0, false));
		assertTrue(pttTransitions.isEmpty() || !pttTransitions.getLast(), "PTT must stay off while radio power is off");
		screen.keyReleased(new KeyEvent(InputConstants.KEY_LALT, 0, 0, false));

		// Click side power button -> turns radio ON, latches button inward, lights led_status, sends RadioDeviceControl.
		ProjectedBoneHit powerBox = findProjected(screen, assets, TacticalRadioPipRenderer.BONE_BTN_POWER_SIDE);
		assertTrue(screen.mouseClicked(leftClick(powerBox.centerX(), powerBox.centerY()), false));
		screen.mouseReleased(leftClick(powerBox.centerX(), powerBox.centerY()));
		for (int i = 0; i < 10; i++) {
			screen.stepAnimation(0.02f, powerBox.centerX(), powerBox.centerY());
		}

		PoseState poweredPose = screen.currentPoseState();
		assertTrue(poweredPose.powerOn());
		assertTrue(poweredPose.powerPress01() > 0.9f);
		assertTrue(radioState.handheldPower());
		assertEquals(0xFF2EC858, poweredPose.ledArgb());
		RadioDeviceControl pwrMsg = lastControl(sentPackets);
		assertNotNull(pwrMsg);
		assertTrue(pwrMsg.powerOn());
		assertEquals(RadioClientState.DEVICE_HANDHELD, pwrMsg.target());

		// Now Left Alt engages PTT while powered and alive!
		screen.keyPressed(new KeyEvent(InputConstants.KEY_LALT, 0, 0, false));
		assertFalse(pttTransitions.isEmpty());
		assertTrue(pttTransitions.getLast(), "Left Alt must engage PTT once powered on");
		screen.keyReleased(new KeyEvent(InputConstants.KEY_LALT, 0, 0, false));
		assertFalse(pttTransitions.getLast(), "releasing Left Alt must release PTT");

		// Holding btn_ptt_side also engages PTT, and incapacitation blocks it immediately.
		ProjectedBoneHit pttBox = findProjected(screen, assets, TacticalRadioPipRenderer.BONE_BTN_PTT_SIDE);
		assertTrue(screen.mouseClicked(leftClick(pttBox.centerX(), pttBox.centerY()), false));
		screen.stepAnimation(0.04f, pttBox.centerX(), pttBox.centerY());
		screen.stepAnimation(0.04f, pttBox.centerX(), pttBox.centerY());
		assertTrue(pttTransitions.getLast());
		assertTrue(screen.currentPoseState().pttPress01() > 0.8f);
		assertEquals(0xFFFF342A, screen.currentPoseState().ledArgb());
		screen.mouseReleased(leftClick(pttBox.centerX(), pttBox.centerY()));
		assertFalse(pttTransitions.getLast());

		incapacitated[0] = true;
		worldState.apply(new MedicalState(7, LifeStateKind.DOWNED, 25.0f, 0.0f, 0.0f, List.of()), 1_000L, 1_000_000L);
		screen.keyPressed(new KeyEvent(InputConstants.KEY_LALT, 0, 0, false));
		assertFalse(pttTransitions.getLast(), "incapacitated player must never transmit PTT");
		screen.keyReleased(new KeyEvent(InputConstants.KEY_LALT, 0, 0, false));
		incapacitated[0] = false;

		// Drag knob_freq upward -> frequency increases, knob rotates, RadioDeviceControl sent!
		ProjectedBoneHit freqBox = findProjected(screen, assets, TacticalRadioPipRenderer.BONE_KNOB_FREQ);
		float angleBefore = screen.currentPoseState().knobFreqRad();
		assertTrue(screen.mouseClicked(leftClick(freqBox.centerX(), freqBox.centerY()), false));
		assertTrue(screen.mouseDragged(leftClick(freqBox.centerX(), freqBox.centerY() - 28.0), 0.0, -28.0));
		screen.mouseReleased(leftClick(freqBox.centerX(), freqBox.centerY() - 28.0));
		for (int i = 0; i < 12; i++) {
			screen.stepAnimation(0.02f, freqBox.centerX(), freqBox.centerY());
		}
		assertTrue(radioState.handheldFreqKhz() > 88_000, "upward drag on knob_freq must step frequency up");
		assertNotEquals(angleBefore, screen.currentPoseState().knobFreqRad(), 1e-3f);
		assertEquals(radioState.handheldFreqKhz(), lastControl(sentPackets).freqKhz());

		// Step minus / step plus / scan / squelch / knob_vol wheel all actuate controls & bones.
		int freqAfterDrag = radioState.handheldFreqKhz();
		ProjectedBoneHit minusBox = findProjected(screen, assets, TacticalRadioPipRenderer.BONE_BTN_STEP_MINUS);
		assertTrue(screen.mouseClicked(leftClick(minusBox.centerX(), minusBox.centerY()), false));
		screen.stepAnimation(0.05f, minusBox.centerX(), minusBox.centerY());
		assertTrue(screen.currentPoseState().minusPress01() > 0.4f);
		assertEquals(freqAfterDrag - 100, radioState.handheldFreqKhz());
		screen.mouseReleased(leftClick(minusBox.centerX(), minusBox.centerY()));

		ProjectedBoneHit scanBox = findProjected(screen, assets, TacticalRadioPipRenderer.BONE_BTN_SCAN);
		assertTrue(screen.mouseClicked(leftClick(scanBox.centerX(), scanBox.centerY()), false));
		screen.mouseReleased(leftClick(scanBox.centerX(), scanBox.centerY()));
		assertTrue(lastControl(sentPackets).scanRequest());

		ProjectedBoneHit sqlBox = findProjected(screen, assets, TacticalRadioPipRenderer.BONE_BTN_SQUELCH);
		assertTrue(screen.mouseClicked(leftClick(sqlBox.centerX(), sqlBox.centerY()), false));
		screen.mouseReleased(leftClick(sqlBox.centerX(), sqlBox.centerY()));
		assertFalse(radioState.handheldSquelch());
		assertFalse(lastControl(sentPackets).squelchOn());

		ProjectedBoneHit volBox = findProjected(screen, assets, TacticalRadioPipRenderer.BONE_KNOB_VOL);
		float volBefore = radioState.handheldVol();
		assertTrue(screen.mouseScrolled(volBox.centerX(), volBox.centerY(), 0.0, -1.0));
		assertTrue(radioState.handheldVol() < volBefore);
		assertTrue(radioState.handheldVol() >= 0.0f && Sector0Limits.RADIO_FREQ_MAX_KHZ >= radioState.handheldFreqKhz());

		// While radio is powered ON and btn_power_side is latched inward, it must stay outside the casing and toggle back OFF cleanly.
		ProjectedBoneHit latchedPowerBox = findProjected(screen, assets, TacticalRadioPipRenderer.BONE_BTN_POWER_SIDE);
		assertTrue(screen.mouseClicked(leftClick(latchedPowerBox.centerX(), latchedPowerBox.centerY()), false));
		screen.mouseReleased(leftClick(latchedPowerBox.centerX(), latchedPowerBox.centerY()));
		assertFalse(radioState.handheldPower(), "latched btn_power_side must remain exposed and toggle power back OFF");
	}

	@Test
	void orbitRotationZoomResetAndShortRmbCloseWorkInInspectMode() {
		EquipmentAssets assets = new EquipmentAssetRegistry().get(EquipmentAssetRegistry.ID_TACTICAL_RADIO);
		RadioClientState radioState = new RadioClientState();
		radioState.onServerMessage(new RadioStateSync(
			true, false, 88_000, 0.75f, true, false, false, List.of(), List.of()
		));
		ClientWorldState worldState = new ClientWorldState();
		List<ClientMessage> sentPackets = new ArrayList<>();

		TacticalRadioScreen screen = new TacticalRadioScreen(
			radioState,
			worldState,
			assets,
			sentPackets::add,
			ptt -> {},
			() -> false
		);
		screen.resize(640, 360);
		for (int i = 0; i < 25; i++) {
			screen.stepAnimation(0.02f, 320.0, 180.0);
		}

		// LMB drag on background/chassis rotates freely past 180 deg (full 360 orbit) and tilts pitch.
		float startYaw = screen.currentPoseState().yawDeg();
		assertTrue(screen.mouseClicked(leftClick(40.0, 180.0), false));
		assertTrue(screen.mouseDragged(leftClick(440.0, 220.0), 400.0, 40.0));
		screen.mouseReleased(leftClick(440.0, 220.0));
		for (int i = 0; i < 25; i++) {
			screen.stepAnimation(0.02f, 320.0, 180.0);
		}
		assertTrue(screen.currentPoseState().yawDeg() > startYaw + 190.0f, "LMB drag must rotate continuously past 180 deg");
		assertTrue(screen.currentPoseState().pitchDeg() > 14.0f, "vertical drag must tilt pitch");
		assertFalse(screen.isClosing());

		// Pressing R resets rotation and zoom cleanly back to default front view.
		assertTrue(screen.keyPressed(new KeyEvent(InputConstants.KEY_R, 0, 0, false)));
		for (int i = 0; i < 30; i++) {
			screen.stepAnimation(0.02f, 320.0, 180.0);
		}
		assertEquals(-6.0f, screen.currentPoseState().yawDeg(), 1.5f);

		// RMB drag rotates to +85 deg without closing, and btn_power_side remains clickable at the rotated angle!
		assertTrue(screen.mouseClicked(rightClick(320.0, 180.0), false));
		assertTrue(screen.mouseDragged(rightClick(480.0, 180.0), 160.0, 0.0));
		assertTrue(screen.mouseReleased(rightClick(480.0, 180.0)));
		assertFalse(screen.isClosing(), "dragging RMB must orbit instead of closing the inspect screen");
		for (int i = 0; i < 25; i++) {
			screen.stepAnimation(0.02f, 320.0, 180.0);
		}
		assertTrue(screen.currentPoseState().yawDeg() > 70.0f);
		ProjectedBoneHit sidePower = findProjected(screen, assets, TacticalRadioPipRenderer.BONE_BTN_POWER_SIDE);
		assertTrue(screen.mouseClicked(leftClick(sidePower.centerX(), sidePower.centerY()), false));
		screen.mouseReleased(leftClick(sidePower.centerX(), sidePower.centerY()));
		assertTrue(radioState.handheldPower(), "side power button must stay clickable after RMB orbit rotation");

		// Off-knob mouse wheel zooms smoothly and clamps within [MIN_ZOOM_SCALE, MAX_ZOOM_SCALE].
		for (int i = 0; i < 10; i++) {
			assertTrue(screen.mouseScrolled(30.0, 30.0, 0.0, 1.0));
		}
		for (int i = 0; i < 30; i++) {
			screen.stepAnimation(0.02f, 30.0, 30.0);
		}
		assertEquals(TacticalRadioScreen.MAX_ZOOM_SCALE, screen.currentZoomScale(), 0.03f);

		// Double-clicking empty space also resets rotation & zoom.
		assertTrue(screen.mouseClicked(leftClick(20.0, 20.0), true));
		screen.mouseReleased(leftClick(20.0, 20.0));
		for (int i = 0; i < 30; i++) {
			screen.stepAnimation(0.02f, 320.0, 180.0);
		}
		assertEquals(1.0f, screen.currentZoomScale(), 0.03f);
		assertEquals(-6.0f, screen.currentPoseState().yawDeg(), 1.5f);

		// Short RMB click without dragging closes the inspect screen smoothly.
		assertTrue(screen.mouseClicked(rightClick(100.0, 100.0), false));
		assertTrue(screen.mouseReleased(rightClick(101.0, 100.0)));
		assertTrue(screen.isClosing(), "short RMB tap without drag must close the inspect screen");
	}

	@Test
	void equipment3dItemModelsClientDefinitionsAndTexturesLoadCleanly() throws Exception {
		ClassLoader cl = TacticalRadioScreenTest.class.getClassLoader();
		assertItemModelLoads(cl, "tactical_radio", 128);
		assertItemModelLoads(cl, "ew_jammer_dome", 145);

		for (String lang : List.of("assets/sector0/lang/ru_ru.json", "assets/sector0/lang/en_us.json")) {
			try (InputStream is = cl.getResourceAsStream(lang)) {
				assertNotNull(is, "missing lang file: " + lang);
				var obj = JsonParser.parseReader(new InputStreamReader(is, StandardCharsets.UTF_8)).getAsJsonObject();
				assertTrue(obj.has("item.sector0.tactical_radio"), lang + " missing tactical_radio name");
				assertTrue(obj.has("item.sector0.ew_jammer_dome"), lang + " missing ew_jammer_dome name");
				assertTrue(obj.has("itemGroup.sector0.equipment"), lang + " missing equipment creative tab name");
			}
		}
	}

	private static void assertItemModelLoads(ClassLoader cl, String id, int expectedElements) throws Exception {
		String modelPath = "assets/sector0/models/item/" + id + ".json";
		try (InputStream is = cl.getResourceAsStream(modelPath)) {
			assertNotNull(is, "missing item model JSON: " + modelPath);
			CuboidModel model = CuboidModel.fromStream(new InputStreamReader(is, StandardCharsets.UTF_8));
			assertNotNull(model);
			assertTrue(model.geometry() instanceof UnbakedCuboidGeometry, modelPath + " must contain cuboid geometry");
			List<CuboidModelElement> elements = ((UnbakedCuboidGeometry) model.geometry()).elements();
			assertEquals(expectedElements, elements.size(), modelPath + " element count mismatch");
			for (CuboidModelElement el : elements) {
				assertTrue(el.from().x() >= -16.0f && el.to().x() <= 32.0f, modelPath + " X out of MC bounds");
				assertTrue(el.from().y() >= -16.0f && el.to().y() <= 32.0f, modelPath + " Y out of MC bounds");
				assertTrue(el.from().z() >= -16.0f && el.to().z() <= 32.0f, modelPath + " Z out of MC bounds");
			}
		}

		String itemDefPath = "assets/sector0/items/" + id + ".json";
		try (InputStream is = cl.getResourceAsStream(itemDefPath)) {
			assertNotNull(is, "missing client item definition: " + itemDefPath);
			JsonObject root = JsonParser.parseReader(new InputStreamReader(is, StandardCharsets.UTF_8)).getAsJsonObject();
			assertTrue(root.has("model") && root.get("model").isJsonObject(), itemDefPath + " missing model object");
			JsonObject modelObj = root.getAsJsonObject("model");
			assertEquals("minecraft:model", modelObj.get("type").getAsString(), itemDefPath + " model type mismatch");
			assertEquals("sector0:item/" + id, modelObj.get("model").getAsString(), itemDefPath + " model id mismatch");
		}

		String texPath = "assets/sector0/textures/item/" + id + ".png";
		try (InputStream is = cl.getResourceAsStream(texPath)) {
			assertNotNull(is, "missing packaged item texture: " + texPath);
			assertTrue(is.readAllBytes().length > 1024, texPath + " PNG appears empty");
		}
	}

	private static ProjectedBoneHit findProjected(
		TacticalRadioScreen screen,
		EquipmentAssets assets,
		String boneName
	) {
		List<ProjectedBoneHit> hits = TacticalRadioPipRenderer.projectBoneHitboxes(
			assets.geo(),
			screen.currentPoseState(),
			screen.currentLiftPose().offsetXNorm(),
			screen.currentLiftPose().offsetYNorm(),
			screen.effectiveModelScale(),
			0, 0, 640, 360
		);
		return findHit(hits, boneName);
	}

	private static ProjectedBoneHit findHit(List<ProjectedBoneHit> hits, String boneName) {
		return hits.stream()
			.filter(h -> h.boneName().equals(boneName))
			.findFirst()
			.orElseThrow(() -> new AssertionError("Missing projected bone: " + boneName));
	}

	private static MouseButtonEvent leftClick(double x, double y) {
		return new MouseButtonEvent(x, y, new MouseButtonInfo(1, 0));
	}

	private static MouseButtonEvent rightClick(double x, double y) {
		return new MouseButtonEvent(x, y, new MouseButtonInfo(3, 0));
	}

	private static RadioDeviceControl lastControl(List<ClientMessage> msgs) {
		for (int i = msgs.size() - 1; i >= 0; i--) {
			if (msgs.get(i) instanceof RadioDeviceControl c) {
				return c;
			}
		}
		return null;
	}
}
