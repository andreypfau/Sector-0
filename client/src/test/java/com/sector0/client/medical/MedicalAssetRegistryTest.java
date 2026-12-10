package com.sector0.client.medical;

import static org.junit.jupiter.api.Assertions.*;

import com.sector0.client.medical.MedicalAssetRegistry.GeoAnimationSet;
import com.sector0.client.medical.MedicalAssetRegistry.MedicalModelAssets;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import java.io.IOException;
import java.io.InputStream;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.stream.Collectors;
import org.junit.jupiter.api.Test;

final class MedicalAssetRegistryTest {
	private static final Map<String, List<String>> REQUIRED_MEDICAL_BONES = Map.ofEntries(
		Map.entry("field_plaster", List.of("root", "pad_body", "peel_wing_l", "peel_wing_r")),
		Map.entry("aseptic_bandage", List.of("root", "pouch_top", "pouch_body", "roll_core", "tail_strip")),
		Map.entry("tourniquet_cat", List.of("root", "strap_loop", "buckle_plate", "windlass_rod", "retention_clip")),
		Map.entry("alu_splint", List.of("root", "splint_upper", "splint_lower", "strap_1", "strap_2", "strap_3")),
		Map.entry("ifak_medkit", List.of("root", "pouch_base", "pouch_flap", "zipper_tab", "gauze_pad")),
		Map.entry("cms_kit", List.of("root", "case_base", "case_lid", "forceps_l", "forceps_r", "stapler_body", "stapler_lever")),
		Map.entry("analgin_blister", List.of("root", "foil_card", "cell_1", "cell_6", "pill_1", "pill_6")),
		Map.entry("charcoal_blister", List.of("root", "foil_card", "cell_1", "cell_4", "pill_1", "pill_4")),
		Map.entry("adrenaline_syringe", List.of("root", "barrel_glass", "scale_marks", "needle", "cap", "plunger", "liquid_col")),
		Map.entry("morphine_syringe", List.of("root", "barrel_glass", "scale_marks", "needle", "cap", "plunger", "liquid_col"))
	);

	private static final Map<String, List<String>> REQUIRED_PROVISION_BONES = Map.of(
		"canteen_water", List.of("root", "body_olive", "cap_chain", "cap", "spout"),
		"water_bottle", List.of("root", "bottle_glass", "label", "liquid_lvl", "cap"),
		"mre_ration", List.of("root", "pouch_body", "tear_strip", "spoon", "food_chunk"),
		"tushonka_can", List.of("root", "can_body", "lid", "pull_ring", "meat_level", "spoon"),
		"ration_bar", List.of("root", "wrapper_base", "wrapper_top", "bar_piece_1", "bar_piece_2"),
		"energy_drink", List.of("root", "can_body", "tab_lever")
	);

	private static final List<String> OVERLAY_IDS = List.of(
		"wound_shrapnel_shard",
		"applied_plaster",
		"applied_bandage_wrap",
		"applied_tourniquet",
		"applied_splint",
		"applied_tamponade_pad"
	);

	@Test
	void loadsAll16ItemsAnd6OverlaysWithRequiredBonesTexturesAndFiniteAnimations() throws IOException {
		MedicalAssetRegistry reg = new MedicalAssetRegistry();

		for (var entry : REQUIRED_MEDICAL_BONES.entrySet()) {
			String id = entry.getKey();
			assertTrue(MedicalAssetRegistry.isMedicalItem(id), "expected medical item: " + id);
			MedicalModelAssets assets = reg.getMedical(id);
			assertModelAndPngValid(assets, entry.getValue());
			GeoAnimationSet anims = assets.animations();
			assertNotNull(anims, "animations missing for " + id);
			assertFalse(anims.clipNames().isEmpty(), "expected >= 1 animation clip for " + id);
			for (String clip : anims.clipNames()) {
				Map<String, BoneMotion> sampled = anims.sampleAll(clip, 0.25f);
				for (BoneMotion m : sampled.values()) {
					assertFiniteMotion(m, id + ":" + clip);
				}
			}
			assertItemResourcesPresent(id);
		}

		for (var entry : REQUIRED_PROVISION_BONES.entrySet()) {
			String id = entry.getKey();
			assertTrue(MedicalAssetRegistry.isProvisionItem(id), "expected provision item: " + id);
			MedicalModelAssets assets = reg.getProvision(id);
			assertModelAndPngValid(assets, entry.getValue());
			GeoAnimationSet anims = assets.animations();
			assertNotNull(anims, "animations missing for " + id);
			assertFalse(anims.clipNames().isEmpty(), "expected >= 1 animation clip for " + id);
			for (String clip : anims.clipNames()) {
				Map<String, BoneMotion> sampled = anims.sampleAll(clip, 0.30f);
				for (BoneMotion m : sampled.values()) {
					assertFiniteMotion(m, id + ":" + clip);
				}
			}
			assertItemResourcesPresent(id);
		}

		for (String overlayId : OVERLAY_IDS) {
			MedicalModelAssets overlay = reg.getOverlay(overlayId);
			assertModelAndPngValid(overlay, List.of());
		}

		assertTrue(reg.tryGetByItemId("field_plaster").isPresent());
		assertTrue(reg.tryGetByItemId("canteen_water").isPresent());
		assertTrue(reg.tryGetByItemId("not_a_real_item").isEmpty());
	}

	@Test
	void centripetalCatmullRomSuppressesOvershootOnUnevenIntervalsAndWrapsLoopsSmoothly() {
		// 69:1 interval ratio (0.01 s -> 0.69 s hold): old uniform Catmull-Rom overshot >1.4; centripetal stays tight!
		String unevenJson = """
			{
			  "format_version": "1.8.0",
			  "animations": {
			    "test_uneven": {
			      "animation_length": 1.4,
			      "bones": {
			        "mag": {
			          "position": {
			            "0.0": { "vector": [0, 0, 0], "lerp_mode": "catmullrom" },
			            "0.01": { "vector": [0, 10, 0], "lerp_mode": "catmullrom" },
			            "0.70": { "vector": [0, 10, 0], "lerp_mode": "catmullrom" },
			            "1.40": { "vector": [0, 10, 0], "lerp_mode": "catmullrom" }
			          }
			        }
			      }
			    },
			    "test_loop": {
			      "loop": true,
			      "animation_length": 1.0,
			      "bones": {
			        "body": {
			          "position": {
			            "0.0": { "vector": [0, 0, 0], "lerp_mode": "catmullrom" },
			            "0.25": { "vector": [0, 10, 0], "lerp_mode": "catmullrom" },
			            "0.50": { "vector": [0, 0, 0], "lerp_mode": "catmullrom" },
			            "0.75": { "vector": [0, -10, 0], "lerp_mode": "catmullrom" },
			            "1.0": { "vector": [0, 0, 0], "lerp_mode": "catmullrom" }
			          }
			        }
			      }
			    }
			  }
			}
			""";
		GeoAnimationSet set = GeoAnimationSet.parse(unevenJson);
		float maxY = Float.NEGATIVE_INFINITY;
		for (int i = 0; i <= 40; i++) {
			float t = 0.01f + (0.69f * i / 40.0f);
			maxY = Math.max(maxY, set.sampleBone("test_uneven", "mag", t).dy());
		}
		assertTrue(maxY < 10.30f, "Centripetal Catmull-Rom must suppress 69:1 ringing overshoot, got maxY=" + maxY);

		// Cyclic loop seam C1 slope continuity across t=0 / t=1.0
		float eps = 0.002f;
		float slopeAfter0 = (set.sampleBone("test_loop", "body", eps).dy() - set.sampleBone("test_loop", "body", 0.0f).dy()) / eps;
		float slopeBefore1 = (set.sampleBone("test_loop", "body", 1.0f - 1e-4f).dy() - set.sampleBone("test_loop", "body", 1.0f - eps).dy()) / (eps - 1e-4f);
		assertTrue(slopeAfter0 > 20.0f, "Loop curve must have active upward tangent at seam, got " + slopeAfter0);
		assertEquals(slopeAfter0, slopeBefore1, 2.0f, "Loop Catmull-Rom seam must be C1 continuous across wrap");
	}

	private static void assertModelAndPngValid(MedicalModelAssets assets, List<String> requiredBones) throws IOException {
		assertNotNull(assets.geo(), "geo missing for " + assets.id());
		assertFalse(assets.geo().bones().isEmpty(), "no bones in " + assets.id());
		Set<String> boneNames = assets.geo().bones().stream().map(GeoBone::name).collect(Collectors.toSet());
		for (String req : requiredBones) {
			assertTrue(boneNames.contains(req), assets.id() + " missing required bone: " + req + " (found: " + boneNames + ")");
		}
		String pngPath = "/assets/" + assets.textureId().getNamespace() + "/" + assets.textureId().getPath();
		try (InputStream in = MedicalAssetRegistryTest.class.getResourceAsStream(pngPath)) {
			assertNotNull(in, "missing texture resource: " + pngPath);
			byte[] hdr = in.readNBytes(8);
			assertEquals(8, hdr.length, "empty png: " + pngPath);
			assertEquals((byte) 0x89, hdr[0], "invalid PNG header: " + pngPath);
			assertEquals((byte) 'P', hdr[1]);
			assertEquals((byte) 'N', hdr[2]);
			assertEquals((byte) 'G', hdr[3]);
		}
	}

	private static void assertItemResourcesPresent(String id) throws IOException {
		for (String res : List.of(
			"/assets/sector0/items/" + id + ".json",
			"/assets/sector0/models/item/" + id + ".json",
			"/assets/sector0/textures/item/" + id + ".png"
		)) {
			try (InputStream in = MedicalAssetRegistryTest.class.getResourceAsStream(res)) {
				assertNotNull(in, "missing item resource: " + res);
				assertTrue(in.readAllBytes().length > 16, "empty item resource: " + res);
			}
		}
	}

	private static void assertFiniteMotion(BoneMotion m, String label) {
		assertTrue(
			Float.isFinite(m.dx()) && Float.isFinite(m.dy()) && Float.isFinite(m.dz())
				&& Float.isFinite(m.rotXRad()) && Float.isFinite(m.rotYRad()) && Float.isFinite(m.rotZRad()),
			"non-finite BoneMotion in " + label + ": " + m
		);
	}
}
