package com.sector0.client.weapon;

import static org.junit.jupiter.api.Assertions.*;

import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.GeoModelLoader;
import com.sector0.client.protocol.Sector0Messages.WeaponStateSync;
import com.sector0.client.weapon.WeaponAssetRegistry.WeaponModelAssets;
import com.sector0.client.weapon.WeaponOpticReticleRenderer.EyeReliefShadowParams;
import com.sector0.client.weapon.WeaponOpticReticleRenderer.OcularPlaneBasis;
import com.sector0.client.weapon.WeaponSpecLoader.AttachmentDef;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import java.nio.file.Files;
import java.nio.file.Path;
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
		assertEquals(0.092f, kashtan.adsEyeReliefZM(), 1e-4f);

		AttachmentDef acog = cat.attachment("optic_acog_ta31").orElseThrow();
		assertEquals(0.30f, cat.adsFovMult("optic_acog_ta31", false), 1e-4f);
		assertEquals(0.88f, cat.adsFovMult("optic_acog_ta31", true), 1e-4f);
		assertEquals(0.68f, acog.ocularLensRadiusU(), 1e-4f);
		assertEquals(0.088f, acog.adsEyeReliefZM(), 1e-4f);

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
	void ocularBasisWorksInAllFourCompassDirectionsAndVerticalPitch() {
		// In GameRenderer.renderItemInHand, pose.pose() bakes world camera yaw & pitch rotation into the matrix!
		// The ocular basis MUST NEVER vanish when facing East (+X), South (+Z), West (-X), or looking up/down!
		float[][] yawPitchDeg = {
			{0.0f, 0.0f},      // North (-Z)
			{-90.0f, 0.0f},    // East (+X) — exact direction from user playtest screenshot!
			{180.0f, 0.0f},    // South (+Z)
			{90.0f, 0.0f},     // West (-X)
			{-45.0f, -65.0f},  // Looking steep up
			{135.0f, 65.0f}    // Looking steep down
		};
		for (float[] yp : yawPitchDeg) {
			Matrix4f worldRotatedPose = new Matrix4f()
				.rotateY((float) Math.toRadians(yp[0]))
				.rotateX((float) Math.toRadians(yp[1]))
				.translate(0.0f, 0.0f, -0.10f)
				.scale(-0.035f, 0.035f, 0.035f);
			OcularPlaneBasis basis = WeaponOpticReticleRenderer.resolveViewFacingOcularBasis(worldRotatedPose);
			assertNotNull(basis, "ocular reticle/shadow must NEVER vanish at yaw=" + yp[0] + " pitch=" + yp[1]);
			Vector3f toEye = new Vector3f(basis.centerV()).negate().normalize();
			assertTrue(basis.backV().dot(toEye) > 0.95f,
				"backV must face eye at yaw=" + yp[0] + " pitch=" + yp[1]);
			Vector3f winding = new Vector3f(basis.rightV()).cross(basis.upV());
			assertTrue(winding.dot(toEye) > 0.95f,
				"quad winding must stay CCW front-facing toward eye at yaw=" + yp[0] + " pitch=" + yp[1]);
		}
	}

	@Test
	void bulletHoleDecalBasisFacesOutwardOnAllSixBlockFaces() {
		float[][] faces = {
			{1, 0, 0}, {-1, 0, 0}, {0, 1, 0}, {0, -1, 0}, {0, 0, 1}, {0, 0, -1}
		};
		Vector3f right = new Vector3f();
		Vector3f up = new Vector3f();
		for (float[] n : faces) {
			com.sector0.client.vfx.Sector0VfxRenderer.computeOutwardDecalBasis(n[0], n[1], n[2], right, up);
			Vector3f faceNormal = new Vector3f(right).cross(up);
			float dot = faceNormal.x * n[0] + faceNormal.y * n[1] + faceNormal.z * n[2];
			assertTrue(dot > 0.99f,
				"bullet hole quad winding right x up must face OUTWARD along surface normal ("
					+ n[0] + "," + n[1] + "," + n[2] + "), got dot=" + dot);
		}
	}

	@Test
	void riflesHeatGraduallyOverMultipleMagazines() {
		WeaponCatalog cat = WeaponSpecLoader.loadDefaultCatalog();
		float akHeat = cat.weapon("ak12_2023").orElseThrow().heatPerShot();
		float m4Heat = cat.weapon("m4a1_block2").orElseThrow().heatPerShot();
		assertTrue(akHeat > 0.002f && akHeat <= 0.008f, "AK-12 heat_per_shot should stay mild (<=0.008), got " + akHeat);
		assertTrue(m4Heat > 0.002f && m4Heat <= 0.008f, "M4A1 heat_per_shot should stay mild (<=0.008), got " + m4Heat);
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
			assertTrue(cubes >= 35 && cubes <= 90,
				rifleId + " clean Minecraft voxel cube count must be in [35, 90], got " + cubes);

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
			assertTrue(cubes >= 18 && cubes <= 36,
				opticId + " clean Minecraft voxel cube count must be in [18, 36], got " + cubes);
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
			var boneMats = WeaponWorldRenderer.resolveRawGeoBones(geo, java.util.Map.of());
			GeoBone lensRear = geo.findBone("lens_rear").orElseThrow();
			GeoBone eyeAnchor = geo.findBone("eye_anchor").orElseThrow();
			float cx = lensRear.pivot()[0];
			float cy = lensRear.pivot()[1];
			float lensRearZ = lensRear.pivot()[2];
			float ringR = 0.80f * def.ocularLensRadiusU();

			// Verify projected ocular opening diameter in 70-deg hand FOV sits within Spec §3.2 [32%, 44%] viewport height
			float invU = 1.12f / 32.0f;
			float distEyeToLensM = def.adsEyeReliefZM() + Math.max(0.0f, eyeAnchor.pivot()[2] - lensRearZ) * invU;
			float diamFrac = (2.0f * def.ocularLensRadiusU() * invU) / (2.0f * distEyeToLensM * (float) Math.tan(Math.toRadians(35.0)));
			assertTrue(diamFrac >= 0.32f && diamFrac <= 0.44f,
				opticId + " ocular lens viewport height fraction must sit in [0.32, 0.44], got " + diamFrac);

			// 9 parallel 3D rays along -Z from lens_rear.z (center + 8 ring points at 0.80 * ocularLensRadiusU)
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
				Matrix4f bm = boneMats.get(bone.name());
				if (bm == null) {
					continue;
				}
				for (BakedQuad q : bone.quads()) {
					Vector3f p0 = bm.transformPosition(new Vector3f(q.v0().x(), q.v0().y(), q.v0().z()));
					Vector3f p1 = bm.transformPosition(new Vector3f(q.v1().x(), q.v1().y(), q.v1().z()));
					Vector3f p2 = bm.transformPosition(new Vector3f(q.v2().x(), q.v2().y(), q.v2().z()));
					Vector3f p3 = bm.transformPosition(new Vector3f(q.v3().x(), q.v3().y(), q.v3().z()));
					for (float[] ray : rayXY) {
						if (rayAlongNegZHitsTriangle3D(ray[0], ray[1], lensRearZ, p0, p1, p2)
							|| rayAlongNegZHitsTriangle3D(ray[0], ray[1], lensRearZ, p0, p2, p3)) {
							hits++;
						}
					}
				}
			}
			assertEquals(0, hits,
				opticId + " hollow octagonal bore must have 0 opaque 3D quad hits along -Z from lens_rear, got " + hits);
		}

		// Collimators must also have clear center sightline along -Z from lens_rear
		for (String colId : List.of("optic_1p87", "optic_eotech_exps3")) {
			GeoModel geo = reg.tryGetAttachment(colId).orElseThrow().geo();
			var boneMats = WeaponWorldRenderer.resolveRawGeoBones(geo, java.util.Map.of());
			GeoBone lensRear = geo.findBone("lens_rear").orElseThrow();
			int centerHits = 0;
			for (GeoBone bone : geo.bones()) {
				Matrix4f bm = boneMats.get(bone.name());
				if (bm == null) continue;
				for (BakedQuad q : bone.quads()) {
					Vector3f p0 = bm.transformPosition(new Vector3f(q.v0().x(), q.v0().y(), q.v0().z()));
					Vector3f p1 = bm.transformPosition(new Vector3f(q.v1().x(), q.v1().y(), q.v1().z()));
					Vector3f p2 = bm.transformPosition(new Vector3f(q.v2().x(), q.v2().y(), q.v2().z()));
					Vector3f p3 = bm.transformPosition(new Vector3f(q.v3().x(), q.v3().y(), q.v3().z()));
					if (rayAlongNegZHitsTriangle3D(lensRear.pivot()[0], lensRear.pivot()[1], lensRear.pivot()[2], p0, p1, p2)
						|| rayAlongNegZHitsTriangle3D(lensRear.pivot()[0], lensRear.pivot()[1], lensRear.pivot()[2], p0, p2, p3)) {
						centerHits++;
					}
				}
			}
			assertEquals(0, centerHits, colId + " collimator window center must have 0 opaque hits, got " + centerHits);
		}

		// AK-12 sight clearance under mounted optics + scope interior tunnel culling in 1P ADS
		assertEquals(0, WeaponWorldRenderer.computeSkippedRifleSightMask("ak12_2023", "", 1.0f, false, true));
		int akCollimatorMask = WeaponWorldRenderer.computeSkippedRifleSightMask("ak12_2023", "optic_1p87", 1.0f, false, true);
		assertTrue((akCollimatorMask & WeaponWorldRenderer.SKIP_BONE_IRONS_REAR) != 0,
			"AK-12 removable rail diopter must hide when any optic is mounted");
		assertEquals(0, akCollimatorMask & WeaponWorldRenderer.SKIP_BONE_IRONS_FRONT,
			"AK-12 front sight stays visible under 1x collimators");
		int akScopeAdsMask = WeaponWorldRenderer.computeSkippedRifleSightMask("ak12_2023", "optic_1p78_kashtan", 0.90f, false, true);
		assertTrue((akScopeAdsMask & WeaponWorldRenderer.SKIP_BONE_IRONS_REAR) != 0);
		assertTrue((akScopeAdsMask & WeaponWorldRenderer.SKIP_BONE_IRONS_FRONT) != 0,
			"AK-12 front sight defocuses out of 1P magnified ADS so it never blocks lower reticle");
		int akScope3pMask = WeaponWorldRenderer.computeSkippedRifleSightMask("ak12_2023", "optic_1p78_kashtan", 0.0f, false, false);
		assertTrue((akScope3pMask & WeaponWorldRenderer.SKIP_BONE_IRONS_REAR) != 0);
		assertEquals(0, akScope3pMask & WeaponWorldRenderer.SKIP_BONE_IRONS_FRONT,
			"AK-12 front sight tower stays visible in 3P / hipfire");
		assertEquals(0, WeaponWorldRenderer.computeSkippedRifleSightMask("m4a1_block2", "optic_acog_ta31", 1.0f, false, true),
			"M4A1 folds physical KAC irons instead of hiding them");

		// Inner tunnel quad inside ocular cone is culled in ADS, while ocular_rim and fiber_tube_red are NEVER culled!
		BakedQuad innerWall = new BakedQuad(
			new BakedVertex(0.80f, 1.44f, -1.0f, 0, 0),
			new BakedVertex(0.80f, 1.44f, -2.0f, 0, 0),
			new BakedVertex(0.76f, 1.64f, -2.0f, 0, 0),
			new BakedVertex(0.76f, 1.64f, -1.0f, 0, 0),
			-1, 0, 0
		);
		assertTrue(WeaponWorldRenderer.shouldCullScopeInteriorQuadInAds("scope_body", innerWall, 0.0f, 1.44f, 2.25f, 5.03f, 0.72f),
			"forward inner tube quad projecting inside ocular glass cone must be culled in 1P ADS");
		assertFalse(WeaponWorldRenderer.shouldCullScopeInteriorQuadInAds("ocular_rim", innerWall, 0.0f, 1.44f, 2.25f, 5.03f, 0.72f),
			"ocular_rim eyepiece bezel must NEVER be culled");
		assertFalse(WeaponWorldRenderer.shouldCullScopeInteriorQuadInAds("fiber_tube_red", innerWall, 0.0f, 1.44f, 2.25f, 5.03f, 0.72f),
			"ACOG fiber_tube_red must NEVER be culled");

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

	private static boolean rayAlongNegZHitsTriangle3D(
		float rx, float ry, float rayStartZ,
		Vector3f a, Vector3f b, Vector3f c
	) {
		float ax = a.x - rx, ay = a.y - ry;
		float bx = b.x - rx, by = b.y - ry;
		float cx = c.x - rx, cy = c.y - ry;
		float area2 = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
		if (Math.abs(area2) < 1e-6f) {
			return false;
		}
		float w0 = bx * cy - by * cx;
		float w1 = cx * ay - cy * ax;
		float w2 = ax * by - ay * bx;
		boolean allPos = w0 >= -1e-5f && w1 >= -1e-5f && w2 >= -1e-5f;
		boolean allNeg = w0 <= 1e-5f && w1 <= 1e-5f && w2 <= 1e-5f;
		if (!allPos && !allNeg) {
			return false;
		}
		float invArea = 1.0f / area2;
		float hitZ = (w0 * a.z + w1 * b.z + w2 * c.z) * invArea;
		return hitZ <= rayStartZ + 1e-4f;
	}

	private static GeoBone dummyBone(String name, String parent, float px, float py, float pz) {
		return new GeoBone(
			name, parent, new float[] {px, py, pz}, new float[] {0, 0, 0},
			new org.joml.Quaternionf(), 0, List.of()
		);
	}

	@Test
	void visibleArmsFramingPistolReliefFistSeparationAndIsoscelesStance() throws Exception {
		Path repoRoot = Path.of("..").toAbsolutePath().normalize();
		for (String pid : List.of("glock17", "deagle_50")) {
			Path dir = repoRoot.resolve("assets/weapons").resolve(pid);
			GeoModel geo = GeoModelLoader.parse(Files.readString(dir.resolve(pid + ".geo.json")));
			WeaponSpecLoader.WeaponModelMeta meta = WeaponSpecLoader.parseModelMeta(
				Files.readString(dir.resolve(pid + ".sector0.json"))
			);
			assertTrue(meta.adsIronEyeReliefM() >= 0.40f,
				pid + " must specify extended handgun iron ADS relief >= 0.40m, got " + meta.adsIronEyeReliefM());
			WeaponModelAssets assets = new WeaponModelAssets(
				pid, geo, Identifier.fromNamespaceAndPath("sector0", "weapon_models/" + pid + ".png"),
				null, meta.unitsPerMeter(), null, meta
			);
			Vector3f ads = WeaponWorldRenderer.resolveAdsEyeTransformMeters(assets, null, null, false);
			assertTrue(ads.z < -0.50f,
				pid + " iron ADS must hold slide forward at extended arm relief (z < -0.50m), got " + ads);

			float invU = WeaponWorldRenderer.weapon1pScale(pid) / meta.unitsPerMeter();
			Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);
			var bones = WeaponWorldRenderer.resolveRawGeoBones(geo, java.util.Map.of());
			var targets = WeaponWorldRenderer.computeFirstPersonArmTargets(
				pid, geo, bones, mirrorScale, invU, null, false, false,
				0.0f, 0.0f, false, WeaponClientState.WeaponActionAnim.IDLE, 0.0f, null, java.util.Map.of(), null
			);
			float fistSep = targets.rightFistM().distance(targets.leftFistM());
			assertTrue(fistSep >= 0.095f,
				pid + " 1P fists must separate cleanly >= 9.5cm to avoid wrist box collision, got " + fistSep);
		}

		// 3P squared Isosceles pistol stance vs bladed rifle stance
		var pistolAdsIn = new com.sector0.client.render.ArticulatedPlayerPose.PoseInput(
			0f, 0f, 0f, 0f, 1.0f, true, true, false, true,
			false, false, false, false, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, true
		);
		var pistolPose = com.sector0.client.render.ArticulatedPlayerPose.solve(pistolAdsIn);
		assertTrue(pistolPose.torso().rotYDeg() < 12.0f && Math.abs(pistolPose.head().rotZDeg()) < 1.0f,
			"3P pistol ADS must use squared Isosceles stance without rifle head cant: torsoY="
				+ pistolPose.torso().rotYDeg() + " headZ=" + pistolPose.head().rotZDeg());

		// Hollow magnified sniper optics MUST expose lens_rear + ocular_rim and cull interior scope_body walls in ADS!
		WeaponCatalog cat = WeaponSpecLoader.loadDefaultCatalog();
		for (String oid : List.of("optic_pm2_8x", "optic_pso1_4x")) {
			Path oPath = repoRoot.resolve("assets/weapons/attachments").resolve(oid).resolve(oid + ".geo.json");
			GeoModel oGeo = GeoModelLoader.parse(Files.readString(oPath));
			GeoBone lr = oGeo.findBone("lens_rear").orElseThrow(() -> new AssertionError(oid + " missing lens_rear"));
			GeoBone eye = oGeo.findBone("eye_anchor").orElseThrow(() -> new AssertionError(oid + " missing eye_anchor"));
			assertTrue(oGeo.findBone("ocular_rim").isPresent(), oid + " missing ocular_rim");
			assertTrue(oGeo.findBone("reticle_plane").isPresent(), oid + " missing reticle_plane");
			AttachmentDef oDef = cat.attachment(oid).orElseThrow();
			GeoBone body = oGeo.findBone("scope_body").orElseThrow();
			float reliefU = oDef.adsEyeReliefZM() / (WeaponWorldRenderer.weapon1pScale("awm_338") / 32.0f);
			long culled = body.quads().stream().filter(q -> WeaponWorldRenderer.shouldCullScopeInteriorQuadInAds(
				"scope_body", q, lr.pivot()[0], lr.pivot()[1], lr.pivot()[2], eye.pivot()[2] + reliefU, oDef.ocularLensRadiusU()
			)).count();
			assertTrue(culled > 0, oid + " ScopeInteriorCull must cull forward tube quads in 1P ADS, culled=0");
		}

		// clampSupportWristToReach must NOT collapse pistol wrists together when primaryWrist is farther than supportWrist
		Vector3f sh = new Vector3f(-0.35f, 1.35f, 0.0f);
		Vector3f primaryW = new Vector3f(0.18f, 1.35f, -0.78f);
		Vector3f supportW = new Vector3f(0.09f, 1.33f, -0.79f);
		Vector3f clamped = WeaponWorldRenderer.clampSupportWristToReach(sh, primaryW, new Vector3f(supportW));
		assertTrue(clamped.distance(primaryW) >= 0.085f,
			"Pistol reach clamp must keep wrists separated instead of sliding onto primary wrist, dist=" + clamped.distance(primaryW));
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
