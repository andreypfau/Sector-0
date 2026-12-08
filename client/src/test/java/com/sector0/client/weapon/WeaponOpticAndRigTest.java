package com.sector0.client.weapon;

import static org.junit.jupiter.api.Assertions.*;

import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.protocol.Sector0Messages.WeaponStateSync;
import com.sector0.client.weapon.WeaponAssetRegistry.WeaponModelAssets;
import com.sector0.client.weapon.WeaponOpticReticleRenderer.EyeReliefShadowParams;
import com.sector0.client.weapon.WeaponOpticReticleRenderer.OcularPlaneBasis;
import com.sector0.client.weapon.WeaponSpecLoader.AttachmentDef;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import java.util.List;
import net.minecraft.resources.Identifier;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

final class WeaponOpticAndRigTest {
	@Test
	void javaCatalogMatchesRustOpticOcularMetadataAndNonFullscreenZoom() {
		WeaponCatalog cat = WeaponSpecLoader.loadDefaultCatalog();

		AttachmentDef kashtan = cat.attachment("optic_1p78_kashtan").orElseThrow();
		assertEquals(0.42f, cat.adsFovMult("optic_1p78_kashtan", false), 1e-4f);
		assertEquals(0.72f, kashtan.ocularLensRadiusU(), 1e-4f);
		assertEquals(0.145f, kashtan.adsEyeReliefZM(), 1e-4f);

		AttachmentDef acog = cat.attachment("optic_acog_ta31").orElseThrow();
		assertEquals(0.30f, cat.adsFovMult("optic_acog_ta31", false), 1e-4f);
		assertEquals(0.88f, cat.adsFovMult("optic_acog_ta31", true), 1e-4f);
		assertEquals(0.68f, acog.ocularLensRadiusU(), 1e-4f);
		assertEquals(0.140f, acog.adsEyeReliefZM(), 1e-4f);

		AttachmentDef valday = cat.attachment("optic_1p87").orElseThrow();
		assertEquals(0.85f, cat.adsFovMult("optic_1p87", false), 1e-4f);
		assertEquals(0.52f, valday.ocularLensRadiusU(), 1e-4f);
		assertEquals(0.215f, valday.adsEyeReliefZM(), 1e-4f);

		AttachmentDef eotech = cat.attachment("optic_eotech_exps3").orElseThrow();
		assertEquals(0.85f, cat.adsFovMult("optic_eotech_exps3", false), 1e-4f);
		assertEquals(0.58f, eotech.ocularLensRadiusU(), 1e-4f);
		assertEquals(0.215f, eotech.adsEyeReliefZM(), 1e-4f);
	}

	@Test
	void magnifiedOcularNeverHides3DWeaponAndActivatesSmoothly() {
		assertFalse(WeaponOpticReticleRenderer.isMagnifiedScopeOverlayActive("optic_acog_ta31", false, 1.0f, false));
		assertFalse(WeaponOpticReticleRenderer.isMagnifiedScopeOverlayActive("optic_1p78_kashtan", false, 0.90f, false));

		assertTrue(WeaponOpticReticleRenderer.isMagnifiedOcular3DActive("optic_acog_ta31", false, 0.85f, false));
		assertTrue(WeaponOpticReticleRenderer.isMagnifiedOcular3DActive("optic_1p78_kashtan", false, 0.25f, false));
		assertFalse(WeaponOpticReticleRenderer.isMagnifiedOcular3DActive("optic_1p78_kashtan", false, 0.10f, false));
		assertFalse(WeaponOpticReticleRenderer.isMagnifiedOcular3DActive("optic_acog_ta31", false, 1.0f, true));
		assertFalse(WeaponOpticReticleRenderer.isMagnifiedOcular3DActive("optic_1p87", false, 1.0f, false));
	}

	@Test
	void eyeReliefShadowClampsGracefullyAndGuardsNonFinite() {
		float lensR = 0.025f;
		EyeReliefShadowParams settled = WeaponOpticReticleRenderer.computeEyeReliefShadowOffset(
			0.0f, 0.0f, 0.0f, 0.0f, 1.0f, lensR
		);
		assertTrue(Float.isFinite(settled.offXM()) && Float.isFinite(settled.offYM()));
		assertTrue(Float.isFinite(settled.innerClearRadiusM()) && Float.isFinite(settled.alpha01()));
		assertTrue(settled.innerClearRadiusM() >= lensR * 0.92f,
			"settled full ADS must expose full readable aperture, got " + settled.innerClearRadiusM());
		assertEquals(0.0f, settled.offXM(), 1e-5f);
		assertEquals(0.0f, settled.offYM(), 1e-5f);

		EyeReliefShadowParams extreme = WeaponOpticReticleRenderer.computeEyeReliefShadowOffset(
			50.0f, -50.0f, 50.0f, 50.0f, 1.0f, lensR
		);
		assertTrue(Float.isFinite(extreme.offXM()) && Float.isFinite(extreme.offYM()));
		float mag = (float) Math.hypot(extreme.offXM(), extreme.offYM());
		assertTrue(mag <= lensR * 0.65f + 1e-5f,
			"extreme recoil/lag must clamp eye-relief offset <= 0.65 * lensR, got " + mag);
		assertTrue(extreme.innerClearRadiusM() >= lensR * 0.35f,
			"extreme recoil must never permanently collapse eye box to zero");

		EyeReliefShadowParams nonFinite = WeaponOpticReticleRenderer.computeEyeReliefShadowOffset(
			Float.NaN, Float.POSITIVE_INFINITY, Float.NEGATIVE_INFINITY, Float.NaN, Float.NaN, lensR
		);
		assertTrue(Float.isFinite(nonFinite.offXM()) && Float.isFinite(nonFinite.offYM()));
		assertTrue(Float.isFinite(nonFinite.innerClearRadiusM()) && Float.isFinite(nonFinite.alpha01()));
	}

	@Test
	void acogBackupIronsDisablesMagnifiedOcularAndUsesBackupAnchor() {
		assertFalse(WeaponOpticReticleRenderer.isMagnifiedOcular3DActive("optic_acog_ta31", true, 1.0f, false));

		WeaponCatalog cat = WeaponSpecLoader.loadDefaultCatalog();
		AttachmentDef acogDef = cat.attachment("optic_acog_ta31").orElseThrow();
		WeaponModelAssets rifle = dummyAssets("ak12_2023", List.of(
			dummyBone("root", null, 0, 0, 0),
			dummyBone("slot_optic", "root", 0, 3.10f, -1.5f)
		));
		WeaponModelAssets acog = dummyAssets("optic_acog_ta31", List.of(
			dummyBone("root", null, 0, 0, 0),
			dummyBone("eye_anchor", "root", 0, 1.42f, 1.40f),
			dummyBone("backup_eye_anchor", "root", 0, 2.25f, 1.10f)
		));

		Vector3f mainAds = WeaponWorldRenderer.resolveAdsEyeTransformMeters(rifle, acog, acogDef, false);
		Vector3f backupAds = WeaponWorldRenderer.resolveAdsEyeTransformMeters(rifle, acog, acogDef, true);

		assertTrue(mainAds.isFinite() && backupAds.isFinite());
		// adsY = -eyeLocalY, so higher backup_eye_anchor shifts weapon lower (more negative Y)
		assertTrue(backupAds.y < mainAds.y - 0.015f,
			"backup_eye_anchor above eye_anchor must align weapon lower for top irons: main=" + mainAds + " backup=" + backupAds);
		// backup 1x irons sits further forward from camera (-Z more negative) than tight magnified ocular eye relief
		assertTrue(backupAds.z < mainAds.z - 0.03f,
			"backup 1x irons must use wider Z eye relief than 4x ocular: main=" + mainAds + " backup=" + backupAds);
	}

	@Test
	void adsEyeResolverFallsBackCleanlyWithoutOpticOrMissingBones() {
		WeaponCatalog cat = WeaponSpecLoader.loadDefaultCatalog();
		AttachmentDef acogDef = cat.attachment("optic_acog_ta31").orElseThrow();
		WeaponModelAssets rifle = dummyAssets("ak12_2023", List.of(
			dummyBone("root", null, 0, 0, 0)
		));
		WeaponModelAssets missingOpticBones = dummyAssets("optic_empty", List.of(
			dummyBone("root", null, 0, 0, 0)
		));

		Vector3f ironsOnly = WeaponWorldRenderer.resolveAdsEyeTransformMeters(rifle, null, null, false);
		Vector3f missingBones = WeaponWorldRenderer.resolveAdsEyeTransformMeters(rifle, missingOpticBones, acogDef, false);

		assertTrue(ironsOnly.isFinite() && ironsOnly.y < -0.05f && ironsOnly.z < -0.10f);
		assertTrue(missingBones.isFinite() && missingBones.y < -0.05f && missingBones.z < -0.10f);
	}

	@Test
	void ocularBasisStaysRightHandedAndFrontFacingUnderMirrorScale() {
		// Exact mirrorScale transform (det < 0: X mirrored) placed 0.15 m in front of eye along -Z
		Matrix4f mirroredViewFromLens = new Matrix4f()
			.translation(0.0f, 0.0f, -0.15f)
			.scale(-0.035f, 0.035f, 0.035f);
		OcularPlaneBasis basis = WeaponOpticReticleRenderer.resolveViewFacingOcularBasis(mirroredViewFromLens);
		assertNotNull(basis);
		// rightV MUST point screen-RIGHT (+X), never mirrored to -X!
		assertTrue(basis.rightV().x > 0.99f, "rightV must point screen-right (+X) under mirrorScale, got " + basis.rightV());
		assertTrue(basis.upV().y > 0.99f, "upV must point screen-up (+Y), got " + basis.upV());
		assertTrue(basis.backV().z > 0.99f, "backV must face camera (+Z), got " + basis.backV());
		// Cross product rightV x upV must point toward camera (+backV) so CCW quads are NEVER back-face culled!
		Vector3f windingNormal = new Vector3f(basis.rightV()).cross(basis.upV());
		assertTrue(windingNormal.dot(basis.backV()) > 0.99f,
			"reticle & eye-relief winding must be CCW front-facing toward eye, dot=" + windingNormal.dot(basis.backV()));
	}

	@Test
	void swappingOpticResetsBackupIronsAndNonBackupScopeIgnoresFlag() {
		// 1P78 has no backup irons, so even a stale backupIronsActive=true must NEVER disable its 3D ocular scope
		assertTrue(WeaponOpticReticleRenderer.isMagnifiedOcular3DActive("optic_1p78_kashtan", true, 0.90f, false));
		assertFalse(WeaponOpticReticleRenderer.isMagnifiedOcular3DActive("optic_acog_ta31", true, 0.90f, false));

		WeaponClientState ws = new WeaponClientState();
		WeaponStateSync acogSync = new WeaponStateSync(
			"ak12_2023", 1, "mag_ak12_30", 30, 30, 0, 0, false, 0, 0, 0,
			List.of("optic_acog_ta31", "", "", "", "mag_ak12_30"), 0
		);
		ws.onWeaponStateSync(acogSync, 1000L);
		ws.toggleBackupIrons();
		assertTrue(ws.isBackupIronsActive());

		// Swapping optic slot from ACOG -> 1P78 via C customize sync must reset backupIronsActive!
		WeaponStateSync kashtanSync = new WeaponStateSync(
			"ak12_2023", 1, "mag_ak12_30", 30, 30, 0, 0, false, 0, 0, 0,
			List.of("optic_1p78_kashtan", "", "", "", "mag_ak12_30"), 0
		);
		ws.onWeaponStateSync(kashtanSync, 1200L);
		assertFalse(ws.isBackupIronsActive(), "swapping optic in customize mode must clear backupIronsActive");
	}

	@Test
	void canonicalRifleSkeletonHasAllRequiredBonesAndTacDetailBudget() {
		WeaponAssetRegistry reg = new WeaponAssetRegistry();
		List<String> weaponBodyChildren = List.of(
			"receiver", "top_cover", "handguard", "barrel_assembly", "stock", "pistol_grip",
			"irons_front", "irons_rear", "bolt_carrier", "charging_handle", "trigger",
			"fire_selector", "mag_release", "bullet_chamber", "muzzle_point", "eject_port",
			"hand_right_ik", "hand_left_ik", "slot_optic", "slot_muzzle",
			"slot_underbarrel", "slot_tactical_side", "slot_mag", "slot_mag_extra"
		);

		for (String rifleId : List.of("ak12_2023", "m4a1_block2")) {
			WeaponModelAssets assets = reg.tryGetWeapon(rifleId).orElseThrow(() -> new AssertionError("missing " + rifleId));
			GeoModel geo = assets.geo();
			int cubes = geo.totalCubes();
			assertTrue(cubes >= 450 && cubes <= 650,
				rifleId + " cube count must be in [450, 650], got " + cubes);

			assertBoneParent(geo, rifleId, "root", null);
			assertBoneParent(geo, rifleId, "camera", "root");
			assertBoneParent(geo, rifleId, "right_arm_root", "root");
			assertBoneParent(geo, rifleId, "right_forearm", "right_arm_root");
			assertBoneParent(geo, rifleId, "left_arm_root", "root");
			assertBoneParent(geo, rifleId, "left_forearm", "left_arm_root");
			assertBoneParent(geo, rifleId, "weapon_root", "root");
			assertBoneParent(geo, rifleId, "weapon_body", "weapon_root");
			for (String child : weaponBodyChildren) {
				assertBoneParent(geo, rifleId, child, "weapon_body");
			}
			if ("m4a1_block2".equals(rifleId)) {
				assertBoneParent(geo, rifleId, "bolt_catch", "weapon_body");
				assertBoneParent(geo, rifleId, "eject_port_flap", "weapon_body");
			}

			GeoBone slotOptic = geo.findBone("slot_optic").orElseThrow();
			float[] opticPivot = slotOptic.pivot();
			assertEquals(0.0f, opticPivot[0], 1e-3f, rifleId + " slot_optic must be centered on x=0");
			assertTrue(opticPivot[1] > 2.5f, rifleId + " slot_optic must sit above top rail (y > 2.5), got " + opticPivot[1]);

			for (GeoBone bone : geo.bones()) {
				for (float p : bone.pivot()) {
					assertTrue(Float.isFinite(p), rifleId + "." + bone.name() + " has non-finite pivot");
				}
				for (BakedQuad q : bone.quads()) {
					for (BakedVertex v : q.vertices()) {
						assertTrue(Float.isFinite(v.x()) && Float.isFinite(v.y()) && Float.isFinite(v.z()),
							rifleId + "." + bone.name() + " has non-finite baked vertex");
					}
				}
			}
		}
	}

	@Test
	void opticsHaveCanonicalBonesAndDetailBudget() {
		WeaponAssetRegistry reg = new WeaponAssetRegistry();
		List<String> requiredOpticBones = List.of(
			"root", "mount", "scope_body", "ocular_rim", "lens_rear", "reticle_plane", "eye_anchor"
		);
		for (String opticId : List.of("optic_1p87", "optic_eotech_exps3", "optic_1p78_kashtan", "optic_acog_ta31")) {
			WeaponModelAssets assets = reg.tryGetAttachment(opticId).orElseThrow(() -> new AssertionError("missing " + opticId));
			GeoModel geo = assets.geo();
			int cubes = geo.totalCubes();
			assertTrue(cubes >= 80 && cubes <= 160,
				opticId + " cube count must be in [80, 160], got " + cubes);
			for (String boneName : requiredOpticBones) {
				assertTrue(geo.findBone(boneName).isPresent(), opticId + " missing canonical bone " + boneName);
			}
			if ("optic_acog_ta31".equals(opticId)) {
				GeoBone eye = geo.findBone("eye_anchor").orElseThrow();
				GeoBone backup = geo.findBone("backup_eye_anchor").orElseThrow(
					() -> new AssertionError("optic_acog_ta31 missing backup_eye_anchor"));
				assertTrue(backup.pivot()[1] > eye.pivot()[1] + 0.50f,
					"ACOG backup_eye_anchor must sit cleanly above eye_anchor");
			}
		}
	}

	@Test
	void magnifiedOpticsHaveUnobstructedCircularBoreAndAttachmentsKeepAnchors() {
		WeaponAssetRegistry reg = new WeaponAssetRegistry();
		WeaponCatalog cat = WeaponSpecLoader.loadDefaultCatalog();

		for (String opticId : List.of("optic_1p78_kashtan", "optic_acog_ta31")) {
			WeaponModelAssets assets = reg.tryGetAttachment(opticId).orElseThrow();
			AttachmentDef def = cat.attachment(opticId).orElseThrow();
			GeoModel geo = assets.geo();
			GeoBone lensRear = geo.findBone("lens_rear").orElseThrow();
			float cx = lensRear.pivot()[0];
			float cy = lensRear.pivot()[1];
			float ringR = 0.80f * def.ocularLensRadiusU();

			// 9 parallel rays along -Z (center + 8 perimeter points at 0.80 * ocular_lens_radius_u)
			float[][] rayXY = new float[9][2];
			rayXY[0][0] = cx;
			rayXY[0][1] = cy;
			for (int i = 0; i < 8; i++) {
				double ang = (2.0 * Math.PI * i) / 8.0;
				rayXY[i + 1][0] = cx + (float) Math.cos(ang) * ringR;
				rayXY[i + 1][1] = cy + (float) Math.sin(ang) * ringR;
			}

			int hits = 0;
			for (GeoBone bone : geo.bones()) {
				for (BakedQuad q : bone.quads()) {
					for (float[] ray : rayXY) {
						if (rayAlongNegZHitsTriangle(ray[0], ray[1], q.v0(), q.v1(), q.v2())
							|| rayAlongNegZHitsTriangle(ray[0], ray[1], q.v0(), q.v2(), q.v3())) {
							hits++;
						}
					}
				}
			}
			assertEquals(0, hits,
				opticId + " hollow octagonal bore must have 0 opaque quad intersections at 0.80*ocularLensRadiusU, got " + hits);
		}

		for (String muzzleId : List.of("muzzle_ak12_brake", "muzzle_ak12_suppressor", "muzzle_m4_sf3p", "muzzle_socom556_rc2")) {
			GeoModel geo = reg.tryGetAttachment(muzzleId).orElseThrow().geo();
			assertTrue(geo.findBone("muzzle_tip").isPresent(), muzzleId + " missing muzzle_tip");
		}
		for (String gripId : List.of("grip_rk1_vert", "grip_afg2_angled")) {
			GeoModel geo = reg.tryGetAttachment(gripId).orElseThrow().geo();
			assertTrue(geo.findBone("hand_left_ik").isPresent(), gripId + " missing hand_left_ik");
		}
		for (String magId : List.of("mag_ak12_30", "mag_ak_6l31_60", "mag_pmag_30", "mag_surefire_60")) {
			GeoModel geo = reg.tryGetAttachment(magId).orElseThrow().geo();
			assertTrue(geo.findBone("follower").isPresent(), magId + " missing follower");
			assertTrue(geo.findBone("spring_marker").isPresent(), magId + " missing spring_marker");
			assertTrue(geo.findBone("round_top_1").isPresent(), magId + " missing round_top_1");
			assertTrue(geo.findBone("round_top_2").isPresent(), magId + " missing round_top_2");
		}
		for (String tacId : List.of("tac_perst4", "tac_peq15", "tac_klesh2ps")) {
			GeoModel geo = reg.tryGetAttachment(tacId).orElseThrow().geo();
			assertTrue(geo.findBone("laser_emitter").isPresent() || geo.findBone("light_emitter").isPresent(),
				tacId + " missing emitter anchor bone");
		}
	}

	private static void assertBoneParent(GeoModel geo, String modelId, String boneName, String expectedParent) {
		GeoBone bone = geo.findBone(boneName)
			.orElseThrow(() -> new AssertionError(modelId + " missing canonical bone `" + boneName + "`"));
		assertEquals(expectedParent, bone.parent(),
			modelId + "." + boneName + " parent mismatch");
	}

	private static boolean rayAlongNegZHitsTriangle(
		float rx, float ry,
		BakedVertex a, BakedVertex b, BakedVertex c
	) {
		float ax = a.x() - rx, ay = a.y() - ry;
		float bx = b.x() - rx, by = b.y() - ry;
		float cx = c.x() - rx, cy = c.y() - ry;
		float c0 = ax * by - ay * bx;
		float c1 = bx * cy - by * cx;
		float c2 = cx * ay - cy * ax;
		float area2 = (b.x() - a.x()) * (c.y() - a.y()) - (b.y() - a.y()) * (c.x() - a.x());
		if (Math.abs(area2) < 1e-6f) {
			return false;
		}
		boolean allPos = c0 >= -1e-5f && c1 >= -1e-5f && c2 >= -1e-5f;
		boolean allNeg = c0 <= 1e-5f && c1 <= 1e-5f && c2 <= 1e-5f;
		return allPos || allNeg;
	}

	private static GeoBone dummyBone(String name, String parent, float px, float py, float pz) {
		return new GeoBone(
			name, parent, new float[] {px, py, pz}, new float[] {0, 0, 0},
			new org.joml.Quaternionf(), 0, List.of()
		);
	}

	private static WeaponModelAssets dummyAssets(String id, List<GeoBone> bones) {
		GeoModel geo = new GeoModel("1.12.0", "geometry." + id, 256, 256, bones);
		WeaponSpecLoader.WeaponModelMeta meta = new WeaponSpecLoader.WeaponModelMeta(
			id, id, 32.0f, 1.0f, 0.90f, 0.82f, new float[] {0.0f, 3.68f, 5.2f}, java.util.Map.of()
		);
		return new WeaponModelAssets(
			id, geo, Identifier.fromNamespaceAndPath("sector0", "weapon_models/" + id + ".png"),
			null, 32.0f, null, meta
		);
	}
}
