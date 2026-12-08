package com.sector0.client.uav;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.map.ArtilleryMapScreen;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.FpvLinkTelemetry;
import com.sector0.client.protocol.Sector0Messages.MapBlip;
import com.sector0.client.protocol.Sector0Messages.TacticalMapSnapshot;
import com.sector0.client.protocol.Sector0Messages.UavDespawn;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.UavSpawn;
import com.sector0.client.protocol.Sector0Messages.UavStateEntry;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.render.Sector0ShaderBridge;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.UavClientEntity.UavSnapshotBracket;
import com.sector0.client.uav.UavCameraState.CameraPose;
import java.util.Optional;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import net.minecraft.resources.Identifier;
import org.joml.Matrix4f;
import org.junit.jupiter.api.Test;

class UavSignalAndHudTest {
	@Test
	void packs48ByteStd140UavSignalDataAndForcesFiberBypass() {
		assertEquals(3, UavSignalShaderBridge.UBO_VEC4_COUNT);
		assertEquals(48, UavSignalShaderBridge.UBO_SIZE_BYTES);
		assertEquals("UavSignalData", UavSignalShaderBridge.UNIFORM_BLOCK_NAME);
		// Anti-cheat isolation invariant: 57-vec4 Sector0ShaderData remains strictly untouched.
		assertEquals(57, Sector0ShaderBridge.UBO_VEC4_COUNT);
		assertEquals(57 * 16, Sector0ShaderBridge.UBO_SIZE_BYTES);

		// 1) Radio FPV with severe EW jamming keeps degraded linkQ and nonzero jammerInt.
		ByteBuffer radioBuf = ByteBuffer.allocate(UavSignalShaderBridge.UBO_SIZE_BYTES).order(ByteOrder.LITTLE_ENDIAN);
		UavSignalShaderBridge.packStd140(
			radioBuf,
			UavSignalShaderBridge.SIGNAL_ANALOG_FPV,
			0.18f,
			0.82f,
			0.0f,
			0.45f,
			0.0f,
			0.0f,
			0.24f,
			12.5f,
			0.30f,
			0.0f,
			0.0f
		);
		assertEquals(48, radioBuf.position(), "packStd140 must write exactly 48 bytes (3 vec4)");
		radioBuf.rewind();
		assertEquals(1.0f, radioBuf.getFloat(0), 1e-6f, "U0.x = signalMode (analogFpv=1)");
		assertEquals(0.18f, radioBuf.getFloat(4), 1e-6f, "U0.y = linkQ");
		assertEquals(0.82f, radioBuf.getFloat(8), 1e-6f, "U0.z = jammerInt");
		assertEquals(0.0f, radioBuf.getFloat(12), 1e-6f, "U0.w = fiberFlag (0)");
		assertEquals(0.45f, radioBuf.getFloat(16), 1e-6f, "U1.x = vSyncRollPhase");
		assertEquals(0.0f, radioBuf.getFloat(20), 1e-6f, "U1.y = freezeHold01");
		assertEquals(0.0f, radioBuf.getFloat(24), 1e-6f, "U1.z = flirFeed01");
		assertEquals(0.24f, radioBuf.getFloat(28), 1e-6f, "U1.w = scanlineStrength");
		assertEquals(12.5f, radioBuf.getFloat(32), 1e-6f, "U2.x = timeSec");
		assertEquals(0.30f, radioBuf.getFloat(36), 1e-6f, "U2.y = vignetteStr");

		// 2) Fiber-optic intact (fiberFlag = 1.0) MUST force linkQ = 1.0 and jammerInt = 0.0 regardless of raw inputs.
		ByteBuffer fiberBuf = ByteBuffer.allocate(UavSignalShaderBridge.UBO_SIZE_BYTES).order(ByteOrder.LITTLE_ENDIAN);
		UavSignalShaderBridge.packStd140(
			fiberBuf,
			UavSignalShaderBridge.SIGNAL_ANALOG_FPV,
			0.05f,
			0.99f,
			1.0f,
			0.77f,
			0.95f,
			0.0f,
			0.40f,
			25.0f,
			0.50f,
			0.0f,
			0.0f
		);
		assertEquals(48, fiberBuf.position());
		fiberBuf.rewind();
		assertEquals(1.0f, fiberBuf.getFloat(0), 1e-6f);
		assertEquals(1.0f, fiberBuf.getFloat(4), 1e-6f, "fiberFlag=1.0 must force linkQ=1.0");
		assertEquals(0.0f, fiberBuf.getFloat(8), 1e-6f, "fiberFlag=1.0 must force jammerInt=0.0");
		assertEquals(1.0f, fiberBuf.getFloat(12), 1e-6f, "fiberFlag must stay 1.0");
		assertEquals(0.0f, fiberBuf.getFloat(20), 1e-6f, "fiberFlag=1.0 must clear freezeHold01");
		assertEquals(0.05f, fiberBuf.getFloat(28), 1e-6f, "fiberFlag=1.0 must use subtle 5% scanlines");
		assertEquals(0.12f, fiberBuf.getFloat(36), 1e-6f, "fiberFlag=1.0 must use subtle 0.12 vignette");

		// 3) Telemetry helper respects intact fiber vs snapped fiber.
		FpvLinkTelemetry intactFiberTel = new FpvLinkTelemetry(
			11, 1, 0.10f, 0.95f, true, 900.0f, 1800.0f, 0.25f,
			0.85f, 22.0f, 0.0f, 0, new double[] {0, 0, 0}, 0, ""
		);
		var intactData = UavSignalShaderBridge.buildUniformData(intactFiberTel, UavCameraState.CameraFeedMode.FPV_CAM, false, false, 5.0f);
		assertEquals(1.0f, intactData.fiberFlag(), 1e-6f);
		assertEquals(1.0f, intactData.linkQ(), 1e-6f);
		assertEquals(0.0f, intactData.jammerInt(), 1e-6f);

		var snappedData = UavSignalShaderBridge.buildUniformData(intactFiberTel, UavCameraState.CameraFeedMode.FPV_CAM, true, false, 5.0f);
		assertEquals(0.0f, snappedData.fiberFlag(), 1e-6f, "snapped fiber must disable fiber bypass");
		assertEquals(0.0f, snappedData.linkQ(), 1e-6f, "snapped fiber must drop linkQ to 0.0");
		assertEquals(1.0f, snappedData.freezeHold01(), 1e-6f);
	}

	@Test
	void resolvesUavSignalPostEffectAtHighOffAndStrictlyAfterFlir() {
		Identifier uavSignalId = Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "uav_signal");
		Identifier flirId = Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "flir");
		Identifier cinemaHighId = Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "cinema_high");

		// 1) ShaderTier.HIGH + EO UAV feed -> omits cinema_high so ONLY uav_signal runs (no stacked double pass);
		// on-foot ShaderTier.HIGH still runs cinema_high cleanly.
		List<Identifier> highEo = UavSignalShaderBridge.resolveActivePostEffects(
			null, ShaderTier.HIGH, false, false, false, false, true, false, false, true, true, true, null
		);
		assertEquals(List.of(uavSignalId), highEo);
		assertEquals(uavSignalId, highEo.getLast());
		List<Identifier> highOnFoot = UavSignalShaderBridge.resolveActivePostEffects(
			null, ShaderTier.HIGH, false, false, false, false, false, false, false, true, true, true, null
		);
		assertEquals(List.of(cinemaHighId), highOnFoot);

		// 2) ShaderTier.OFF + EO UAV feed -> uav_signal STILL runs (anti-cheat!).
		List<Identifier> offEo = UavSignalShaderBridge.resolveActivePostEffects(
			null, ShaderTier.OFF, false, false, false, false, true, false, false, true, true, true, null
		);
		assertEquals(List.of(uavSignalId), offEo);

		// 3) ShaderTier.HIGH + External Iris active -> uav_signal STILL runs!
		List<Identifier> irisActive = UavSignalShaderBridge.resolveActivePostEffects(
			null, ShaderTier.HIGH, false, false, false, false, true, false, true, true, true, true, null
		);
		assertEquals(List.of(uavSignalId), irisActive);

		// 4) UAV FLIR active (Mavic/Puma) at HIGH and at OFF -> flir runs first, uav_signal STRICTLY AFTER flir.
		List<Identifier> highFlir = UavSignalShaderBridge.resolveActivePostEffects(
			null, ShaderTier.HIGH, false, false, false, false, true, true, false, true, true, true, null
		);
		assertEquals(List.of(flirId, uavSignalId), highFlir);
		assertTrue(highFlir.indexOf(uavSignalId) > highFlir.indexOf(flirId));

		List<Identifier> offFlir = UavSignalShaderBridge.resolveActivePostEffects(
			null, ShaderTier.OFF, false, false, false, false, true, true, false, true, true, true, null
		);
		assertEquals(List.of(flirId, uavSignalId), offFlir);
		assertTrue(offFlir.indexOf(uavSignalId) > offFlir.indexOf(flirId));

		// 5) Outside UAV camera -> uav_signal never injected; concussion still works on foot.
		Identifier concId = Sector0ShaderBridge.CONCUSSION_POST_EFFECT_ID;
		List<Identifier> onFootConc = UavSignalShaderBridge.resolveActivePostEffects(
			null, ShaderTier.OFF, false, false, false, false, false, false, false, true, true, true, concId
		);
		assertEquals(List.of(concId), onFootConc);
		assertFalse(onFootConc.contains(uavSignalId));
	}

	@Test
	void computesMavicDriftLeadOffsetAndAirburstOptCorridor() {
		// DRIFT LEAD horizontal displacement = velXZ * tFall * 0.88.
		float tFall = 4.0f;
		float[] drift = UavHudOverlay.computeDriftLeadOffsetMeters(10.0f, -5.0f, tFall);
		assertEquals(10.0f * 4.0f * 0.88f, drift[0], 1e-4f);
		assertEquals(-5.0f * 4.0f * 0.88f, drift[1], 1e-4f);

		double[] impactWorld = UavHudOverlay.computeMavicDriftImpactWorldPos(100.0, 140.0, -200.0, 10.0f, -5.0f, 70.0f, tFall);
		assertEquals(100.0 + 35.2, impactWorld[0], 1e-4);
		assertEquals(140.0 - 70.0, impactWorld[1], 1e-4);
		assertEquals(-200.0 - 17.6, impactWorld[2], 1e-4);

		// Mid-tick interpolated DRIFT LEAD (alpha = 0.5) must smoothly blend both position and horizontal velocity.
		UavStateEntry prevSnap = new UavStateEntry(
			21, new double[] {100.0, 140.0, -200.0}, new float[] {8.0f, 0.0f, -4.0f},
			0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, -1.57f, 3200.0f,
			UavFlightPhase.MANUAL_HOVER_RECON, 0, 180.0f, 0
		);
		UavStateEntry nextSnap = new UavStateEntry(
			21, new double[] {120.0, 142.0, -210.0}, new float[] {12.0f, 0.0f, -6.0f},
			0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, -1.57f, 3200.0f,
			UavFlightPhase.MANUAL_HOVER_RECON, 0, 179.95f, 0
		);
		UavSnapshotBracket midBracket = new UavSnapshotBracket(prevSnap, nextSnap, 0.5f);
		double[] interpImpact = UavHudOverlay.computeInterpolatedMavicDriftImpactWorldPos(midBracket, 70.0f, tFall);
		assertNotNull(interpImpact);
		// Midpoint pos = (110, 141, -205), midpoint velXZ = (10, -5) => drift = (+35.2, -17.6).
		assertEquals(110.0 + 35.2, interpImpact[0], 1e-4);
		assertEquals(141.0 - 70.0, interpImpact[1], 1e-4);
		assertEquals(-205.0 - 17.6, interpImpact[2], 1e-4);

		// Fallback fall time sqrt(2 * agl / 9.81) * drag factor aligns around ~3.8-3.9 s at 70 m.
		float estFall = UavHudOverlay.computeMavicFallTimeS(70.0f, 0.0f);
		assertTrue(estFall >= 3.7f && estFall <= 4.1f, "70m fall time expected ~3.8-3.9s, got " + estFall);
		assertEquals(3.92f, UavHudOverlay.computeMavicFallTimeS(70.0f, 3.92f), 1e-5f);

		// AIRBURST OPT corridor: strictly [66, 78] m AND only for M67 / F-1 frag grenades.
		assertFalse(UavHudOverlay.isMavicAirburstOptimal(EquipmentAssetRegistry.ID_M67_GRENADE, 65.9f));
		assertTrue(UavHudOverlay.isMavicAirburstOptimal(EquipmentAssetRegistry.ID_M67_GRENADE, 66.0f));
		assertTrue(UavHudOverlay.isMavicAirburstOptimal(EquipmentAssetRegistry.ID_M67_GRENADE, 72.0f));
		assertTrue(UavHudOverlay.isMavicAirburstOptimal(EquipmentAssetRegistry.ID_F1_GRENADE, 78.0f));
		assertFalse(UavHudOverlay.isMavicAirburstOptimal(EquipmentAssetRegistry.ID_F1_GRENADE, 78.1f));
		assertFalse(UavHudOverlay.isMavicAirburstOptimal(EquipmentAssetRegistry.ID_VOG_17_DROP, 72.0f));
		assertFalse(UavHudOverlay.isMavicAirburstOptimal(EquipmentAssetRegistry.ID_HEDP_DROP_MUN, 72.0f));

		assertEquals("2/2 VOG-17", UavHudOverlay.formatMavicDropsLabel(EquipmentAssetRegistry.ID_VOG_17_DROP, 2));
		assertEquals("1/1 HEDP", UavHudOverlay.formatMavicDropsLabel(EquipmentAssetRegistry.ID_HEDP_DROP_MUN, 1));
		assertEquals("1/1 M67", UavHudOverlay.formatMavicDropsLabel(EquipmentAssetRegistry.ID_M67_GRENADE, 1));
		assertEquals("1/1 F-1", UavHudOverlay.formatMavicDropsLabel(EquipmentAssetRegistry.ID_F1_GRENADE, 1));

		// Infantry mini-HUD formatting helpers.
		assertEquals("M67 PIN PULLED", UavHudOverlay.resolveInfantryGrenadeLabel(EquipmentAssetRegistry.ID_M67_GRENADE, true, false));
		assertEquals("F-1 COOKING!", UavHudOverlay.resolveInfantryGrenadeLabel(EquipmentAssetRegistry.ID_F1_GRENADE, true, true));
		EwJammerEntry activeJammer = new EwJammerEntry(
			7, 101, 1, 0, true, 0, 2400_000, 100_000,
			new double[] {0, 64, 0}, 0.0f, 0, "", new float[] {0, 0, 0}, new float[] {0, 1, 0},
			40.0f, 0.9f, 1.0f, false
		);
		assertEquals("EW ACTIVE 40m", UavHudOverlay.resolveCarriedEwBadgeText(activeJammer));

		// EquipmentWorldRenderer local grenade hand state getters for mini-HUD.
		EquipmentWorldRenderer.clearEphemeralState();
		assertFalse(EquipmentWorldRenderer.isLocalGrenadePinPulled());
		EquipmentWorldRenderer.setLocalGrenadeHandState(EquipmentAssetRegistry.ID_M67_GRENADE, 0.5f, false);
		assertTrue(EquipmentWorldRenderer.isLocalGrenadePinPulled());
		assertFalse(EquipmentWorldRenderer.isLocalGrenadeCooked());
		assertEquals(0.5f, EquipmentWorldRenderer.localGrenadePinPullProgress01(), 1e-5f);
		EquipmentWorldRenderer.setLocalGrenadeHandState(EquipmentAssetRegistry.ID_M67_GRENADE, 1.0f, true);
		assertTrue(EquipmentWorldRenderer.isLocalGrenadePinPulled());
		assertTrue(EquipmentWorldRenderer.isLocalGrenadeCooked());
		EquipmentWorldRenderer.clearEphemeralState();

		// 3D->GUI projection used by Lancet [LOCKED] box and Mavic DRIFT LEAD ring.
		Matrix4f viewProj = new Matrix4f()
			.perspective((float) Math.toRadians(62.0), 16.0f / 9.0f, 0.1f, 500.0f)
			.mul(new Matrix4f().lookAt(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, -1.0f, 0.0f, 1.0f, 0.0f));
		float[] projectedCenter = ArtilleryStrategicCamera.projectWorldToGui(
			viewProj, 10.0, 100.0, 20.0, 960, 540, 10.0, 100.0, -30.0
		);
		assertNotNull(projectedCenter);
		assertEquals(480.0f, projectedCenter[0], 1.0f);
		assertEquals(270.0f, projectedCenter[1], 1.0f);
	}

	@Test
	void uavSignalPostEffectJsonAndFragmentShaderMatchUniformContract() throws Exception {
		Path jsonPath = Path.of("src/main/resources/assets/sector0/post_effect/uav_signal.json");
		Path fshPath = Path.of("src/main/resources/assets/sector0/shaders/post/s0_uav_signal.fsh");
		assertTrue(Files.isRegularFile(jsonPath), "missing post_effect/uav_signal.json");
		assertTrue(Files.isRegularFile(fshPath), "missing shaders/post/s0_uav_signal.fsh");

		String jsonRaw = Files.readString(jsonPath, StandardCharsets.UTF_8);
		JsonObject root = JsonParser.parseString(jsonRaw).getAsJsonObject();
		assertTrue(root.has("targets") && root.get("targets").isJsonObject(), "uav_signal.json must declare targets");
		JsonArray passes = root.getAsJsonArray("passes");
		assertNotNull(passes, "uav_signal.json must declare passes array");
		assertTrue(passes.size() >= 2, "uav_signal.json must render to target and blit back to minecraft:main");

		JsonObject mainPass = passes.get(0).getAsJsonObject();
		assertEquals("sector0:post/s0_uav_signal", mainPass.get("fragment_shader").getAsString());
		JsonObject uniforms = mainPass.getAsJsonObject("uniforms");
		assertNotNull(uniforms);
		assertTrue(uniforms.has("UavSignalData"), "main pass must declare UavSignalData uniform block");
		JsonArray fields = uniforms.getAsJsonArray("UavSignalData");
		assertEquals(3, fields.size(), "UavSignalData must contain exact 3 vec4 entries (U0, U1, U2)");
		List<String> jsonNames = new ArrayList<>();
		for (JsonElement el : fields) {
			JsonObject obj = el.getAsJsonObject();
			assertEquals("vec4", obj.get("type").getAsString());
			assertEquals(4, obj.getAsJsonArray("value").size());
			jsonNames.add(obj.get("name").getAsString());
		}
		assertEquals(List.of("U0", "U1", "U2"), jsonNames);

		JsonObject finalPass = passes.get(passes.size() - 1).getAsJsonObject();
		assertEquals("minecraft:main", finalPass.get("output").getAsString());

		String fsh = Files.readString(fshPath, StandardCharsets.UTF_8);
		assertTrue(fsh.contains("#version 330"), "s0_uav_signal.fsh must declare #version 330");
		assertTrue(fsh.contains("uniform sampler2D InSampler;"), "s0_uav_signal.fsh must declare InSampler");
		assertTrue(fsh.contains("layout(std140) uniform SamplerInfo"), "s0_uav_signal.fsh must declare SamplerInfo");
		assertTrue(fsh.contains("layout(std140) uniform UavSignalData"), "s0_uav_signal.fsh must declare UavSignalData");
		assertTrue(fsh.contains("vec4 U0;") && fsh.contains("vec4 U1;") && fsh.contains("vec4 U2;"),
			"s0_uav_signal.fsh must declare U0, U1, U2 matching uav_signal.json");
		assertTrue(fsh.contains("gl_FragCoord.xy / 2.0"), "analog RF snow must snap to coarse 2x2 pixel blocks");
		assertTrue(fsh.contains("16.0") && fsh.contains("32.0"), "digital HD interference must use 16x16 / 32x32 macroblocks");

		int totalSmoothstepCalls = fsh.split("smoothstep\\s*\\(", -1).length - 1;
		Matcher smoothMatcher = Pattern.compile(
			"smoothstep\\s*\\(\\s*([+-]?\\d+(?:\\.\\d+)?)\\s*,\\s*([+-]?\\d+(?:\\.\\d+)?)(?:\\s*\\+[^,]+)?\\s*,"
		).matcher(fsh);
		int checkedSmoothsteps = 0;
		while (smoothMatcher.find()) {
			double edge0 = Double.parseDouble(smoothMatcher.group(1));
			double edge1 = Double.parseDouble(smoothMatcher.group(2));
			assertTrue(
				edge0 < edge1,
				"GLSL 3.30 smoothstep requires edge0 < edge1, found: " + smoothMatcher.group(0)
			);
			checkedSmoothsteps++;
		}
		assertTrue(
			totalSmoothstepCalls >= 7 && checkedSmoothsteps == totalSmoothstepCalls,
			"expected all smoothstep calls (" + totalSmoothstepCalls + ") to be checked, checked=" + checkedSmoothsteps
		);
	}

	@Test
	void uavSignalShaderAppliesBaselineDigitalDegradationAtFullLink() throws Exception {
		Path jsonPath = Path.of("src/main/resources/assets/sector0/post_effect/uav_signal.json");
		Path fshPath = Path.of("src/main/resources/assets/sector0/shaders/post/s0_uav_signal.fsh");
		String fsh = Files.readString(fshPath, StandardCharsets.UTF_8);
		String jsonRaw = Files.readString(jsonPath, StandardCharsets.UTF_8);

		// Verify GLSL brace balance and UBO consistency with uav_signal.json.
		int braceDepth = 0;
		for (int i = 0; i < fsh.length(); i++) {
			char c = fsh.charAt(i);
			if (c == '{') {
				braceDepth++;
			} else if (c == '}') {
				braceDepth--;
				assertTrue(braceDepth >= 0, "GLSL closing brace without matching opening brace at index " + i);
			}
		}
		assertEquals(0, braceDepth, "s0_uav_signal.fsh must have balanced braces");
		JsonObject root = JsonParser.parseString(jsonRaw).getAsJsonObject();
		JsonArray fields = root.getAsJsonArray("passes").get(0).getAsJsonObject()
			.getAsJsonObject("uniforms").getAsJsonArray("UavSignalData");
		assertEquals(3, fields.size(), "uav_signal.json UavSignalData must remain 3 vec4s");
		assertTrue(fsh.contains("vec4 U0;") && fsh.contains("vec4 U1;") && fsh.contains("vec4 U2;"));

		int mode1If = fsh.indexOf("if (mode < 1.5)");
		assertTrue(mode1If >= 0, "shader must contain Mode 1 branch");
		int mode1End = findMatchingBrace(fsh, fsh.indexOf('{', mode1If));
		assertTrue(mode1End > mode1If, "Mode 1 branch must have matching closing brace");

		String mode1Body = fsh.substring(mode1If, mode1End + 1);
		String mode2Body = fsh.substring(mode1End + 1);

		// Mode 1 (analog radio FPV) must apply baseline NTSC softness/quantization and static grain floor outside bad/loss branches.
		String mode1RadioUnconditional = stripIfBlock(
			stripIfBlock(stripIfBlock(mode1Body, "if (fiberIntact)"), "if (bad > 0.28"),
			"if (lossMask > 0.01)"
		);
		assertTrue(
			mode1RadioUnconditional.contains("480.0") && mode1RadioUnconditional.contains("270.0"),
			"Mode 1 analog radio must apply ~480x270 virtual NTSC resolution feel at full link"
		);
		assertTrue(
			mode1RadioUnconditional.contains("baseAnalogGrain") || mode1RadioUnconditional.contains("0.032"),
			"Mode 1 analog radio must apply non-zero baseline static grain floor (~0.032) at linkQ=1.0"
		);

		// Mode 2/3 (digital HD / OcuSync) must apply virtual resolution quantization, 4:2:0 chroma subsampling / DCT compression,
		// and CMOS temporal grain strictly OUTSIDE the bad > 0.14 / linkQ < 0.25 / bad > 0.55 / lostMask > 0.01 blocks.
		String mode2Unconditional = mode2Body;
		mode2Unconditional = stripIfBlock(mode2Unconditional, "if (bad > 0.14)");
		mode2Unconditional = stripIfBlock(mode2Unconditional, "if (linkQ < 0.25)");
		mode2Unconditional = stripIfBlock(mode2Unconditional, "if (bad > 0.55)");
		mode2Unconditional = stripIfBlock(mode2Unconditional, "if (lostMask > 0.01)");

		assertTrue(
			mode2Unconditional.contains("virtualRes") && mode2Unconditional.contains("quantUv") && mode2Unconditional.contains("floor("),
			"Mode 2/3 must perform virtual sensor resolution UV quantization outside bad > 0.14"
		);
		assertTrue(
			mode2Unconditional.contains("uvChroma") && mode2Unconditional.contains("baseCompression"),
			"Mode 2/3 must perform 4:2:0 chroma subsampling and baseline compression outside bad > 0.14"
		);
		assertTrue(
			mode2Unconditional.contains("isoGrainAmt") && mode2Unconditional.contains("0.028"),
			"Mode 2/3 must apply always-on CMOS ISO temporal grain (~0.028 baseline) outside bad > 0.14"
		);
		assertTrue(
			mode2Unconditional.contains("fringeAmt"),
			"Mode 2/3 must apply slight radial lens chromatic edge fringing outside bad > 0.14"
		);
		// Existing heavy degradation branches must remain intact in Mode 2/3.
		assertTrue(mode2Body.contains("if (bad > 0.14)"), "existing macroblock degradation branch must remain");
		assertTrue(mode2Body.contains("if (linkQ < 0.25)"), "existing horizontal tear branch must remain");
		assertTrue(mode2Body.contains("if (bad > 0.55)"), "existing YUV corruption branch must remain");
		assertTrue(mode2Body.contains("if (lostMask > 0.01)"), "existing freeze veil branch must remain");
	}

	@Test
	void signalBridgeProducesNonZeroBaselineForMavicAndFpvAtFullLink() {
		var offBaseline = UavSignalShaderBridge.computeBaselineDigitalParams(UavSignalShaderBridge.SIGNAL_OFF, 1.0f);
		assertEquals(0.0f, offBaseline.scanlineStrength(), 1e-6f);
		assertEquals(0.0f, offBaseline.vignetteStrength(), 1e-6f);
		assertEquals(0.0f, offBaseline.compressionFloor(), 1e-6f);

		var mavicFull = UavSignalShaderBridge.computeBaselineDigitalParams(UavSignalShaderBridge.SIGNAL_DIGITAL_HD, 1.0f);
		assertTrue(mavicFull.scanlineStrength() > 0.03f, "Mavic baseline scanlines must be non-zero at linkQ=1.0");
		assertTrue(mavicFull.vignetteStrength() >= 0.18f, "Mavic baseline vignette must be ~0.20 at linkQ=1.0");
		assertTrue(mavicFull.compressionFloor() >= 0.20f, "Mavic baseline compression floor must be non-zero at linkQ=1.0");

		var mavicDegraded = UavSignalShaderBridge.computeBaselineDigitalParams(UavSignalShaderBridge.SIGNAL_DIGITAL_HD, 0.35f);
		assertTrue(mavicDegraded.scanlineStrength() > mavicFull.scanlineStrength());
		assertTrue(mavicDegraded.vignetteStrength() > mavicFull.vignetteStrength());
		assertTrue(mavicDegraded.compressionFloor() > mavicFull.compressionFloor());

		var fpvFull = UavSignalShaderBridge.computeBaselineDigitalParams(UavSignalShaderBridge.SIGNAL_ANALOG_FPV, 1.0f);
		assertTrue(fpvFull.scanlineStrength() >= 0.10f, "FPV analog baseline scanlines must be ~0.11 at linkQ=1.0");
		assertTrue(fpvFull.vignetteStrength() >= 0.16f, "FPV analog baseline vignette must be non-zero at linkQ=1.0");
		assertTrue(fpvFull.compressionFloor() > 0.20f, "FPV analog baseline floor must be non-zero at linkQ=1.0");

		FpvLinkTelemetry cleanMavicTel = new FpvLinkTelemetry(
			31, UavSignalShaderBridge.SIGNAL_DIGITAL_HD, 1.0f, 0.0f, false,
			0.0f, 0.0f, 0.0f, 0.95f, 70.0f, 3.85f, 0, new double[] {0, 0, 0}, 2, EquipmentAssetRegistry.ID_VOG_17_DROP
		);
		var mavicUniforms = UavSignalShaderBridge.buildUniformData(
			cleanMavicTel, UavCameraState.CameraFeedMode.MAVIC_GIMBAL, false, false, 10.0f
		);
		assertEquals(UavSignalShaderBridge.SIGNAL_DIGITAL_HD, mavicUniforms.signalMode(), 1e-6f);
		assertEquals(1.0f, mavicUniforms.linkQ(), 1e-6f);
		assertTrue(mavicUniforms.scanlineStrength() > 0.03f);
		assertTrue(mavicUniforms.vignetteStr() >= 0.18f);
		assertTrue(mavicUniforms.reserved() >= 0.20f, "U2.w compression floor must be non-zero for Mavic at linkQ=1.0");

		ByteBuffer ubo = ByteBuffer.allocate(UavSignalShaderBridge.UBO_SIZE_BYTES).order(ByteOrder.LITTLE_ENDIAN);
		UavSignalShaderBridge.packStd140(ubo, mavicUniforms);
		assertEquals(48, ubo.position());
		assertEquals(mavicUniforms.reserved(), ubo.getFloat(44), 1e-6f, "U2.w must pack cleanly into byte offset 44");

		FpvLinkTelemetry cleanFpvTel = new FpvLinkTelemetry(
			32, UavSignalShaderBridge.SIGNAL_ANALOG_FPV, 1.0f, 0.0f, false,
			0.0f, 0.0f, 0.0f, 0.90f, 15.0f, 0.0f, 0, new double[] {0, 0, 0}, 0, ""
		);
		var fpvUniforms = UavSignalShaderBridge.buildUniformData(
			cleanFpvTel, UavCameraState.CameraFeedMode.FPV_CAM, false, false, 10.0f
		);
		assertTrue(fpvUniforms.scanlineStrength() >= 0.10f);
		assertTrue(fpvUniforms.vignetteStr() >= 0.16f);
		assertTrue(fpvUniforms.reserved() > 0.20f);
	}

	@Test
	void mavicHudTopBarNeverOverlapsOnNarrowScreensAndClampsJitter() {
		int[] widths = {360, 480, 960};
		int[] jittersX = {-12, -3, 0, 3, 12};
		int[] jittersY = {-10, 0, 4};
		int[][] desiredPairs = {
			{138, 122},
			{160, 140},
			{210, 190}
		};

		for (int screenW : widths) {
			for (int[] pair : desiredPairs) {
				for (int jx : jittersX) {
					for (int jy : jittersY) {
						UavHudOverlay.MavicTopBarLayout layout = UavHudOverlay.computeMavicTopBarLayout(
							screenW, pair[0], pair[1], jx, jy
						);
						UavHudOverlay.HudRect left = layout.leftStatus();
						UavHudOverlay.HudRect compass = layout.centerCompass();
						UavHudOverlay.HudRect right = layout.rightPowerLink();

						assertTrue(left.x() >= 4, "left.x must stay >= 4 at screenW=" + screenW + ", jx=" + jx);
						assertTrue(left.right() <= compass.x(),
							"left (" + left.right() + ") must not overlap compass (" + compass.x() + ") at screenW=" + screenW);
						assertTrue(compass.right() <= right.x(),
							"compass (" + compass.right() + ") must not overlap right (" + right.x() + ") at screenW=" + screenW);
						assertTrue(right.right() <= screenW - 4,
							"right.right (" + right.right() + ") must stay <= screenW-4 at screenW=" + screenW + ", jx=" + jx);
						assertTrue(compass.w() >= 48, "compass width must remain readable (>= 48 px), got " + compass.w());
						assertTrue(left.y() >= 4 && compass.y() >= 4 && right.y() >= 4, "top bar y must clamp >= 4");
					}
				}
			}
		}

		// Verify generic jitter-coordinate clamps keep widgets strictly within [4, screenW - 4] and [4, screenH - 4].
		assertEquals(4, UavHudOverlay.clampHudX(-20, 60, 360));
		assertEquals(360 - 60 - 4, UavHudOverlay.clampHudX(340, 60, 360));
		assertEquals(4, UavHudOverlay.clampHudY(-15, 16, 240));
		assertEquals(240 - 16 - 4, UavHudOverlay.clampHudY(235, 16, 240));
	}

	@Test
	void fpvStickOverlayMapsStickAxesToBoxCoordinates() {
		int boxX = 100;
		int boxY = 200;
		int boxSize = UavHudOverlay.FPV_STICK_BOX_SIZE; // 36
		int dotSize = UavHudOverlay.FPV_STICK_DOT_SIZE; // 4
		assertEquals(36, boxSize);
		assertEquals(4, dotSize);

		// (0, 0) -> exact box center (118, 218).
		int[] center = UavHudOverlay.mapStickAxesToBoxCenter(boxX, boxY, boxSize, dotSize, 0.0f, 0.0f);
		assertEquals(118, center[0]);
		assertEquals(218, center[1]);

		// (-1, +1) -> top-left corner (102, 202), keeping 4x4 dot strictly inside [100..136, 200..236].
		int[] topLeft = UavHudOverlay.mapStickAxesToBoxCenter(boxX, boxY, boxSize, dotSize, -1.0f, 1.0f);
		assertEquals(102, topLeft[0]);
		assertEquals(202, topLeft[1]);

		// (+1, -1) -> bottom-right corner (134, 234).
		int[] bottomRight = UavHudOverlay.mapStickAxesToBoxCenter(boxX, boxY, boxSize, dotSize, 1.0f, -1.0f);
		assertEquals(134, bottomRight[0]);
		assertEquals(234, bottomRight[1]);

		// Out-of-range values clamp cleanly to corners; NaN/Inf fall back to center.
		int[] clampedHigh = UavHudOverlay.mapStickAxesToBoxCenter(boxX, boxY, boxSize, dotSize, 3.5f, -4.0f);
		assertEquals(134, clampedHigh[0]);
		assertEquals(234, clampedHigh[1]);
		int[] clampedLow = UavHudOverlay.mapStickAxesToBoxCenter(boxX, boxY, boxSize, dotSize, -2.5f, 8.0f);
		assertEquals(102, clampedLow[0]);
		assertEquals(202, clampedLow[1]);
		int[] nonFinite = UavHudOverlay.mapStickAxesToBoxCenter(boxX, boxY, boxSize, dotSize, Float.NaN, Float.POSITIVE_INFINITY);
		assertEquals(118, nonFinite[0]);
		assertEquals(218, nonFinite[1]);
	}

	@Test
	void fpvWarheadDetonationHoldsCameraBrieflyAndFormatsPayloadStatusBadge() {
		// 1) Payload status badge formatting for FPV and Mavic HUDs.
		assertEquals(
			"БЧ: ПГ-7ВЛ [ВЗВЕДЕНА]",
			UavHudOverlay.formatFpvPayloadStatusBadge(EquipmentAssetRegistry.ID_PG7VL_WARHEAD, true)
		);
		assertEquals(
			"БЧ: ОГ-7В [ОЖИДАНИЕ]",
			UavHudOverlay.formatFpvPayloadStatusBadge(EquipmentAssetRegistry.ID_OG7V_WARHEAD, false)
		);
		assertEquals(
			"БЕЗ БЧ (Shift+ПКМ)",
			UavHudOverlay.formatFpvPayloadStatusBadge("", false)
		);
		assertEquals(
			"СБРОС: ВОГ-17 ×2",
			UavHudOverlay.formatMavicPayloadStatusBadge(EquipmentAssetRegistry.ID_VOG_17_DROP, 2)
		);
		assertEquals(
			"СБРОС: M67 ×1",
			UavHudOverlay.formatMavicPayloadStatusBadge(EquipmentAssetRegistry.ID_M67_GRENADE, 1)
		);
		assertEquals(
			"БЕЗ СБРОСА",
			UavHudOverlay.formatMavicPayloadStatusBadge("", 0)
		);

		// 2) FPV warhead detonation holds camera frozen near impact point with static for 0.65 s before auto-detach.
		ClientWorldState world = new ClientWorldState();
		world.setLocalPlayerEntityId(101);
		UavCameraState cam = new UavCameraState();
		world.apply(new UavSpawn(
			88, 0, 101, 1, UavAssetRegistry.ID_FPV_QUAD_10, EquipmentAssetRegistry.ID_PG7VL_WARHEAD, 0,
			new double[] {10.0, 72.0, -30.0}, new float[] {0.0f, -4.0f, -18.0f},
			0.0f, -0.25f, 0.0f, 0, 0.0f, List.of(), new double[] {10.0, 64.0, -50.0}
		), 100L, 100_000_000L);
		FpvLinkTelemetry activeTel = new FpvLinkTelemetry(
			88, 1, 0.95f, 0.0f, false, 0.0f, 1800.0f, 0.0f,
			0.80f, 8.0f, 0.0f, 0, new double[] {0, 0, 0}, 1, EquipmentAssetRegistry.ID_PG7VL_WARHEAD
		);
		cam.onServerMessage(activeTel, world);
		assertTrue(cam.isActive());
		assertTrue(cam.computeCameraPose(world, UavAssetRegistry.shared(), 100_000_000L, 0.05f, null).isPresent());

		UavDespawn blastDespawn = new UavDespawn(
			88, 0, new double[] {10.0, 65.5, -45.0}, new float[] {0.0f, 1.0f, 0.0f}, Optional.of(55), true
		);
		world.apply(blastDespawn, 200L, 200_000_000L);
		cam.onServerMessage(blastDespawn, world);

		// Same-tick FpvLinkTelemetry(uavId=0) from server must NOT cancel the 0.65 s detonation hold!
		FpvLinkTelemetry detachTel = new FpvLinkTelemetry(
			0, 0, 0.0f, 0.0f, false, 0.0f, 0.0f, 0.0f,
			0.0f, 0.0f, 0.0f, 0, new double[] {0, 0, 0}, 0, ""
		);
		cam.onServerMessage(detachTel, world);

		assertTrue(cam.isActive(), "detonated FPV must hold camera active during impact static window");
		assertTrue(cam.isImpactStaticHoldActive(), "detonated FPV must enter impact static hold");
		assertEquals(UavCameraState.IMPACT_STATIC_HOLD_DURATION_S, cam.impactStaticHoldRemainingS(), 1e-4f);
		assertTrue(cam.reconcile(world, 0.0f), "reconcile must keep impact hold alive after UavDespawn removes UAV");

		Optional<CameraPose> heldPose = cam.computeCameraPose(world, UavAssetRegistry.shared(), 300_000_000L, 0.30f, null);
		assertTrue(heldPose.isPresent(), "camera must stay frozen near impact during hold");
		double dx = heldPose.get().x() - 10.0;
		double dy = heldPose.get().y() - 65.5;
		double dz = heldPose.get().z() - (-45.0);
		assertTrue(Math.sqrt(dx * dx + dy * dy + dz * dz) <= 3.0, "held camera must stay near detonation site");

		var staticUniforms = UavSignalShaderBridge.buildImpactStaticUniformData(
			cam.feedMode(), cam.impactStaticHoldRemainingS(), 1.25f
		);
		assertEquals(0.0f, staticUniforms.linkQ(), 1e-5f, "impact static must force zero linkQ");
		assertEquals(1.0f, staticUniforms.freezeHold01(), 1e-5f, "impact static must maximize static/freeze veil");

		// Advancing past remaining ~0.35 s auto-detaches cleanly back to operator.
		Optional<CameraPose> afterHold = cam.computeCameraPose(world, UavAssetRegistry.shared(), 750_000_000L, 0.40f, null);
		assertFalse(afterHold.isPresent(), "once hold timer expires, camera must return empty and detach");
		assertFalse(cam.isActive(), "camera must auto-detach once impact static hold expires");
		assertFalse(cam.isImpactStaticHoldActive());

		// Manual [I]/Esc detach during hold must immediately clear hold.
		world.apply(new UavSpawn(
			89, 0, 101, 1, UavAssetRegistry.ID_FPV_QUAD_10, EquipmentAssetRegistry.ID_PG7VL_WARHEAD, 0,
			new double[] {0.0, 70.0, 0.0}, new float[] {0.0f, 0.0f, -15.0f},
			0.0f, 0.0f, 0.0f, 0, 0.0f, List.of(), new double[] {0.0, 64.0, -30.0}
		), 800L, 800_000_000L);
		cam.onServerMessage(new FpvLinkTelemetry(
			89, 1, 1.0f, 0.0f, false, 0.0f, 0.0f, 0.0f,
			1.0f, 6.0f, 0.0f, 0, new double[] {0, 0, 0}, 1, EquipmentAssetRegistry.ID_PG7VL_WARHEAD
		), world);
		UavDespawn blast2 = new UavDespawn(89, 0, new double[] {0.0, 64.0, -20.0}, new float[] {0, 1, 0}, Optional.empty(), true);
		world.apply(blast2, 900L, 900_000_000L);
		cam.onServerMessage(blast2, world);
		assertTrue(cam.isImpactStaticHoldActive());
		cam.detach();
		assertFalse(cam.isActive());
		assertFalse(cam.isImpactStaticHoldActive());
	}

	@Test
	void reconHudProjectsSpottedGroundVehiclesWithClassAndDistance() {
		Matrix4f viewProj = new Matrix4f()
			.perspective((float) Math.toRadians(60.0), 16.0f / 9.0f, 0.1f, 800.0f)
			.mul(new Matrix4f().lookAt(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, -1.0f, 0.0f, 1.0f, 0.0f));
		double camX = 0.0;
		double camY = 100.0;
		double camZ = 0.0;

		List<MapBlip> blips = new ArrayList<>();
		// Straight ahead 50 m -> screen center (480, 270), TANK 50м.
		blips.add(new MapBlip(101, 2, ArtilleryMapScreen.UNIT_KIND_MBT, new double[] {0.0, 100.0, -50.0}, 0.0f, 5.5f));
		// Ahead-left 120 m -> SPG 120м.
		blips.add(new MapBlip(102, 2, ArtilleryMapScreen.UNIT_KIND_SPG, new double[] {-20.0, 100.0, -118.32}, 0.0f, 4.2f));
		// Ahead-right 200 m -> MLRS 200м.
		blips.add(new MapBlip(103, 2, ArtilleryMapScreen.UNIT_KIND_MLRS, new double[] {35.0, 100.0, -196.91}, 0.0f, 3.8f));
		// Ahead 80 m -> INF 80м.
		blips.add(new MapBlip(104, 2, ArtilleryMapScreen.UNIT_KIND_INFANTRY, new double[] {6.0, 100.0, -79.77}, 0.0f, 2.5f));
		// Behind camera (+Z) -> MUST be rejected!
		blips.add(new MapBlip(201, 2, ArtilleryMapScreen.UNIT_KIND_MBT, new double[] {0.0, 100.0, 45.0}, 0.0f, 5.0f));
		// Unspotted friendly (remainingS == 0.0f) -> MUST be skipped!
		blips.add(new MapBlip(202, 1, ArtilleryMapScreen.UNIT_KIND_MBT, new double[] {0.0, 100.0, -60.0}, 0.0f, 0.0f));
		// Airborne UAV blip (unitKind == 4) -> MUST be skipped by ground recon highlighter!
		blips.add(new MapBlip(203, 2, ArtilleryMapScreen.UNIT_KIND_RECON_UAV, new double[] {0.0, 100.0, -70.0}, 0.0f, 5.0f));

		TacticalMapSnapshot snap = new TacticalMapSnapshot(42, blips, List.of());
		List<UavHudOverlay.ReconTargetMarker> markers = UavHudOverlay.projectReconTargetMarkers(
			snap, viewProj, camX, camY, camZ, 960, 540, UavHudOverlay.MAX_RECON_HUD_MARKERS
		);

		assertEquals(4, markers.size(), "must project only spotted on-screen ground blips (0..3), skipping behind-cam/unspotted/UAV");
		// Sorted closest-first: 101 (50m), 104 (80m), 102 (120m), 103 (200m).
		assertEquals(101, markers.get(0).id());
		assertEquals("TANK", markers.get(0).classLabel());
		assertEquals("TANK 50м", markers.get(0).distanceLabel());
		assertEquals(480.0f, markers.get(0).screenX(), 1.5f);
		assertEquals(270.0f, markers.get(0).screenY(), 1.5f);

		assertEquals(104, markers.get(1).id());
		assertEquals("INF", markers.get(1).classLabel());
		assertEquals("INF 80м", markers.get(1).distanceLabel());

		assertEquals(102, markers.get(2).id());
		assertEquals("SPG", markers.get(2).classLabel());
		assertEquals("SPG 120м", markers.get(2).distanceLabel());
		assertTrue(markers.get(2).screenX() < 480.0f, "left target must project left of center");

		assertEquals(103, markers.get(3).id());
		assertEquals("MLRS", markers.get(3).classLabel());
		assertEquals("MLRS 200м", markers.get(3).distanceLabel());
		assertTrue(markers.get(3).screenX() > 480.0f, "right target must project right of center");

		// Verify cap at maxMarkers (15 visible targets -> strictly 12 closest).
		List<MapBlip> many = new ArrayList<>();
		for (int i = 0; i < 15; i++) {
			many.add(new MapBlip(
				500 + i, 2, ArtilleryMapScreen.UNIT_KIND_MBT,
				new double[] {(i - 7) * 1.5, 100.0, -(40.0 + i * 10.0)}, 0.0f, 5.0f
			));
		}
		List<UavHudOverlay.ReconTargetMarker> capped = UavHudOverlay.projectReconTargetMarkers(
			new TacticalMapSnapshot(43, many, List.of()),
			viewProj, camX, camY, camZ, 960, 540, UavHudOverlay.MAX_RECON_HUD_MARKERS
		);
		assertEquals(12, capped.size());
		assertEquals(500, capped.getFirst().id(), "closest target must be first");
		assertEquals(511, capped.getLast().id(), "12th closest target must be last");

		// Team-relative recon marker coloring: hostile red-orange for opposing team, cyan for own team.
		int t1Hostile = UavHudOverlay.resolveReconMarkerColor(2, 1);
		int t1Friendly = UavHudOverlay.resolveReconMarkerColor(1, 1);
		int t2Hostile = UavHudOverlay.resolveReconMarkerColor(1, 2);
		int t2Friendly = UavHudOverlay.resolveReconMarkerColor(2, 2);
		assertEquals(0xFFFF6842, t1Hostile, "Team 1 pilot sees Team 2 as hostile red-orange");
		assertEquals(t1Hostile, t2Hostile, "Team 2 pilot sees Team 1 as hostile red-orange");
		assertEquals(t1Friendly, t2Friendly, "Team 2 pilot sees Team 2 as friendly cyan");
		assertNotEquals(t1Hostile, t1Friendly, "hostile and friendly marker colors must differ");
		assertEquals(t1Hostile, UavHudOverlay.resolveReconMarkerColor(2, 0), "unset localTeam defaults to Team 1");
	}

	private static int findMatchingBrace(String src, int openIdx) {
		if (openIdx < 0 || openIdx >= src.length() || src.charAt(openIdx) != '{') {
			return -1;
		}
		int depth = 0;
		for (int i = openIdx; i < src.length(); i++) {
			char c = src.charAt(i);
			if (c == '{') {
				depth++;
			} else if (c == '}') {
				depth--;
				if (depth == 0) {
					return i;
				}
			}
		}
		return -1;
	}

	private static String stripIfBlock(String src, String marker) {
		int idx = src.indexOf(marker);
		if (idx < 0) {
			return src;
		}
		int open = src.indexOf('{', idx);
		int close = findMatchingBrace(src, open);
		if (open < 0 || close < 0) {
			return src;
		}
		return src.substring(0, idx) + src.substring(close + 1);
	}
}
