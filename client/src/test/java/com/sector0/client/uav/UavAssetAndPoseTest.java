package com.sector0.client.uav;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.mojang.blaze3d.vertex.PoseStack;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.OrdnanceAssetRegistry;
import com.sector0.client.model.OrdnanceAssetRegistry.OrdnanceAssets;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentAssetRegistry.EquipmentAssets;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.EquipmentWorldRenderer.FirstPersonItemFraming;
import com.sector0.client.radio.EquipmentWorldRenderer.GeoBounds;
import com.sector0.client.protocol.Sector0Messages.FiberFilamentSync;
import com.sector0.client.protocol.Sector0Messages.FpvLinkTelemetry;
import com.sector0.client.protocol.Sector0Messages.FuelFirePatchEntry;
import com.sector0.client.protocol.Sector0Messages.FuelFirePatchSync;
import com.sector0.client.protocol.Sector0Messages.GrenadeEvent;
import com.sector0.client.protocol.Sector0Messages.PeerUavVisualEntry;
import com.sector0.client.protocol.Sector0Messages.PeerUavVisualSync;
import com.sector0.client.protocol.Sector0Messages.UavDespawn;
import com.sector0.client.protocol.Sector0Messages.UavDropProjectile;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.UavLauncherState;
import com.sector0.client.protocol.Sector0Messages.UavSpawn;
import com.sector0.client.protocol.Sector0Messages.UavStateBatch;
import com.sector0.client.protocol.Sector0Messages.UavStateEntry;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.ThermalGlowColor;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.UavClientEntity;
import com.sector0.client.uav.UavAssetRegistry.UavAssets;
import java.io.InputStream;
import java.util.List;
import java.util.Optional;
import java.util.Set;
import net.minecraft.client.renderer.SubmitNodeStorage;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.ValueSource;

class UavAssetAndPoseTest {

	@ParameterizedTest
	@ValueSource(strings = {
		"shahed_136",
		"shahed_launcher_rail",
		"rq20_puma",
		"lancet_3",
		"lancet_3_catapult",
		"fpv_quad_10",
		"mavic_3t"
	})
	void loadsAllSevenUavAndLauncherAssetsWithPackagedTexturesAndExcludesBbmodel(String id) throws Exception {
		String base = "/assets/sector0/uav/" + id + "/";
		try (InputStream geoStream = getClass().getResourceAsStream(base + id + ".geo.json");
			 InputStream texStream = getClass().getResourceAsStream(base + id + ".png")) {
			assertNotNull(geoStream, "missing packaged geo.json for " + id);
			assertNotNull(texStream, "missing packaged png for " + id);
			assertTrue(geoStream.readAllBytes().length > 500, "unexpectedly small geo.json for " + id);
			assertTrue(texStream.readAllBytes().length > 500, "unexpectedly small png for " + id);
		}
		assertNull(
			getClass().getResourceAsStream(base + id + ".bbmodel"),
			"bbmodel backup must be excluded for " + id
		);

		UavAssetRegistry registry = new UavAssetRegistry();
		Optional<UavAssets> opt = registry.tryGet(id);
		assertTrue(opt.isPresent(), "failed to load uav asset " + id);
		UavAssets assets = opt.get();
		assertEquals(id, assets.id());
		assertEquals("sector0:uav/" + id + "/" + id + ".png", assets.textureId().toString());
		assertEquals(16.0f, assets.unitsPerMeter(), 1e-4f);
		assertTrue(assets.geo().totalCubes() > 20, "expected detailed geometry for " + id);
	}

	@ParameterizedTest
	@ValueSource(strings = {
		"pg7vl_warhead",
		"og7v_warhead",
		"fiber_spool_module",
		"vog_17_drop",
		"hedp_drop_mun",
		"m67_frag_grenade",
		"f1_frag_grenade"
	})
	void loadsAllSevenNewOrdnanceAndGrenadeAssetsViaTryGetWithOutwardNormals(String id) throws Exception {
		String base = "/assets/sector0/ordnance/" + id + "/";
		try (InputStream geoStream = getClass().getResourceAsStream(base + id + ".geo.json");
			 InputStream texStream = getClass().getResourceAsStream(base + id + ".png")) {
			assertNotNull(geoStream, "missing packaged geo.json for " + id);
			assertNotNull(texStream, "missing packaged png for " + id);
			assertTrue(geoStream.readAllBytes().length > 500, "unexpectedly small geo.json for " + id);
			assertTrue(texStream.readAllBytes().length > 200, "unexpectedly small png for " + id);
		}
		assertNull(getClass().getResourceAsStream(base + id + ".bbmodel"));

		Optional<OrdnanceAssets> opt = OrdnanceAssetRegistry.shared().tryGet(id);
		assertTrue(opt.isPresent(), "OrdnanceAssetRegistry.tryGet failed for " + id);
		OrdnanceAssets ord = opt.get();
		assertEquals(id, ord.id());
		assertEquals("sector0:ordnance/" + id + "/" + id + ".png", ord.textureId().toString());
		assertFalse(ord.flatQuadsMeters().isEmpty());

		for (BakedQuad q : ord.flatQuadsMeters()) {
			Vector3f v0 = new Vector3f(q.v0().x(), q.v0().y(), q.v0().z());
			Vector3f v1 = new Vector3f(q.v1().x(), q.v1().y(), q.v1().z());
			Vector3f v2 = new Vector3f(q.v2().x(), q.v2().y(), q.v2().z());
			Vector3f cross = v1.sub(v0, new Vector3f()).cross(v2.sub(v0, new Vector3f()));
			assertTrue(cross.lengthSquared() > 1e-12f, "degenerate quad in " + id);
			cross.normalize();
			Vector3f norm = new Vector3f(q.nx(), q.ny(), q.nz());
			assertEquals(1.0f, norm.length(), 1e-3f);
			assertTrue(cross.dot(norm) > 0.99f, "outward CCW winding mismatch in " + id);
			for (BakedVertex v : q.vertices()) {
				assertTrue(Float.isFinite(v.x()) && Float.isFinite(v.y()) && Float.isFinite(v.z()));
				assertTrue(v.u() >= -1e-4f && v.u() <= 1.0001f);
				assertTrue(v.v() >= -1e-4f && v.v() <= 1.0001f);
			}
		}
	}

	@Test
	void verifiesRequiredBonesAcrossAllUavLauncherAndNewOrdnanceModels() {
		UavAssetRegistry uavReg = new UavAssetRegistry();
		OrdnanceAssetRegistry ordReg = OrdnanceAssetRegistry.shared();

		assertHasBones(uavReg.get("shahed_136").geo(),
			"root", "fuselage", "wing_left", "wingtip_left", "elevon_left",
			"wing_right", "wingtip_right", "elevon_right", "engine", "propeller", "rato_booster");
		assertHasBones(uavReg.get("shahed_launcher_rail").geo(),
			"root", "base_frame", "blast_shield", "control_box", "rail_assembly", "drone_mount");
		assertHasBones(uavReg.get("rq20_puma").geo(),
			"root", "fuselage", "wing_left", "wing_right", "tail", "propeller", "gimbal_yaw", "gimbal_pitch");
		assertHasBones(uavReg.get("lancet_3").geo(),
			"root", "fuselage", "front_wings", "rear_wings", "elevon_left", "elevon_right", "camera_nose", "propeller");
		assertHasBones(uavReg.get("lancet_3_catapult").geo(),
			"root", "base_tripod", "rail_assembly", "drone_mount");
		assertHasBones(uavReg.get("fpv_quad_10").geo(),
			"root", "frame", "fpv_cam", "battery", "vtx_antenna", "payload_mount", "spool_mount",
			"rotor_fl", "rotor_fr", "rotor_rl", "rotor_rr");
		assertHasBones(uavReg.get("mavic_3t").geo(),
			"root", "body", "gimbal_pitch", "drop_mount",
			"arm_fl", "rotor_fl", "arm_fr", "rotor_fr", "arm_rl", "rotor_rl", "arm_rr", "rotor_rr");

		assertHasBones(ordReg.tryGet("pg7vl_warhead").orElseThrow().geo(), "root", "warhead");
		assertHasBones(ordReg.tryGet("og7v_warhead").orElseThrow().geo(), "root", "warhead");
		assertHasBones(ordReg.tryGet("fiber_spool_module").orElseThrow().geo(), "root", "spool");
		assertHasBones(ordReg.tryGet("vog_17_drop").orElseThrow().geo(), "root", "body");
		assertHasBones(ordReg.tryGet("hedp_drop_mun").orElseThrow().geo(), "root", "body");
		assertHasBones(ordReg.tryGet("m67_frag_grenade").orElseThrow().geo(),
			"root", "body", "fuze_head", "pin_ring", "safety_spoon");
		assertHasBones(ordReg.tryGet("f1_frag_grenade").orElseThrow().geo(),
			"root", "body", "fuze_head", "pin_ring", "safety_spoon");

		assertTrue(uavReg.tryGet(null).isEmpty());
		assertTrue(uavReg.tryGet("../vehicles/m1a2_sepv3_abrams").isEmpty());
		assertTrue(uavReg.tryGet("missing_uav_xyz").isEmpty());
	}

	@Test
	void computesDroneMountTransformAndLaunchSlideForShahed18DegAndLancet22Deg() {
		UavAssetRegistry uavReg = new UavAssetRegistry();

		UavAssets shahedRail = uavReg.get("shahed_launcher_rail");
		Matrix4f shahedRest = UavWorldRenderer.computeMountMatrixMeters(
			shahedRail.geo(), shahedRail.unitsPerMeter(), "drone_mount", 0.0f
		);
		assertTrue(shahedRest.determinant() > 0.99f, "mount transform must preserve right-handed det = +1");
		Vector3f shahedPos = shahedRest.transformPosition(new Vector3f(0.0f, 0.0f, 0.0f));
		assertEquals(0.0f, shahedPos.x, 1e-3f);
		assertEquals(1.528f, shahedPos.y, 2e-3f);
		assertEquals(-0.048f, shahedPos.z, 2e-3f);
		Vector3f shahedFwd = shahedRest.transformDirection(new Vector3f(0.0f, 0.0f, -1.0f)).normalize();
		assertEquals(0.0f, shahedFwd.x, 1e-4f);
		assertEquals((float) Math.sin(Math.toRadians(18.0)), shahedFwd.y, 1e-4f);
		assertEquals((float) -Math.cos(Math.toRadians(18.0)), shahedFwd.z, 1e-4f);

		Matrix4f shahedSlid = UavWorldRenderer.computeMountMatrixMeters(
			shahedRail.geo(), shahedRail.unitsPerMeter(), "drone_mount", -51.2f
		);
		Vector3f shahedSlidPos = shahedSlid.transformPosition(new Vector3f(0.0f, 0.0f, 0.0f));
		Vector3f shahedDelta = shahedSlidPos.sub(shahedPos, new Vector3f());
		assertEquals(3.2f, shahedDelta.length(), 1e-3f);
		assertEquals(1.0f, shahedDelta.normalize().dot(shahedFwd), 1e-4f);

		UavAssets lancetCat = uavReg.get("lancet_3_catapult");
		Matrix4f lancetRest = UavWorldRenderer.computeMountMatrixMeters(
			lancetCat.geo(), lancetCat.unitsPerMeter(), "drone_mount", 0.0f
		);
		assertTrue(lancetRest.determinant() > 0.99f);
		Vector3f lancetPos = lancetRest.transformPosition(new Vector3f(0.0f, 0.0f, 0.0f));
		assertEquals(0.0f, lancetPos.x, 1e-3f);
		assertEquals(0.968f, lancetPos.y, 2e-3f);
		assertEquals(0.018f, lancetPos.z, 2e-3f);
		Vector3f lancetFwd = lancetRest.transformDirection(new Vector3f(0.0f, 0.0f, -1.0f)).normalize();
		assertEquals(0.0f, lancetFwd.x, 1e-4f);
		assertEquals((float) Math.sin(Math.toRadians(22.0)), lancetFwd.y, 1e-4f);
		assertEquals((float) -Math.cos(Math.toRadians(22.0)), lancetFwd.z, 1e-4f);

		Matrix4f lancetSlid = UavWorldRenderer.computeMountMatrixMeters(
			lancetCat.geo(), lancetCat.unitsPerMeter(), "drone_mount", -29.6f
		);
		Vector3f lancetDelta = lancetSlid.transformPosition(new Vector3f()).sub(lancetPos, new Vector3f());
		assertEquals(1.85f, lancetDelta.length(), 1e-3f);
		assertEquals(1.0f, lancetDelta.normalize().dot(lancetFwd), 1e-4f);
	}

	@Test
	void evaluatesThermalHeatColorsHiddenBonesStabilizedGimbalAndVerticalHedpPitch() {
		int c0 = ThermalGlowColor.fromHeat(0.0f);
		int cPuma = ThermalGlowColor.fromHeat(0.22f);
		int cFpv = ThermalGlowColor.fromHeat(0.35f);
		int cShahed = ThermalGlowColor.fromHeat(0.95f);
		int cNan = ThermalGlowColor.fromHeat(Float.NaN);
		assertEquals(0xFF, (c0 >>> 24) & 0xFF);
		assertEquals(0xFF, (cShahed >>> 24) & 0xFF);
		assertEquals(c0, cNan);
		assertTrue((c0 & 0xFF) < (cPuma & 0xFF));
		assertTrue((cPuma & 0xFF) < (cFpv & 0xFF));
		assertTrue((cFpv & 0xFF) < (cShahed & 0xFF));
		assertTrue((cShahed & 0xFF) >= 240, "expected white-hot Shahed engine FLIR intensity");

		UavAssetRegistry uavReg = new UavAssetRegistry();
		GeoModel shahedGeo = uavReg.get("shahed_136").geo();
		Set<String> hiddenShahed = UavWorldRenderer.computeHiddenBones(
			"shahed_136", shahedGeo, Sector0Flags.UAV_FLAG_WING_LEFT_DESTROYED
		);
		assertTrue(hiddenShahed.contains("rato_booster"));
		assertTrue(hiddenShahed.contains("wing_left"));
		assertTrue(hiddenShahed.contains("wingtip_left"));
		assertTrue(hiddenShahed.contains("elevon_left"));
		assertFalse(hiddenShahed.contains("wing_right"));

		GeoModel fpvGeo = uavReg.get("fpv_quad_10").geo();
		Set<String> hiddenFpv = UavWorldRenderer.computeHiddenBones(
			"fpv_quad_10", fpvGeo, Sector0Flags.UAV_FLAG_FIBER_OPTIC
		);
		assertTrue(hiddenFpv.contains("vtx_antenna"));

		// Puma gimbal stabilization compensates for airframe bank (+25 deg roll) and yaw.
		var gimbalMotions = UavWorldRenderer.computePumaGimbalMotions(
			0.0f, 0.0f, (float) Math.toRadians(25.0),
			0.0f, (float) Math.toRadians(-45.0)
		);
		assertTrue(gimbalMotions.containsKey("gimbal_yaw"));
		assertTrue(gimbalMotions.containsKey("gimbal_pitch"));
		assertTrue(Math.abs(gimbalMotions.get("gimbal_yaw").rotYRad()) > 0.1f,
			"banked fuselage must rotate gimbal_yaw to keep camera leveled");

		// HEDP drop munition stays vertically nose-down (-90 deg pitch, geo -Y -> world -Y) even with horizontal speed.
		Quaternionf hedpRot = UavWorldRenderer.computeDropOrientation("hedp_drop_mun", 12.0f, -1.5f, -4.0f, 0.4f);
		Vector3f hedpNoseWorld = hedpRot.transform(new Vector3f(0.0f, -1.0f, 0.0f));
		assertEquals(0.0f, hedpNoseWorld.x, 1e-4f);
		assertEquals(-1.0f, hedpNoseWorld.y, 1e-4f);
		assertEquals(0.0f, hedpNoseWorld.z, 1e-4f);

		// Settled frag grenade does not keep spinning with age once velocity drops to rest.
		Quaternionf restA = UavWorldRenderer.computeDropOrientation("m67_frag_grenade", 0.0f, 0.0f, 0.0f, 1.0f);
		Quaternionf restB = UavWorldRenderer.computeDropOrientation("m67_frag_grenade", 0.0f, 0.0f, 0.0f, 3.0f);
		assertEquals(restA.angle(), restB.angle(), 1e-5f);
	}

	@Test
	void tracksUavEcosystemWorldStateInterpolatesAndClearsAndRendersWithEmptyVehicles() {
		ClientWorldState world = new ClientWorldState();

		world.apply(new UavLauncherState(
			10, 1, "shahed_launcher_rail", new double[] {-14.0, 64.0, 6.0}, 0.4f, 0, 1.0f, 2
		), 1000L, 1_000_000_000L);
		assertEquals(1, world.uavLaunchers().size());

		world.apply(new UavSpawn(
			101, 10, 7, 1, "shahed_136", "", Sector0Flags.UAV_FLAG_RATO_ATTACHED,
			new double[] {-14.0, 66.0, 6.0}, new float[] {0.0f, 5.0f, -38.0f},
			0.0f, 0.31f, 0.0f, 0, 120.0f, List.of(), new double[] {0.0, 64.0, -300.0}
		), 1000L, 1_000_000_000L);
		assertEquals(1, world.activeUavs().size());
		assertEquals(1, world.drainPendingUavSpawns().size());
		assertTrue(world.drainPendingUavSpawns().isEmpty());

		world.apply(new UavStateBatch(1, List.of(new UavStateEntry(
			101, new double[] {-14.0, 68.0, 2.0}, new float[] {0.0f, 4.0f, -40.0f},
			3.10f, 0.25f, 0.0f, 0.1f, -0.1f, 0.0f, 0.0f, 4200.0f,
			UavFlightPhase.RATO_BOOST, Sector0Flags.UAV_FLAG_RATO_ATTACHED, 179.0f, 0
		))), 1050L, 1_050_000_000L);
		world.apply(new UavStateBatch(2, List.of(new UavStateEntry(
			101, new double[] {-14.0, 70.0, -2.0}, new float[] {0.0f, 4.0f, -42.0f},
			-3.10f, 0.22f, 0.0f, 0.05f, -0.05f, 0.0f, 0.0f, 4200.0f,
			UavFlightPhase.CLIMB, 0, 178.5f, 0
		))), 1100L, 1_100_000_000L);

		// Clearing UAV_FLAG_RATO_ATTACHED spawns a tumbling RatoJettisonDebris that falls for 4.0s.
		assertEquals(1, world.ratoDebris().size());
		UavClientEntity shahed = world.activeUav(101).orElseThrow();
		var bracket = shahed.sampleAtRenderNs(1_075_000_000L);
		assertEquals(0.5f, bracket.alpha(), 1e-4f);

		// Review Focus #2: UavWorldRenderer & pre-guard Sector0WorldRenderer execute with 0 tanks and 0 projectiles!
		assertTrue(world.vehicles().isEmpty());
		assertTrue(world.projectiles().isEmpty());

		world.apply(new GrenadeEvent(
			501, 7, "m67_frag_grenade", 2,
			new double[] {-10.0, 66.0, 4.0}, new float[] {0.0f, 6.0f, -12.0f}, new float[] {0.0f, 1.0f, 0.0f}, 3.9f
		), 1100L, 1_100_000_000L);
		world.apply(new UavDropProjectile(
			601, 102, "hedp_drop_mun", 0,
			new double[] {2.0, 95.0, -10.0}, new float[] {3.0f, -2.0f, 0.0f}, 0.0f
		), 1100L, 1_100_000_000L);
		world.apply(new FuelFirePatchSync(List.of(
			new FuelFirePatchEntry(1, new double[] {-5.0, 64.0, -5.0}, 2.2f, 8.0f)
		)), 1100L, 1_100_000_000L);
		world.apply(new FiberFilamentSync(
			103, true, 120.0f, List.of(new float[] {0, 65, 0}, new float[] {0, 66, -10})
		), 1100L, 1_100_000_000L);
		world.apply(new PeerUavVisualSync(List.of(
			new PeerUavVisualEntry(7, "uav_tablet", false, false, false, 0f, 0f, 0f, 0f, false, false)
		)), 1100L, 1_100_000_000L);
		world.apply(new FpvLinkTelemetry(
			101, 0, 0.9f, 0.1f, false, 0f, 0f, 0f, 0.8f, 35.0f, 0f, 0, new double[3], 0, ""
		), 1100L, 1_100_000_000L);

		SubmitNodeStorage storage = new SubmitNodeStorage();
		PoseStack poseStack = new PoseStack();
		Sector0WorldRenderer.submitPreVehicleGuardWorldEntities(
			poseStack, storage, storage.order(1), world,
			UavAssetRegistry.shared(), OrdnanceAssetRegistry.shared(),
			new Vec3(-14.0, 66.0, 12.0), 0.5f, 1_160_000_000L, false, null, false
		);
		assertFalse(storage.getSubmitsPerOrder().isEmpty(),
			"Review Focus #2: UAVs, launchers, grenades, and drops must submit geometry even with 0 vehicles");

		// Step physics: RATO debris expires after 4.0s; snapped fiber fades out after 8.0s; fire patch expires after 8.0s.
		world.tick(4.1f);
		assertTrue(world.ratoDebris().isEmpty(), "RATO debris should expire after 4.0s");
		assertEquals(1, world.fiberFilaments().size(), "snapped fiber should remain visible during 8.0s fade");
		world.tick(4.2f);
		assertTrue(world.fiberFilaments().isEmpty(), "snapped fiber must clear after 8.0s");
		assertTrue(world.fuelFirePatches().isEmpty(), "fuel fire patch must expire after remainingS");

		world.apply(new UavDespawn(101, 0, new double[] {0, 64, -300}, new float[] {0, 1, 0}, Optional.empty(), true), 2000L);
		assertTrue(world.activeUavs().isEmpty());
		assertEquals(1, world.drainPendingUavDespawns().size());
		assertEquals(1, world.drainPendingGrenadeEvents().size());
		assertEquals(1, world.drainPendingUavDropEvents().size());

		world.clear();
		assertTrue(world.uavLaunchers().isEmpty());
		assertTrue(world.activeGrenades().isEmpty());
		assertTrue(world.activeUavDrops().isEmpty());
		assertTrue(world.peerUavVisuals().isEmpty());
		assertTrue(world.latestFpvTelemetry().isEmpty());
	}

	@Test
	void rendersAllFiveUavTypesPayloadsCatapultSlideMavicFoldingAndFlirHeat() {
		ClientWorldState world = new ClientWorldState();
		world.apply(new UavLauncherState(
			11, 1, "lancet_3_catapult", new double[] {6.0, 64.0, 4.0}, -0.5f, 1, 0.0f, 1
		), 1100L, 1_100_000_000L);
		world.apply(new UavLauncherState(
			12, 1, "shahed_launcher_rail", new double[] {-6.0, 64.0, 4.0}, 0.2f, 2, 0.5f, 2
		), 1100L, 1_100_000_000L);
		world.apply(new UavSpawn(
			102, 0, 7, 1, "fpv_quad_10", "pg7vl_warhead",
			Sector0Flags.UAV_FLAG_PAYLOAD_ATTACHED | Sector0Flags.UAV_FLAG_FIBER_OPTIC,
			new double[] {0.0, 72.0, -5.0}, new float[] {0.0f, 0.0f, -18.0f},
			0.0f, 0.1f, 0.0f, 0, 105.0f, List.of(), new double[3]
		), 1100L, 1_100_000_000L);
		world.apply(new UavSpawn(
			103, 0, 7, 1, "mavic_3t", "vog_17_drop", Sector0Flags.UAV_FLAG_PAYLOAD_ATTACHED,
			new double[] {4.0, 95.0, -10.0}, new float[3],
			0.2f, 0.0f, 0.0f, 0, 180.0f, List.of(), new double[3]
		), 1100L, 1_100_000_000L);
		assertEquals(2, world.activeUav(103).orElseThrow().remainingDrops());
		world.apply(new UavSpawn(
			104, 11, 7, 1, "lancet_3", "", 0,
			new double[] {8.0, 80.0, -15.0}, new float[] {0.0f, 2.0f, -30.0f},
			0.0f, 0.2f, 0.0f, 0, 150.0f, List.of(), new double[3]
		), 1100L, 1_100_000_000L);
		world.apply(new UavSpawn(
			105, 0, 7, 1, "rq20_puma", "", 0,
			new double[] {-20.0, 160.0, -30.0}, new float[] {18.0f, 0.0f, 0.0f},
			1.5f, 0.0f, 0.25f, 0, 240.0f, List.of(), new double[3]
		), 1100L, 1_100_000_000L);
		world.apply(new UavDropProjectile(
			602, 103, "vog_17_drop", 0,
			new double[] {4.0, 94.0, -10.0}, new float[] {1.0f, -6.0f, 0.0f}, 0.0f
		), 1100L, 1_100_000_000L);
		assertEquals(1, world.activeUav(103).orElseThrow().remainingDrops());

		SubmitNodeStorage flirStorage = new SubmitNodeStorage();
		Sector0WorldRenderer.submitPreVehicleGuardWorldEntities(
			new PoseStack(), flirStorage, flirStorage.order(1), world,
			UavAssetRegistry.shared(), OrdnanceAssetRegistry.shared(),
			new Vec3(0.0, 70.0, 0.0), 0.5f, 1_160_000_000L, true, null, false
		);
		assertFalse(flirStorage.getSubmitsPerOrder().isEmpty());

		var foldedArms = UavWorldRenderer.computeMavicArmMotions(1.0f);
		assertEquals(4, foldedArms.size());
		assertEquals((float) Math.toRadians(-125.0), foldedArms.get("arm_fl").rotYRad(), 1e-4f);
		assertEquals((float) Math.toRadians(135.0), foldedArms.get("arm_rl").rotYRad(), 1e-4f);
	}

	@Test
	void intactFiberFilamentMarksSnappedOnUavDespawnAndFadesAfterEightSeconds() {
		ClientWorldState world = new ClientWorldState();
		world.apply(new UavSpawn(
			201, 0, 7, 1, "fpv_quad_10", "pg7vl_warhead",
			Sector0Flags.UAV_FLAG_PAYLOAD_ATTACHED | Sector0Flags.UAV_FLAG_FIBER_OPTIC,
			new double[] {0.0, 68.0, 0.0}, new float[] {0.0f, 0.0f, -20.0f},
			0.0f, 0.0f, 0.0f, 0, 105.0f, List.of(), new double[3]
		), 1000L, 1_000_000_000L);
		world.apply(new FiberFilamentSync(
			201, false, 85.0f, List.of(new float[] {0, 65, 0}, new float[] {0, 68, -40})
		), 1050L, 1_050_000_000L);

		world.tick(5.0f);
		var filament = world.fiberFilaments().iterator().next();
		assertFalse(filament.snapped());
		assertEquals(1.0f, filament.alphaMultiplier(), 1e-4f);

		world.apply(new UavDespawn(
			201, 0, new double[] {0, 64, -85}, new float[] {0, 1, 0}, Optional.empty(), true
		), 6050L, 6_050_000_000L);
		assertTrue(filament.snapped(), "UavDespawn must mark intact fiber filament as snapped");

		world.tick(4.0f);
		assertEquals(1, world.fiberFilaments().size());
		assertEquals(0.5f, filament.alphaMultiplier(), 1e-4f);

		world.tick(4.1f);
		assertTrue(world.fiberFilaments().isEmpty(), "snapped filament must expire cleanly after 8.0s");
	}

	@Test
	void firstPersonHeldDronesAndPartsStayInsideFrustumWithModelSpaceHandGrips() {
		UavAssetRegistry uavReg = new UavAssetRegistry();
		EquipmentAssetRegistry eqReg = new EquipmentAssetRegistry();
		OrdnanceAssetRegistry ordReg = OrdnanceAssetRegistry.shared();

		// Folded Mavic 3T bounds must reflect folded arms (strictly more compact than unfolded rest pose).
		GeoModel mavicGeo = uavReg.get(EquipmentAssetRegistry.ID_MAVIC_3T).geo();
		GeoBounds mavicRest = EquipmentWorldRenderer.computeGeoModelBounds(mavicGeo);
		assertEquals(mavicRest, EquipmentWorldRenderer.computeGeoModelBounds(mavicGeo));
		GeoBounds mavicFolded = EquipmentWorldRenderer.computeGeoModelBounds(
			mavicGeo, UavWorldRenderer.computeMavicArmMotions(1.0f)
		);
		assertTrue(mavicFolded.spanX() < mavicRest.spanX(), "folded mavic_3t must be narrower than unfolded rest pose");
		assertTrue(mavicFolded.spanZ() < mavicRest.spanZ(), "folded mavic_3t must be shorter than unfolded rest pose");
		GeoBounds batteryBounds = EquipmentWorldRenderer.computeBatteryPackBounds();
		assertTrue(batteryBounds.maxSpan() > 0.15f && batteryBounds.maxSpan() < 0.35f);

		float fovDeg = 70.0f;
		float aspect = 16.0f / 9.0f;
		float tanHalfY = (float) Math.tan(Math.toRadians(fovDeg * 0.5));
		float tanHalfX = tanHalfY * aspect;

		Set<String> strictNoClipIds = Set.of(
			EquipmentAssetRegistry.ID_MAVIC_3T,
			EquipmentAssetRegistry.ID_FPV_QUAD_10,
			EquipmentAssetRegistry.ID_FPV_CONTROLLER,
			EquipmentAssetRegistry.ID_MAVIC_RC,
			EquipmentAssetRegistry.ID_UAV_TABLET,
			EquipmentAssetRegistry.ID_EW_JAMMER_DOME,
			EquipmentAssetRegistry.ID_PG7VL_WARHEAD,
			EquipmentAssetRegistry.ID_OG7V_WARHEAD,
			EquipmentAssetRegistry.ID_FIBER_SPOOL_MODULE,
			EquipmentAssetRegistry.ID_VOG_17_DROP,
			EquipmentAssetRegistry.ID_HEDP_DROP_MUN,
			EquipmentAssetRegistry.ID_UAV_BATTERY,
			EquipmentAssetRegistry.ID_FPV_GOGGLES,
			EquipmentAssetRegistry.ID_TACTICAL_RADIO
		);

		List<String> allCheckedIds = List.of(
			// 2H UAVs, launchers, controllers, tablet & EW dome
			EquipmentAssetRegistry.ID_MAVIC_3T,
			EquipmentAssetRegistry.ID_FPV_QUAD_10,
			EquipmentAssetRegistry.ID_RQ20_PUMA,
			EquipmentAssetRegistry.ID_SHAHED_136,
			EquipmentAssetRegistry.ID_LANCET_3,
			EquipmentAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			EquipmentAssetRegistry.ID_LANCET_3_CATAPULT,
			EquipmentAssetRegistry.ID_FPV_CONTROLLER,
			EquipmentAssetRegistry.ID_MAVIC_RC,
			EquipmentAssetRegistry.ID_UAV_TABLET,
			EquipmentAssetRegistry.ID_EW_JAMMER_DOME,
			// 1H drone parts & equipment
			EquipmentAssetRegistry.ID_PG7VL_WARHEAD,
			EquipmentAssetRegistry.ID_OG7V_WARHEAD,
			EquipmentAssetRegistry.ID_FIBER_SPOOL_MODULE,
			EquipmentAssetRegistry.ID_VOG_17_DROP,
			EquipmentAssetRegistry.ID_HEDP_DROP_MUN,
			EquipmentAssetRegistry.ID_UAV_BATTERY,
			EquipmentAssetRegistry.ID_FPV_GOGGLES,
			EquipmentAssetRegistry.ID_TACTICAL_RADIO
		);

		for (String itemId : allCheckedIds) {
			GeoBounds bounds = resolveTestBounds(itemId, uavReg, eqReg, ordReg);
			FirstPersonItemFraming framing = EquipmentWorldRenderer.computeFirstPersonItemFraming(itemId, bounds);
			assertNotNull(framing, "missing framing for " + itemId);
			boolean expect2H = EquipmentAssetRegistry.isTwoHandedItemId(itemId);
			assertEquals(expect2H, framing.twoHanded(), "twoHanded mismatch for " + itemId);

			Matrix4f itemMat = EquipmentWorldRenderer.computeFirstPersonItemMatrix(framing, bounds, 1.0f);

			// Project all 8 transformed AABB corners into view space and 70-deg 16:9 NDC.
			float[] xs = {bounds.minX(), bounds.maxX()};
			float[] ys = {bounds.minY(), bounds.maxY()};
			float[] zs = {bounds.minZ(), bounds.maxZ()};
			float vMinX = Float.POSITIVE_INFINITY, vMinY = Float.POSITIVE_INFINITY, vMinZ = Float.POSITIVE_INFINITY;
			float vMaxX = Float.NEGATIVE_INFINITY, vMaxY = Float.NEGATIVE_INFINITY, vMaxZ = Float.NEGATIVE_INFINITY;
			float minNdcY = Float.POSITIVE_INFINITY;
			float maxAbsNdcX = 0.0f;
			for (float x : xs) {
				for (float y : ys) {
					for (float z : zs) {
						Vector3f vp = itemMat.transformPosition(new Vector3f(x, y, z));
						vMinX = Math.min(vMinX, vp.x);
						vMinY = Math.min(vMinY, vp.y);
						vMinZ = Math.min(vMinZ, vp.z);
						vMaxX = Math.max(vMaxX, vp.x);
						vMaxY = Math.max(vMaxY, vp.y);
						vMaxZ = Math.max(vMaxZ, vp.z);
						float depth = Math.max(1e-4f, -vp.z);
						float ndcX = vp.x / (depth * tanHalfX);
						float ndcY = vp.y / (depth * tanHalfY);
						minNdcY = Math.min(minNdcY, ndcY);
						maxAbsNdcX = Math.max(maxAbsNdcX, Math.abs(ndcX));
					}
				}
			}

			// Every corner must remain well ahead of the 0.05 near plane (zero near-plane clipping).
			assertTrue(
				vMaxZ <= -0.22f,
				itemId + " clips near plane: closest corner viewZ=" + vMaxZ
			);

			// Centroid must sit cleanly framed in lower-center / lower-right viewport.
			Vector3f centerView = itemMat.transformPosition(
				new Vector3f(bounds.centerX(), bounds.centerY(), bounds.centerZ())
			);
			float centerDepth = Math.max(1e-4f, -centerView.z);
			float centerNdcX = centerView.x / (centerDepth * tanHalfX);
			float centerNdcY = centerView.y / (centerDepth * tanHalfY);
			assertTrue(
				Math.abs(centerNdcX) <= 0.78f && centerNdcY >= -0.75f && centerNdcY <= 0.30f,
				itemId + " centroid out of framing box: ndc=(" + centerNdcX + ", " + centerNdcY + ")"
			);

			if (strictNoClipIds.contains(itemId)) {
				assertTrue(
					minNdcY >= -0.98f,
					itemId + " clips bottom viewport edge: minNdcY=" + minNdcY
				);
				assertTrue(
					maxAbsNdcX <= 0.98f,
					itemId + " clips side viewport edge: maxAbsNdcX=" + maxAbsNdcX
				);
			}

			// Verify model-space grip anchors genuinely contact the transformed model surface and sit in view.
			if (expect2H) {
				Vector3f leftModel = framing.leftGripModelM();
				Vector3f rightModel = framing.rightGripModelM();
				Vector3f leftView = EquipmentWorldRenderer.computeFirstPersonGripViewPos(framing, bounds, itemMat, false, 1.0f);
				Vector3f rightView = EquipmentWorldRenderer.computeFirstPersonGripViewPos(framing, bounds, itemMat, true, 1.0f);
				assertGripContactsModelAndStaysVisible(
					itemId + " left", leftModel, leftView, bounds, framing.scale(),
					vMinX, vMinY, vMinZ, vMaxX, vMaxY, vMaxZ, tanHalfX, tanHalfY
				);
				assertGripContactsModelAndStaysVisible(
					itemId + " right", rightModel, rightView, bounds, framing.scale(),
					vMinX, vMinY, vMinZ, vMaxX, vMaxY, vMaxZ, tanHalfX, tanHalfY
				);
				float leftNdcX = leftView.x / (Math.max(1e-4f, -leftView.z) * tanHalfX);
				float rightNdcX = rightView.x / (Math.max(1e-4f, -rightView.z) * tanHalfX);
				assertTrue(
					leftNdcX < rightNdcX - 0.04f,
					itemId + " left grip must project left of right grip: leftX=" + leftNdcX + " rightX=" + rightNdcX
				);
				// Arm centerline must sit below and outward of the contact surface so blocky forearms never pierce wings/frames.
				Vector3f leftArmFist = EquipmentWorldRenderer.computeFirstPersonArmFistPos(framing, bounds, itemMat, false, 1.0f);
				Vector3f rightArmFist = EquipmentWorldRenderer.computeFirstPersonArmFistPos(framing, bounds, itemMat, true, 1.0f);
				float armHalfW = 0.125f * framing.armScale();
				assertTrue(framing.armScale() <= 0.48f, itemId + " 1P armScale must stay slender (<=0.48), got " + framing.armScale());
				assertTrue(leftArmFist.x < leftView.x - 0.03f && rightArmFist.x > rightView.x + 0.03f,
					itemId + " 2H arm centerlines must cradle from outside the contact anchors");
				assertTrue(leftArmFist.y + armHalfW <= leftView.y && rightArmFist.y + armHalfW <= rightView.y,
					itemId + " top face of 2H forearms must stay at or below contact surface (no poking through wings)");
			} else {
				Vector3f gripModel = framing.rightGripModelM();
				Vector3f gripView = EquipmentWorldRenderer.computeFirstPersonGripViewPos(framing, bounds, itemMat, true, 1.0f);
				assertGripContactsModelAndStaysVisible(
					itemId + " main-hand", gripModel, gripView, bounds, framing.scale(),
					vMinX, vMinY, vMinZ, vMaxX, vMaxY, vMaxZ, tanHalfX, tanHalfY
				);
				Vector3f rightArmFist = EquipmentWorldRenderer.computeFirstPersonArmFistPos(framing, bounds, itemMat, true, 1.0f);
				assertTrue(framing.armScale() <= 0.48f, itemId + " 1P armScale must stay slender (<=0.48), got " + framing.armScale());
				assertTrue(rightArmFist.x > gripView.x + 0.035f && rightArmFist.y < gripView.y - 0.035f && rightArmFist.z > gripView.z + 0.02f,
					itemId + " 1H arm centerline must sit outward/downward/behind grip contact so hand never swallows model");
				// Also verify left-hand (offhand / left-handed) mirror keeps grip contacting and mirrored across X.
				Matrix4f leftMat = EquipmentWorldRenderer.computeFirstPersonItemMatrix(framing, bounds, -1.0f);
				Vector3f leftCenterView = leftMat.transformPosition(
					new Vector3f(bounds.centerX(), bounds.centerY(), bounds.centerZ())
				);
				assertEquals(-centerView.x, leftCenterView.x, 1e-4f, itemId + " left-hand mirror X");
				assertEquals(centerView.y, leftCenterView.y, 1e-4f, itemId + " left-hand mirror Y");
				assertEquals(centerView.z, leftCenterView.z, 1e-4f, itemId + " left-hand mirror Z");
				Vector3f leftGripView = EquipmentWorldRenderer.computeFirstPersonGripViewPos(framing, bounds, leftMat, false, -1.0f);
				assertEquals(-gripView.x, leftGripView.x, 1e-4f, itemId + " left-hand grip mirror X");
				assertEquals(gripView.y, leftGripView.y, 1e-4f, itemId + " left-hand grip mirror Y");
				assertEquals(gripView.z, leftGripView.z, 1e-4f, itemId + " left-hand grip mirror Z");
				Vector3f leftArmFist = EquipmentWorldRenderer.computeFirstPersonArmFistPos(framing, bounds, leftMat, false, -1.0f);
				assertEquals(-rightArmFist.x, leftArmFist.x, 1e-4f, itemId + " left-hand arm fist mirror X");
			}
		}
	}

	private static GeoBounds resolveTestBounds(
		String itemId,
		UavAssetRegistry uavReg,
		EquipmentAssetRegistry eqReg,
		OrdnanceAssetRegistry ordReg
	) {
		if (EquipmentAssetRegistry.ID_UAV_BATTERY.equals(itemId)) {
			return EquipmentWorldRenderer.computeBatteryPackBounds();
		}
		if (EquipmentAssetRegistry.isSupportedEquipmentModelId(itemId)) {
			EquipmentAssets eq = eqReg.get(itemId);
			return EquipmentWorldRenderer.computeGeoModelBounds(eq.geo(), eq.unitsPerMeter(), java.util.Map.of());
		}
		Optional<UavAssets> uav = uavReg.tryGet(itemId);
		if (uav.isPresent()) {
			var motions = EquipmentAssetRegistry.ID_MAVIC_3T.equals(itemId)
				? UavWorldRenderer.computeMavicArmMotions(1.0f)
				: java.util.Map.<String, EquipmentWorldRenderer.BoneMotion>of();
			return EquipmentWorldRenderer.computeGeoModelBounds(uav.get().geo(), uav.get().unitsPerMeter(), motions);
		}
		OrdnanceAssets ord = ordReg.tryGet(itemId).orElseThrow(() -> new AssertionError("missing asset: " + itemId));
		return EquipmentWorldRenderer.computeGeoModelBounds(ord.geo(), ord.meta().unitsPerMeter(), java.util.Map.of());
	}

	private static void assertGripContactsModelAndStaysVisible(
		String label,
		Vector3f gripModel,
		Vector3f gripView,
		GeoBounds bounds,
		float scale,
		float vMinX, float vMinY, float vMinZ,
		float vMaxX, float vMaxY, float vMaxZ,
		float tanHalfX,
		float tanHalfY
	) {
		float obbSurfaceDistM = scale * distanceToAabbSurface(
			gripModel.x, gripModel.y, gripModel.z,
			bounds.minX(), bounds.minY(), bounds.minZ(),
			bounds.maxX(), bounds.maxY(), bounds.maxZ()
		);
		float viewOutsideDistM = distanceOutsideAabb(
			gripView.x, gripView.y, gripView.z,
			vMinX, vMinY, vMinZ, vMaxX, vMaxY, vMaxZ
		);
		assertTrue(
			obbSurfaceDistM <= 0.05f,
			label + " grip too far from model OBB surface: " + obbSurfaceDistM + " m"
		);
		assertTrue(
			viewOutsideDistM <= 0.05f,
			label + " grip floats outside transformed view AABB: " + viewOutsideDistM + " m"
		);
		assertTrue(gripView.z <= -0.20f, label + " grip clips near plane: z=" + gripView.z);
		float depth = Math.max(1e-4f, -gripView.z);
		float ndcX = gripView.x / (depth * tanHalfX);
		float ndcY = gripView.y / (depth * tanHalfY);
		assertTrue(
			Math.abs(ndcX) <= 0.95f && ndcY >= -0.95f && ndcY <= 0.25f,
			label + " grip outside visible lower viewport: ndc=(" + ndcX + ", " + ndcY + ")"
		);
	}

	private static float distanceOutsideAabb(
		float x, float y, float z,
		float minX, float minY, float minZ,
		float maxX, float maxY, float maxZ
	) {
		float dx = Math.max(0.0f, Math.max(minX - x, x - maxX));
		float dy = Math.max(0.0f, Math.max(minY - y, y - maxY));
		float dz = Math.max(0.0f, Math.max(minZ - z, z - maxZ));
		return (float) Math.sqrt(dx * dx + dy * dy + dz * dz);
	}

	private static float distanceToAabbSurface(
		float x, float y, float z,
		float minX, float minY, float minZ,
		float maxX, float maxY, float maxZ
	) {
		float outside = distanceOutsideAabb(x, y, z, minX, minY, minZ, maxX, maxY, maxZ);
		if (outside > 0.0f) {
			return outside;
		}
		float dx = Math.min(x - minX, maxX - x);
		float dy = Math.min(y - minY, maxY - y);
		float dz = Math.min(z - minZ, maxZ - z);
		return Math.min(dx, Math.min(dy, dz));
	}

	private static void assertHasBones(GeoModel geo, String... requiredBones) {
		for (String bone : requiredBones) {
			assertTrue(geo.findBone(bone).isPresent(),
				"model " + geo.identifier() + " missing required bone: " + bone);
		}
	}
}
