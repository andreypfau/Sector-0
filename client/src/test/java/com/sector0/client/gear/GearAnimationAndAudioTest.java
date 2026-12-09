package com.sector0.client.gear;

import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.gear.GearAssetRegistry.GearAssets;
import com.sector0.client.gear.GearClientState.BackpackArcPose;
import com.sector0.client.gear.GearClientState.PlateSwapKinematics;
import com.sector0.client.gear.GearClientState.ThirdPersonGearArms;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import com.sector0.client.weapon.WeaponShaderBridge;
import com.sector0.client.weapon.WeaponShaderBridge.WeaponFxUniforms;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

/**
 * Verifies Block 5 volumetric gear models, non-clipping pull-off-back backpack arc, 5A plate swap
 * kinematics, 3P two-handed arm overrides, combined helmet+NVG OpenAL EFX muffling, nested container
 * guards, and unconditional Infantry Binocular NVG post-pass activation.
 */
class GearAnimationAndAudioTest {
	@Test
	void allTenVolumetricGearModelsLoadWithExpectedRigBones() {
		GearAssetRegistry reg = new GearAssetRegistry();
		for (String id : EquipmentAssetRegistry.GEAR_ITEM_IDS) {
			GearAssets assets = reg.get(id);
			assertNotNull(assets.geo());
			assertTrue(assets.geo().totalCubes() >= 25, "Expected detailed volumetric geometry for " + id);
			assertEquals(32.0f, assets.unitsPerMeter(), 1e-4f);
		}
		assertTrue(reg.get(EquipmentAssetRegistry.ID_VEST_6B45).geo().findBone("flap_front").isPresent());
		assertTrue(reg.get(EquipmentAssetRegistry.ID_VEST_6B45).geo().findBone("flap_back").isPresent());
		assertTrue(reg.get(EquipmentAssetRegistry.ID_VEST_JPC_AVS).geo().findBone("flap_front").isPresent());
		assertTrue(reg.get(EquipmentAssetRegistry.ID_BACKPACK_RAID_LARGE).geo().findBone("flap_top").isPresent());
		assertTrue(reg.get(EquipmentAssetRegistry.ID_HELMET_6B47).geo().findBone("nvg_shroud").isPresent());
		assertTrue(reg.get(EquipmentAssetRegistry.ID_HELMET_OPSCORE_FAST).geo().findBone("nvg_shroud").isPresent());
	}

	@Test
	void backpackPullArcClearsVestSwingsAroundRightHipAndOpensFlap105Deg() {
		BackpackArcPose stowedWithVest = GearClientState.computeBackpackPullArc(0.0f, 0.0f, true);
		BackpackArcPose stowedBare = GearClientState.computeBackpackPullArc(0.0f, 0.0f, false);
		assertEquals(0.085f, stowedWithVest.tzM(), 1e-4f, "Vest clearance must shift backpack +0.085 m rearward");
		assertEquals(0.0f, stowedBare.tzM(), 1e-4f);

		BackpackArcPose midSwing = GearClientState.computeBackpackPullArc(0.5f, 35.0f, true);
		assertTrue(midSwing.txM() < -0.30f, "Mid-swing must clear right side (-X), got " + midSwing.txM());

		BackpackArcPose frontOpen = GearClientState.computeBackpackPullArc(1.0f, 105.0f, true);
		assertTrue(frontOpen.tzM() <= -0.55f, "Open pack must sit cleanly in front of vest (-Z), got " + frontOpen.tzM());
		assertEquals(180.0f, frontOpen.yawDeg(), 1e-3f);
		assertEquals(105.0f, frontOpen.flapOpenDeg(), 1e-3f);
		assertEquals(1.0f, frontOpen.strapHide01(), 1e-3f);
	}

	@Test
	void plateSwapKinematicsFollowRipExtractSlideSlapSequence() {
		PlateSwapKinematics rip = GearClientState.computePlateSwapKinematics(0.18f, false, false);
		assertTrue(rip.flapOpenDeg() > 105.0f, "Flap must open wide before plate extract");
		assertFalse(rip.showNewPlate());

		PlateSwapKinematics out = GearClientState.computePlateSwapKinematics(0.45f, false, false);
		assertTrue(out.plateSlideY_u() < -4.8f && out.plateSlideY_u() > -6.5f,
			"Old plate must slide downward clearly inside viewport, got " + out.plateSlideY_u());
		assertTrue(Math.abs(out.plateSlideZ_u()) > 6.0f,
			"Extracted plate must clear front pouches forward, got " + out.plateSlideZ_u());

		PlateSwapKinematics in = GearClientState.computePlateSwapKinematics(0.82f, false, false);
		assertTrue(in.showNewPlate());
		assertTrue(Math.abs(in.plateSlideY_u()) < 1.0f, "Replacement plate must seat home in pocket");

		PlateSwapKinematics shut = GearClientState.computePlateSwapKinematics(0.99f, false, false);
		assertTrue(shut.flapOpenDeg() < 1.0f, "Velcro flap must close cleanly at end of swap");
	}

	@Test
	void combinedHelmetAndNvgMufflingAndThirdPersonArmsAndBinocularShaderWork() {
		assertEquals(1.00f, GearAssetRegistry.computeGearAudioMuffleGainHf("", false), 1e-4f);
		assertEquals(0.62f, GearAssetRegistry.computeGearAudioMuffleGainHf(EquipmentAssetRegistry.ID_HELMET_6B47, false), 1e-4f);
		assertEquals(0.92f, GearAssetRegistry.computeGearAudioMuffleGainHf(EquipmentAssetRegistry.ID_HELMET_OPSCORE_FAST, false), 1e-4f);
		assertEquals(0.72f, GearAssetRegistry.computeGearAudioMuffleGainHf("", true), 1e-4f);
		assertEquals(0.62f, GearAssetRegistry.computeGearAudioMuffleGainHf(EquipmentAssetRegistry.ID_HELMET_6B47, true), 1e-4f);
		assertEquals(0.72f, GearAssetRegistry.computeGearAudioMuffleGainHf(EquipmentAssetRegistry.ID_HELMET_OPSCORE_FAST, true), 1e-4f);

		Sector0AudioEngine.setGearLowPassGainHf(0.62f);
		assertTrue(Sector0AudioEngine.computeWorldLowPassGainHf() <= 0.6201f);
		Sector0AudioEngine.setGearLowPassGainHf(1.0f);

		assertTrue(GearAssetRegistry.isForbiddenNestedContainer(EquipmentAssetRegistry.ID_BACKPACK_RAID_LARGE));
		assertTrue(GearAssetRegistry.isForbiddenNestedContainer("minecraft:shulker_box"));
		assertFalse(GearAssetRegistry.isForbiddenNestedContainer(EquipmentAssetRegistry.ID_PLATE_STEEL_5));

		for (int act : new int[] {
			Sector0Messages.GEAR_ACTION_EQUIP_HELMET,
			Sector0Messages.GEAR_ACTION_EQUIP_VEST,
			Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE,
			Sector0Messages.GEAR_ACTION_OPEN_BACKPACK
		}) {
			ThirdPersonGearArms arms = GearClientState.computeThirdPersonGearArms(act, 0.5f, false);
			assertNotNull(arms, "Expected expressive 3P arm override for gear action " + act);
		}

		WeaponFxUniforms nvgUniforms = new WeaponFxUniforms(
			0.0f, 0.5f, 0.5f, 2.0f,
			0.0f, 0.0f, 0.0f, 1.5f,
			0.0f, 0.0f, 0.0f, 0.0f,
			0.0f, 0.0f, -1.0f, 0.9135f,
			0.933f, 0.961f, 1.0f, 0.0f,
			0.5f, 0.5f, 0.0f, 0.0f
		);
		assertTrue(nvgUniforms.isActive(), "Infantry binocular NVG (2.0f) must activate s0_weapon_fx pass");
		assertEquals(
			WeaponShaderBridge.WEAPON_FX_POST_EFFECT_ID,
			WeaponShaderBridge.resolveActivePostEffect(ShaderTier.OFF, false, nvgUniforms),
			"Infantry NVG ocular shader must run unconditionally even at ShaderTier.OFF"
		);
	}
}
