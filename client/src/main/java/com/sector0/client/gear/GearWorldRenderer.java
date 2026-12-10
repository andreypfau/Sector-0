package com.sector0.client.gear;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.math.Axis;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.gear.GearAssetRegistry.GearAssets;
import com.sector0.client.gear.GearClientState.BackpackArcPose;
import com.sector0.client.gear.GearClientState.EntityGearAnim;
import com.sector0.client.gear.GearClientState.PlateSwapKinematics;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.PlayerGearSync;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import com.sector0.client.render.ArticulatedPlayerRenderer.ArticulatedSkeleton11;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.weapon.FirstPersonArmRenderer;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.state.AvatarRenderState;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.FirstPersonHandsAndItemsRenderState;
import net.minecraft.client.renderer.state.level.PlayerRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.item.ItemStack;
import org.joml.Matrix3f;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * 1st-person and 3rd-person volumetric 3D renderer for Block 5 helmets, plate carriers,
 * insertable front/back ballistic plates, dual-tube NVG goggles, and pull-off-back backpacks.
 *
 * <p>All 10 Blockbench gear models are authored at {@code 32 u = 1 m} in {@code +Y = UP, -Z = FORWARD},
 * matching {@link ArticulatedSkeleton11} so welding directly onto {@code headM} and {@code torsoM}
 * stays locked through walking, sprinting, crouching, prone crawling, rolling, and ragdoll states.
 */
public final class GearWorldRenderer {
	private static final float DEG_TO_RAD = (float) (Math.PI / 180.0);
	private static final float UNITS_PER_M = GearAssetRegistry.GEAR_UNITS_PER_METER;
	private static final Identifier FALLBACK_WHITE_TEX = Identifier.withDefaultNamespace("textures/misc/white.png");

	private GearWorldRenderer() {
	}

	/**
	 * Submits 3rd-person (or visible 1P local torso) volumetric 3D armor, plates, NVG goggles, and backpack
	 * welded cleanly onto {@link ArticulatedSkeleton11} bones.
	 */
	public static void submitArticulatedPlayerGear(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		ArticulatedSkeleton11 skel,
		int entityId,
		boolean firstPersonLocalBody,
		boolean prone,
		boolean rolling,
		int packedLight,
		int tintArgb
	) {
		submitArticulatedPlayerGear(
			poseStack, collector, skel, entityId, firstPersonLocalBody, prone, rolling, packedLight, tintArgb, ""
		);
	}

	public static void submitArticulatedPlayerGear(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		ArticulatedSkeleton11 skel,
		int entityId,
		boolean firstPersonLocalBody,
		boolean prone,
		boolean rolling,
		int packedLight,
		int tintArgb,
		String heldHintId
	) {
		if (skel == null || poseStack == null || collector == null) {
			return;
		}
		ClientWorldState ws = Sector0ClientMod.worldState();
		PlayerGearSync sync = ws.playerGear(entityId).orElse(null);
		if (sync == null) {
			return;
		}
		GearAssetRegistry assetsReg = Sector0ClientMod.gearAssetRegistry();
		GearClientState gearState = Sector0ClientMod.gearClientState();
		EntityGearAnim anim = gearState.stateFor(entityId);
		int act = sync.activeActionKind();
		float t = anim.smoothActionT;
		String effectiveHint = (heldHintId != null && !heldHintId.isEmpty())
			? heldHintId
			: gearState.pendingLocalItemHint();

		boolean localDownedOrDead = firstPersonLocalBody
			&& (Sector0ClientMod.worldState().isEntityDead(entityId)
				|| Sector0ClientMod.worldState().localDetailedMedical()
					.map(d -> d.lifeState() == com.sector0.client.protocol.Sector0Messages.LifeStateKind.DOWNED
						|| d.lifeState() == com.sector0.client.protocol.Sector0Messages.LifeStateKind.DEAD)
					.orElse(false));
		if (localDownedOrDead) {
			return;
		}

		// 1) Volumetric Helmet + NVG Binocular Mount (welded to headM)
		// In 1P: render helmet ONLY during active equip/unequip descent/lift (hidden once seated so it never blocks lens),
		// and render binocular NVG tubes ONLY during the active K-key flipdown/stow sweep!
		String helmetId = resolveActiveModelId(
			sync.helmetId(), anim.prevHelmetId, effectiveHint,
			act == Sector0Messages.GEAR_ACTION_EQUIP_HELMET,
			act == Sector0Messages.GEAR_ACTION_UNEQUIP_HELMET,
			GearAssetRegistry::isHelmet,
			EquipmentAssetRegistry.ID_HELMET_6B47
		);
		if (!helmetId.isEmpty()) {
			boolean show1PHelmetAnim = (act == Sector0Messages.GEAR_ACTION_EQUIP_HELMET && t < 0.85f)
				|| (act == Sector0Messages.GEAR_ACTION_UNEQUIP_HELMET && t > 0.15f);
			boolean show1PNvgSweep = GearAssetRegistry.lookupSpec(helmetId).map(GearAssetRegistry.GearSpec::nvgMount).orElse(false)
				&& anim.nvgFlip01 > 0.02f && anim.nvgFlip01 < 0.94f;
			if (!firstPersonLocalBody || show1PHelmetAnim || show1PNvgSweep) {
				GearAssets helmet = assetsReg.tryGet(helmetId).orElse(null);
				if (helmet != null) {
					poseStack.pushPose();
					poseStack.mulPose(skel.headM());
					if (!firstPersonLocalBody || show1PHelmetAnim) {
						if (act == Sector0Messages.GEAR_ACTION_EQUIP_HELMET) {
							float s = GearClientState.smoothstep(0.05f, 0.82f, t);
							float fwdPull = firstPersonLocalBody ? -0.34f : -0.14f;
							poseStack.translate(0.0f, 0.34f * (1.0f - s), fwdPull * (1.0f - s));
							poseStack.rotateDegrees(Axis.XP, -26.0f * (1.0f - s));
						} else if (act == Sector0Messages.GEAR_ACTION_UNEQUIP_HELMET) {
							float s = GearClientState.smoothstep(0.10f, 0.90f, t);
							float fwdPull = firstPersonLocalBody ? -0.34f : -0.16f;
							poseStack.translate(0.0f, 0.32f * s, fwdPull * s);
							poseStack.rotateDegrees(Axis.XP, -24.0f * s);
						}
						Map<String, Matrix4f> hMats = EquipmentWorldRenderer.resolveEquipmentBones(
							helmet.geo(), helmet.unitsPerMeter(), Map.of()
						);
						submitGeoGear(poseStack, collector, helmet, hMats, Set.of(), packedLight, tintArgb);
					}

					// Procedural dual-tube AN/PVS-31 binocular NVG attached to helmet nvg_shroud
					if ((!firstPersonLocalBody || show1PNvgSweep)
						&& GearAssetRegistry.lookupSpec(helmetId).map(GearAssetRegistry.GearSpec::nvgMount).orElse(false)) {
						submitHelmetNvgAssembly(poseStack, collector, anim.nvgFlip01, packedLight, tintArgb);
					}
					poseStack.popPose();
				}
			}
		}

		// 2) Volumetric Vest / Plate Carrier + Animated Flaps & Front/Back Plates (welded to torsoM)
		// ALWAYS visible on local chest standing/crouching (plate inserts into your real worn vest!),
		// suppressed in 1P prone/crawl/roll where horizontal chest/shoulders sit right at eye near-plane.
		boolean suppress1PVestInProneOrRoll = firstPersonLocalBody
			&& (prone || rolling || Sector0ClientMod.weaponClientState().physics().proneProgress01() > 0.20f);
		String vestId = resolveActiveModelId(
			sync.vestId(), anim.prevVestId, effectiveHint,
			act == Sector0Messages.GEAR_ACTION_EQUIP_VEST,
			act == Sector0Messages.GEAR_ACTION_UNEQUIP_VEST,
			GearAssetRegistry::isVest,
			EquipmentAssetRegistry.ID_VEST_6B45
		);
		boolean hasVest = !vestId.isEmpty();
		if (hasVest && !suppress1PVestInProneOrRoll) {
			GearAssets vest = assetsReg.tryGet(vestId).orElse(null);
			if (vest != null) {
				poseStack.pushPose();
				poseStack.mulPose(skel.torsoM());
				boolean vestEquipAnim = act == Sector0Messages.GEAR_ACTION_EQUIP_VEST
					|| act == Sector0Messages.GEAR_ACTION_UNEQUIP_VEST;
				float cummerFlareDeg = 0.0f;
				if (firstPersonLocalBody && vestEquipAnim) {
					// In 1P keep the volumetric vest cleanly OUT IN FRONT of the camera below eye level during pull-on/off
					// so its thick chest/back plates NEVER pass through the 1P camera near-plane (zero black-screen flash!).
					if (act == Sector0Messages.GEAR_ACTION_EQUIP_VEST) {
						float slideIn = GearClientState.smoothstep(0.42f, 0.84f, t);
						float present = 1.0f - slideIn;
						poseStack.translate(0.0f, -0.055f - 0.14f * present, 0.015f - 0.76f * present);
						poseStack.rotateDegrees(Axis.XP, -20.0f * present);
						cummerFlareDeg = 28.0f * (1.0f - GearClientState.smoothstep(0.65f, 0.96f, t));
					} else {
						float pullOut = GearClientState.smoothstep(0.18f, 0.78f, t);
						poseStack.translate(0.0f, -0.055f - 0.14f * pullOut, 0.015f - 0.76f * pullOut);
						poseStack.rotateDegrees(Axis.XP, -18.0f * pullOut);
						cummerFlareDeg = 28.0f * GearClientState.smoothstep(0.04f, 0.35f, t);
					}
				} else {
					if (firstPersonLocalBody) {
						// Lower worn 1P plate carrier slightly below eye collar near-plane while keeping front pouches & plate slot visible
						poseStack.translate(0.0f, -0.055f, 0.015f);
					} else {
						// Keep 3P vest back plate strictly outside the 2nd-layer jacket & bent lower-back waist even at 25 deg tac-sprint + twist
						poseStack.translate(0.0f, 0.0f, 0.006f);
						poseStack.scale(1.02f, 1.0f, 1.055f);
					}
					if (act == Sector0Messages.GEAR_ACTION_EQUIP_VEST) {
						float drop = GearClientState.smoothstep(0.18f, 0.68f, t);
						float over = (float) Math.sin(Math.clamp(t / 0.65f, 0.0f, 1.0f) * Math.PI);
						poseStack.translate(0.0f, 0.44f * (1.0f - drop) + 0.08f * over, -0.10f * (1.0f - drop));
						cummerFlareDeg = 28.0f * (1.0f - GearClientState.smoothstep(0.65f, 0.96f, t));
					} else if (act == Sector0Messages.GEAR_ACTION_UNEQUIP_VEST) {
						float lift = GearClientState.smoothstep(0.22f, 0.92f, t);
						poseStack.translate(0.0f, 0.46f * lift, -0.12f * lift);
						cummerFlareDeg = 28.0f * GearClientState.smoothstep(0.04f, 0.35f, t);
					}
				}

				Map<String, BoneMotion> vestMotions = new HashMap<>();
				if (anim.frontFlapDeg > 0.5f) {
					vestMotions.put("flap_front", new BoneMotion(0, 0, 0, -anim.frontFlapDeg * DEG_TO_RAD, 0, 0));
				}
				if (anim.backFlapDeg > 0.5f) {
					vestMotions.put("flap_back", new BoneMotion(0, 0, 0, anim.backFlapDeg * DEG_TO_RAD, 0, 0));
				}
				if (cummerFlareDeg > 0.5f) {
					vestMotions.put("cummerbund_left", new BoneMotion(0, 0, 0, 0, -cummerFlareDeg * DEG_TO_RAD, 0));
					vestMotions.put("cummerbund_right", new BoneMotion(0, 0, 0, 0, cummerFlareDeg * DEG_TO_RAD, 0));
				}
				Map<String, Matrix4f> vMats = EquipmentWorldRenderer.resolveEquipmentBones(
					vest.geo(), vest.unitsPerMeter(), vestMotions
				);
				submitGeoGear(poseStack, collector, vest, vMats, Set.of(), packedLight, tintArgb);

				// Render actual 3D insertable front & back ballistic plates seated in vest plate pockets
				submitInsertedVestPlate(
					poseStack, collector, assetsReg, sync.frontPlateId(), effectiveHint,
					false, act, t, packedLight, tintArgb
				);
				if (!firstPersonLocalBody) {
					submitInsertedVestPlate(
						poseStack, collector, assetsReg, sync.backPlateId(), effectiveHint,
						true, act, t, packedLight, tintArgb
					);
				}
				poseStack.popPose();
			}
		}

		// 3) Volumetric Backpack with +0.085 m Vest Clearance, Spring Bounce, Prone Lift & Pull-Off-Back Arc
		// In 1P: render whenever pulled forward off the back / opening / closing / equipping / unequipping!
		boolean show1PBackpack = anim.backpackPullT > 0.03f
			|| act == Sector0Messages.GEAR_ACTION_OPEN_BACKPACK
			|| act == Sector0Messages.GEAR_ACTION_CLOSE_BACKPACK
			|| act == Sector0Messages.GEAR_ACTION_EQUIP_BACKPACK
			|| act == Sector0Messages.GEAR_ACTION_UNEQUIP_BACKPACK;
		if (!firstPersonLocalBody || show1PBackpack) {
			String bpId = resolveActiveModelId(
				sync.backpackId(), anim.prevBackpackId, effectiveHint,
				act == Sector0Messages.GEAR_ACTION_EQUIP_BACKPACK,
				act == Sector0Messages.GEAR_ACTION_UNEQUIP_BACKPACK,
				GearAssetRegistry::isBackpack,
				EquipmentAssetRegistry.ID_BACKPACK_TACTICAL_MED
			);
			if (!bpId.isEmpty()) {
				GearAssets bp = assetsReg.tryGet(bpId).orElse(null);
				if (bp != null) {
					poseStack.pushPose();
					poseStack.mulPose(skel.torsoM());

					float pullT = anim.backpackPullT;
					if (act == Sector0Messages.GEAR_ACTION_EQUIP_BACKPACK) {
						float s = GearClientState.smoothstep(0.08f, 0.90f, t);
						pullT = 0.72f * (1.0f - s);
					} else if (act == Sector0Messages.GEAR_ACTION_UNEQUIP_BACKPACK) {
						float s = GearClientState.smoothstep(0.08f, 0.92f, t);
						pullT = 0.78f * s;
					}
					BackpackArcPose arc = GearClientState.computeBackpackPullArc(pullT, anim.backpackFlapDeg, hasVest);

					// When resting on back: apply secondary spring bounce + prone lift + roll tuck
					float bouncePitch = (1.0f - pullT) * (anim.packSpringPos * 2.4f);
					float bounceY = (1.0f - pullT) * (anim.packSpringPos * 0.014f);
					float proneLiftY = (1.0f - pullT) * (prone ? 0.038f : 0.0f);
					float pronePitch = (1.0f - pullT) * (prone ? -8.0f : 0.0f);
					float rollTuckZ = (1.0f - pullT) * (rolling ? -0.025f : 0.0f);

					poseStack.translate(arc.txM(), arc.tyM() + bounceY + proneLiftY, arc.tzM() + rollTuckZ);
					// Pivot rotations around mid-pack height (12 u = 0.375 m)
					poseStack.translate(0.0f, 0.375f, 0.125f);
					poseStack.rotateDegrees(Axis.YP, arc.yawDeg());
					poseStack.rotateDegrees(Axis.XP, arc.pitchDeg() + bouncePitch + pronePitch);
					poseStack.rotateDegrees(Axis.ZP, arc.rollDeg());
					poseStack.translate(0.0f, -0.375f, -0.125f);

					Map<String, BoneMotion> bpMotions = new HashMap<>();
					if (arc.flapOpenDeg() > 0.5f) {
						// Hinge flap_top cleanly upward/backward (-105 deg around X pivot [0, 20..24.8, 4.5])
						bpMotions.put("flap_top", new BoneMotion(0, 0, 0, -arc.flapOpenDeg() * DEG_TO_RAD, 0, 0));
					}
					float strapVis = Math.clamp(1.0f - arc.strapHide01(), 0.0f, 1.0f);
					if (strapVis > 0.02f) {
						float vestBlend = hasVest ? Math.clamp(1.0f - pullT / 0.25f, 0.0f, 1.0f) : 0.0f;
						float sx = 0.35f * vestBlend;
						float sy = 0.30f * vestBlend;
						float sz = -2.15f * vestBlend;
						float scZ = (1.0f + 0.18f * vestBlend) * strapVis;
						bpMotions.put("strap_left", new BoneMotion(sx, sy, sz, 0, 0, 0, strapVis, strapVis, scZ));
						bpMotions.put("strap_right", new BoneMotion(-sx, sy, sz, 0, 0, 0, strapVis, strapVis, scZ));
					}
					Set<String> hidden = strapVis <= 0.02f ? Set.of("strap_left", "strap_right") : Set.of();
					Map<String, Matrix4f> bpMats = EquipmentWorldRenderer.resolveEquipmentBones(
						bp.geo(), bp.unitsPerMeter(), bpMotions
					);
					submitGeoGear(poseStack, collector, bp, bpMats, hidden, packedLight, tintArgb);
					poseStack.popPose();
				}
			}
		}
	}

	private static void submitInsertedVestPlate(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		GearAssetRegistry assetsReg,
		String currentPlateId,
		String pendingHint,
		boolean back,
		int act,
		float t,
		int packedLight,
		int tintArgb
	) {
		boolean isSwapping = back
			? (act == Sector0Messages.GEAR_ACTION_SWAP_BACK_PLATE || act == Sector0Messages.GEAR_ACTION_REMOVE_BACK_PLATE)
			: (act == Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE || act == Sector0Messages.GEAR_ACTION_REMOVE_FRONT_PLATE);
		boolean removing = back
			? act == Sector0Messages.GEAR_ACTION_REMOVE_BACK_PLATE
			: act == Sector0Messages.GEAR_ACTION_REMOVE_FRONT_PLATE;

		PlateSwapKinematics kin = isSwapping
			? GearClientState.computePlateSwapKinematics(t, removing, back)
			: new PlateSwapKinematics(0.0f, 0.0f, 0.0f, false, true);

		if (!kin.plateVisible()) {
			return;
		}
		String plateId = currentPlateId;
		if (isSwapping && kin.showNewPlate() && GearAssetRegistry.isPlate(pendingHint)) {
			plateId = pendingHint;
		}
		if (plateId == null || plateId.isEmpty()) {
			if (isSwapping && !removing) {
				plateId = GearAssetRegistry.isPlate(pendingHint)
					? pendingHint
					: EquipmentAssetRegistry.ID_PLATE_CERAMIC_4;
			} else {
				return;
			}
		}
		GearAssets plate = assetsReg.tryGet(plateId).orElse(null);
		if (plate == null) {
			return;
		}

		// Plate pocket centers inside vest_6b45 / vest_jpc_avs: Y = 13.5 u, Z = ±5.0 u
		float baseY_m = (13.5f + kin.plateSlideY_u()) / UNITS_PER_M;
		float baseZ_m = ((back ? 5.15f : -5.15f) + kin.plateSlideZ_u()) / UNITS_PER_M;
		poseStack.pushPose();
		poseStack.translate(0.0f, baseY_m, baseZ_m);
		if (isSwapping) {
			float tilt = (back ? 1.0f : -1.0f) * Math.min(Math.abs(kin.plateSlideZ_u()) * 1.4f, 12.0f);
			poseStack.rotateDegrees(Axis.XP, tilt);
		}
		Map<String, Matrix4f> pMats = EquipmentWorldRenderer.resolveEquipmentBones(
			plate.geo(), plate.unitsPerMeter(), Map.of()
		);
		submitGeoGear(poseStack, collector, plate, pMats, Set.of(), packedLight, tintArgb);
		poseStack.popPose();
	}

	/**
	 * Procedural dual-tube AN/PVS-31 binocular NVG goggles mounted onto the helmet's front {@code nvg_shroud}
	 * ({@code [0, 13.2, -9.2] u}), flipping smoothly from stowed forehead position down over the eyes.
	 */
	private static void submitHelmetNvgAssembly(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		float flip01,
		int packedLight,
		int tintArgb
	) {
		float f = Math.clamp(flip01, 0.0f, 1.0f);
		float s = GearClientState.smoothstep(0.0f, 1.0f, f);
		Identifier whiteTex = resolveWhiteTexture();
		poseStack.pushPose();
		// Pivot at nvg_shroud front mount; drop smoothly onto exact eye line when deployed (s -> 1)
		poseStack.translate(0.0f, (13.4f - 1.85f * s) / UNITS_PER_M, (-9.5f - 0.35f * s) / UNITS_PER_M);
		// Stowed up (+78 deg pitched skyward) -> Deployed down (0 deg forward centered over eyes)
		poseStack.rotateDegrees(Axis.XP, 78.0f * (1.0f - s));
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(whiteTex),
			(pose, vc) -> {
				Matrix4f m = pose.pose();
				Matrix3f nm = pose.normal();
				Vector3f p = new Vector3f();
				Vector3f n = new Vector3f();
				int housingDark = multiplyTint(0xFF23272B, tintArgb);
				int bridgeMetal = multiplyTint(0xFF394046, tintArgb);
				int lensCol = f > 0.55f ? 0xFF3EF46A : multiplyTint(0xFF193026, tintArgb);
				int lensLight = f > 0.55f ? LightCoordsUtil.FULL_BRIGHT : packedLight;
				// Swing arm + binocular bridge
				emitBox(vc, m, nm, -0.018f, -0.085f, -0.055f, 0.018f, 0.012f, 0.005f, bridgeMetal, packedLight, p, n);
				emitBox(vc, m, nm, -0.105f, -0.108f, -0.068f, 0.105f, -0.072f, -0.036f, bridgeMetal, packedLight, p, n);
				// Left & right optical tubes
				emitBox(vc, m, nm, -0.120f, -0.132f, -0.125f, -0.038f, -0.056f, -0.025f, housingDark, packedLight, p, n);
				emitBox(vc, m, nm, 0.038f, -0.132f, -0.125f, 0.120f, -0.056f, -0.025f, housingDark, packedLight, p, n);
				// Glowing green phosphor ocular lenses (visible to peers when NVG active!)
				emitBox(vc, m, nm, -0.106f, -0.118f, -0.129f, -0.052f, -0.070f, -0.124f, lensCol, lensLight, p, n);
				emitBox(vc, m, nm, 0.052f, -0.118f, -0.129f, 0.106f, -0.070f, -0.124f, lensCol, lensLight, p, n);
			}
		);
		poseStack.popPose();
	}

	/**
	 * True when the local player has an active timed gear animation or has their backpack pulled open in front.
	 */
	public static boolean isActiveGearAnimationOrOpenBackpack() {
		PlayerGearSync local = Sector0ClientMod.worldState().localPlayerGear().orElse(null);
		if (local == null) {
			return false;
		}
		if (local.activeActionKind() != Sector0Messages.GEAR_ACTION_NONE) {
			return true;
		}
		return (local.gearFlags() & Sector0Messages.GEAR_FLAG_BACKPACK_OPEN) != 0 && !local.backpackId().isEmpty();
	}

	/**
	 * True when the local player has an active 1st-person gear animation (helmet/vest/plate/backpack action),
	 * has their backpack pulled open in front of them, or is holding a Block 5 gear item in hand.
	 */
	public static boolean shouldHandleFirstPersonGear(ItemStack mainStack, ItemStack offStack) {
		if (isActiveGearAnimationOrOpenBackpack()) {
			return true;
		}
		String mainId = EquipmentAssetRegistry.resolveHeldItemId(mainStack).orElse(null);
		if (EquipmentAssetRegistry.isGearItemId(mainId)) {
			return true;
		}
		String offId = EquipmentAssetRegistry.resolveHeldItemId(offStack).orElse(null);
		return EquipmentAssetRegistry.isGearItemId(offId);
	}

	/**
	 * Renders rich two-handed 1st-person animations for helmet don/doff, vest pull-over/Velcro cinch,
	 * 5A front/back plate swap (animated flap + sliding plate), pull-off-back open backpack ({@code -105 deg flap_top}),
	 * and idle held 3D gear items using {@link FirstPersonArmRenderer}'s 2-segment player arms.
	 */
	public static void submitFirstPersonGear(
		float partialTicks,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		PlayerRenderState playerState,
		FirstPersonHandsAndItemsRenderState fph
	) {
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.player == null || playerState == null || playerState.avatarRenderState == null) {
			return;
		}
		AvatarRenderState avatar = playerState.avatarRenderState;
		Identifier skinTex = avatar.skin != null ? avatar.skin.body().texturePath() : null;
		int packedLight = avatar.lightCoords;
		ClientWorldState ws = Sector0ClientMod.worldState();
		PlayerGearSync sync = ws.localPlayerGear().orElse(null);
		GearAssetRegistry assetsReg = Sector0ClientMod.gearAssetRegistry();
		GearClientState gearState = Sector0ClientMod.gearClientState();
		EntityGearAnim anim = gearState.stateFor(mc.player.getId());

		int act = sync != null ? sync.activeActionKind() : Sector0Messages.GEAR_ACTION_NONE;
		float t = anim.smoothActionT;
		boolean bpOpen = sync != null
			&& (sync.gearFlags() & Sector0Messages.GEAR_FLAG_BACKPACK_OPEN) != 0
			&& !sync.backpackId().isEmpty();

		// A) Active timed gear animation or open backpack held in lower-front 1P view
		if (act != Sector0Messages.GEAR_ACTION_NONE || bpOpen) {
			poseStack.pushPose();
			if (act == Sector0Messages.GEAR_ACTION_EQUIP_HELMET || act == Sector0Messages.GEAR_ACTION_UNEQUIP_HELMET) {
				submitFirstPersonHelmetAnim(poseStack, collector, avatar, skinTex, packedLight, sync, anim, gearState, assetsReg, act, t);
			} else if (act == Sector0Messages.GEAR_ACTION_EQUIP_VEST || act == Sector0Messages.GEAR_ACTION_UNEQUIP_VEST) {
				submitFirstPersonVestAnim(poseStack, collector, avatar, skinTex, packedLight, sync, anim, gearState, assetsReg, act, t);
			} else if (act == Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE
				|| act == Sector0Messages.GEAR_ACTION_SWAP_BACK_PLATE
				|| act == Sector0Messages.GEAR_ACTION_REMOVE_FRONT_PLATE
				|| act == Sector0Messages.GEAR_ACTION_REMOVE_BACK_PLATE) {
				submitFirstPersonPlateSwapAnim(poseStack, collector, avatar, skinTex, packedLight, sync, anim, gearState, assetsReg, act, t);
			} else {
				submitFirstPersonBackpackAnim(poseStack, collector, avatar, skinTex, packedLight, sync, anim, gearState, assetsReg, act, t, bpOpen);
			}
			poseStack.popPose();
			return;
		}

		// B) Holding a Block 5 gear item in hand (idle centroid-centered volumetric 3D inspection pose with exterior 2-segment arm grips)
		ItemStack mainStack = fph != null && fph.mainHandItem != null ? fph.mainHandItem : ItemStack.EMPTY;
		ItemStack offStack = fph != null && fph.offHandItem != null ? fph.offHandItem : ItemStack.EMPTY;
		String heldId = EquipmentAssetRegistry.resolveHeldItemId(mainStack)
			.filter(EquipmentAssetRegistry::isGearItemId)
			.orElseGet(() -> EquipmentAssetRegistry.resolveHeldItemId(offStack)
				.filter(EquipmentAssetRegistry::isGearItemId).orElse(""));
		GearAssets held = assetsReg.tryGet(heldId).orElse(null);
		if (held == null) {
			return;
		}
		EquipmentWorldRenderer.GeoBounds bounds = EquipmentWorldRenderer.computeGeoModelBounds(
			held.geo(), held.unitsPerMeter(), Map.of()
		);
		float bob = (float) Math.sin(System.currentTimeMillis() * 0.0022) * 0.010f;
		poseStack.pushPose();
		float tx = 0.0f;
		float ty = -0.16f + bob;
		float tz = -0.66f;
		float scale = 0.56f;
		float pitch = 14.0f;
		float yaw = 166.0f;
		if (GearAssetRegistry.isPlate(heldId)) {
			ty = -0.14f + bob;
			tz = -0.58f;
			scale = 0.72f;
			pitch = 10.0f;
			yaw = 170.0f;
		} else if (GearAssetRegistry.isHelmet(heldId)) {
			ty = -0.165f + bob;
			tz = -0.64f;
			scale = 0.60f;
			pitch = 12.0f;
			yaw = 158.0f;
		} else if (GearAssetRegistry.isBackpack(heldId)) {
			ty = -0.17f + bob;
			tz = -0.72f;
			scale = 0.52f;
			pitch = 16.0f;
			yaw = 14.0f;
		}

		// Anchor BOTH 2-segment hands hugging the exterior left/right rims cleanly above the HUD with ZERO air gap or piercing!
		float exteriorGripX = Math.clamp(bounds.halfSpanX() * scale + 0.014f, 0.115f, 0.235f);
		float gripY = ty - bounds.halfSpanY() * scale * 0.14f;
		float gripZ = tz + bounds.halfSpanZ() * scale * 0.12f;
		FirstPersonArmRenderer.submitFirstPersonTwoSegmentArms(
			poseStack, collector, avatar, skinTex, packedLight,
			new Vector3f(0.42f, -0.48f, -0.04f), new Vector3f(exteriorGripX, gripY, gripZ),
			new Vector3f(-0.42f, -0.48f, -0.04f), new Vector3f(-exteriorGripX, gripY, gripZ),
			0.0f, false
		);
		poseStack.translate(tx, ty, tz);
		poseStack.rotateDegrees(Axis.YP, yaw);
		poseStack.rotateDegrees(Axis.XP, pitch);
		poseStack.scale(scale, scale, scale);
		poseStack.translate(-bounds.centerX(), -bounds.centerY(), -bounds.centerZ());
		Map<String, Matrix4f> mats = EquipmentWorldRenderer.resolveEquipmentBones(held.geo(), held.unitsPerMeter(), Map.of());
		submitGeoGear(poseStack, collector, held, mats, Set.of(), packedLight, 0xFFFFFFFF);
		poseStack.popPose();
	}

	/**
	 * Renders a Block 5 gear item (helmet, vest, ballistic plate, or backpack) held idle in a 3P player's
	 * articulated 11-bone hands — welded cleanly between {@code skel.rightWristPos()} and {@code skel.leftWristPos()}.
	 */
	public static boolean submitThirdPersonHeldGearArticulated(
		ArticulatedSkeleton11 skel,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		String heldGearId,
		int packedLight,
		int tintArgb
	) {
		if (skel == null || !EquipmentAssetRegistry.isGearItemId(heldGearId)) {
			return false;
		}
		GearAssets held = Sector0ClientMod.gearAssetRegistry().tryGet(heldGearId).orElse(null);
		if (held == null) {
			return false;
		}
		EquipmentWorldRenderer.GeoBounds bounds = EquipmentWorldRenderer.computeGeoModelBounds(
			held.geo(), held.unitsPerMeter(), Map.of()
		);
		Vector3f rWrist = skel.rightWristPos();
		Vector3f lWrist = skel.leftWristPos();
		Vector3f mid = new Vector3f(rWrist).add(lWrist).mul(0.5f);
		Vector3f fwd = skel.torsoForwardDir();
		Vector3f up = skel.torsoUpDir();
		Vector3f right = new Vector3f(rWrist).sub(lWrist);
		if (right.lengthSquared() < 1e-4f) {
			right.set(fwd).cross(up);
		}
		right.normalize();
		Vector3f orthoFwd = new Vector3f(up).cross(right);
		if (orthoFwd.lengthSquared() < 1e-4f) {
			orthoFwd.set(fwd);
		} else {
			orthoFwd.normalize();
		}
		if (orthoFwd.dot(fwd) < 0.0f) {
			orthoFwd.negate();
		}
		Vector3f orthoUp = new Vector3f(right).cross(orthoFwd).normalize();

		float scale = GearAssetRegistry.isPlate(heldGearId) ? 0.78f
			: (GearAssetRegistry.isHelmet(heldGearId) ? 0.76f
				: (GearAssetRegistry.isBackpack(heldGearId) ? 0.64f : 0.68f));
		float fwdOffset = bounds.halfSpanZ() * scale + 0.035f;
		mid.fma(fwdOffset, orthoFwd);

		Matrix3f basis = new Matrix3f(right, orthoUp, new Vector3f(orthoFwd).negate());
		Quaternionf rot = new Quaternionf().setFromNormalized(basis);
		poseStack.pushPose();
		poseStack.translate(mid.x, mid.y, mid.z);
		poseStack.rotate(rot);
		if (GearAssetRegistry.isBackpack(heldGearId)) {
			poseStack.rotateDegrees(Axis.YP, 180.0f);
		}
		poseStack.rotateDegrees(Axis.XP, -14.0f);
		poseStack.scale(scale, scale, scale);
		poseStack.translate(-bounds.centerX(), -bounds.centerY(), -bounds.centerZ());
		Map<String, Matrix4f> mats = EquipmentWorldRenderer.resolveEquipmentBones(held.geo(), held.unitsPerMeter(), Map.of());
		submitGeoGear(poseStack, collector, held, mats, Set.of(), packedLight, tintArgb);
		poseStack.popPose();
		return true;
	}

	private static void submitFirstPersonHelmetAnim(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderState avatar,
		Identifier skinTex,
		int packedLight,
		PlayerGearSync sync,
		EntityGearAnim anim,
		GearClientState gearState,
		GearAssetRegistry assetsReg,
		int act,
		float t
	) {
		boolean equip = act == Sector0Messages.GEAR_ACTION_EQUIP_HELMET;
		String id = resolveActiveModelId(
			sync != null ? sync.helmetId() : "", anim.prevHelmetId, gearState.pendingLocalItemHint(),
			equip, !equip, GearAssetRegistry::isHelmet
		);
		GearAssets helmet = assetsReg.tryGet(id).orElse(null);
		float lift = equip ? GearClientState.smoothstep(0.05f, 0.78f, t) : (1.0f - GearClientState.smoothstep(0.12f, 0.90f, t));
		float y = -0.42f + 0.68f * lift;
		float z = -0.64f + 0.14f * lift;
		float pitch = 22.0f - 30.0f * lift;

		// Both 2-segment arms gripping helmet brim sides as it lifts onto (or off) head
		FirstPersonArmRenderer.submitFirstPersonTwoSegmentArms(
			poseStack, collector, avatar, skinTex, packedLight,
			new Vector3f(0.38f, -0.42f, -0.02f), new Vector3f(0.20f, y + 0.08f, z + 0.05f),
			new Vector3f(-0.38f, -0.42f, -0.02f), new Vector3f(-0.20f, y + 0.08f, z + 0.05f),
			0.0f, false
		);
		if (helmet != null) {
			poseStack.pushPose();
			poseStack.translate(0.0f, y, z);
			poseStack.rotateDegrees(Axis.XP, pitch);
			poseStack.scale(0.72f, 0.72f, 0.72f);
			Map<String, Matrix4f> mats = EquipmentWorldRenderer.resolveEquipmentBones(helmet.geo(), helmet.unitsPerMeter(), Map.of());
			submitGeoGear(poseStack, collector, helmet, mats, Set.of(), packedLight, 0xFFFFFFFF);
			poseStack.popPose();
		}
	}

	private static void submitFirstPersonVestAnim(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderState avatar,
		Identifier skinTex,
		int packedLight,
		PlayerGearSync sync,
		EntityGearAnim anim,
		GearClientState gearState,
		GearAssetRegistry assetsReg,
		int act,
		float t
	) {
		boolean equip = act == Sector0Messages.GEAR_ACTION_EQUIP_VEST;
		String id = resolveActiveModelId(
			sync != null ? sync.vestId() : "", anim.prevVestId, gearState.pendingLocalItemHint(),
			equip, !equip, GearAssetRegistry::isVest
		);
		GearAssets vest = assetsReg.tryGet(id).orElse(null);
		float phase = equip ? t : (1.0f - t);
		// Rise in front (0..0.42), pass overhead/settle down onto torso (0.42..0.72), hands cinch cummerbund inward (0.72..1.0)
		float rise = (float) Math.sin(Math.clamp(phase / 0.72f, 0.0f, 1.0f) * Math.PI);
		float cinch = GearClientState.smoothstep(0.68f, 0.96f, phase);
		float vestY = -0.68f + 0.56f * rise - 0.18f * cinch;
		float vestZ = -0.64f + 0.22f * cinch;
		float handX = 0.24f - 0.11f * cinch;
		float handY = -0.34f + 0.42f * rise - 0.08f * cinch;

		FirstPersonArmRenderer.submitFirstPersonTwoSegmentArms(
			poseStack, collector, avatar, skinTex, packedLight,
			new Vector3f(0.38f, -0.44f, -0.02f), new Vector3f(handX, handY, vestZ + 0.12f),
			new Vector3f(-0.38f, -0.44f, -0.02f), new Vector3f(-handX, handY, vestZ + 0.12f),
			0.0f, false
		);
		if (vest != null) {
			poseStack.pushPose();
			poseStack.translate(0.0f, vestY, vestZ);
			poseStack.rotateDegrees(Axis.YP, 180.0f);
			poseStack.rotateDegrees(Axis.XP, 12.0f * (1.0f - cinch));
			poseStack.scale(0.68f, 0.68f, 0.68f);
			float flare = 32.0f * (1.0f - cinch) * DEG_TO_RAD;
			Map<String, BoneMotion> motions = Map.of(
				"cummerbund_left", new BoneMotion(0, 0, 0, 0, -flare, 0),
				"cummerbund_right", new BoneMotion(0, 0, 0, 0, flare, 0)
			);
			Map<String, Matrix4f> mats = EquipmentWorldRenderer.resolveEquipmentBones(vest.geo(), vest.unitsPerMeter(), motions);
			submitGeoGear(poseStack, collector, vest, mats, Set.of(), packedLight, 0xFFFFFFFF);
			poseStack.popPose();
		}
	}

	private static void submitFirstPersonPlateSwapAnim(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderState avatar,
		Identifier skinTex,
		int packedLight,
		PlayerGearSync sync,
		EntityGearAnim anim,
		GearClientState gearState,
		GearAssetRegistry assetsReg,
		int act,
		float t
	) {
		boolean back = act == Sector0Messages.GEAR_ACTION_SWAP_BACK_PLATE
			|| act == Sector0Messages.GEAR_ACTION_REMOVE_BACK_PLATE;
		boolean removing = act == Sector0Messages.GEAR_ACTION_REMOVE_FRONT_PLATE
			|| act == Sector0Messages.GEAR_ACTION_REMOVE_BACK_PLATE;
		String vestId = sync != null && !sync.vestId().isEmpty() ? sync.vestId() : EquipmentAssetRegistry.ID_VEST_6B45;
		GearAssets vest = assetsReg.tryGet(vestId).orElse(null);

		PlateSwapKinematics kin = GearClientState.computePlateSwapKinematics(t, removing, back);
		String plateId = back
			? (sync != null ? sync.backPlateId() : "")
			: (sync != null ? sync.frontPlateId() : "");
		if (kin.showNewPlate() && GearAssetRegistry.isPlate(gearState.pendingLocalItemHint())) {
			plateId = gearState.pendingLocalItemHint();
		} else if ((plateId == null || plateId.isEmpty()) && !removing && GearAssetRegistry.isPlate(gearState.pendingLocalItemHint())) {
			plateId = gearState.pendingLocalItemHint();
		}
		GearAssets plate = assetsReg.tryGet(plateId).orElse(null);

		// Position carrier cleanly above the hotbar so BOTH extracted old plate & inserted new plate stay squarely in frame!
		float carrierX = 0.0f;
		float carrierY = -0.34f;
		float carrierZ = -0.68f;
		float scale = 0.66f;

		// Left hand grips & lifts flap_front/back, then slaps shut; right hand extracts old plate & pushes new plate up
		float flapHold = Math.clamp(kin.flapOpenDeg() / 115.0f, 0.0f, 1.0f);
		Vector3f leftWrist = new Vector3f(-0.15f, -0.16f + 0.12f * flapHold, -0.46f + 0.04f * flapHold);
		float plateYNorm = kin.plateSlideY_u() / UNITS_PER_M * scale;
		float plateZNorm = Math.abs(kin.plateSlideZ_u()) / UNITS_PER_M * scale;
		Vector3f rightWrist = new Vector3f(
			0.14f + 0.05f * (kin.showNewPlate() ? 0.35f : 0.85f),
			-0.08f + plateYNorm * 0.90f,
			-0.44f + plateZNorm * 0.45f
		);

		FirstPersonArmRenderer.submitFirstPersonTwoSegmentArms(
			poseStack, collector, avatar, skinTex, packedLight,
			new Vector3f(0.36f, -0.46f, -0.02f), rightWrist,
			new Vector3f(-0.36f, -0.46f, -0.02f), leftWrist,
			0.0f, false
		);

		if (vest != null) {
			poseStack.pushPose();
			poseStack.translate(carrierX, carrierY, carrierZ);
			// Face the pocket being worked directly toward the camera (front = 180 deg, back = 0 deg)
			poseStack.rotateDegrees(Axis.YP, back ? 0.0f : 180.0f);
			poseStack.rotateDegrees(Axis.XP, back ? -18.0f : 18.0f);
			poseStack.scale(scale, scale, scale);

			Map<String, BoneMotion> motions = new HashMap<>();
			if (!back) {
				motions.put("flap_front", new BoneMotion(0, 0, 0, -kin.flapOpenDeg() * DEG_TO_RAD, 0, 0));
			} else {
				motions.put("flap_back", new BoneMotion(0, 0, 0, kin.flapOpenDeg() * DEG_TO_RAD, 0, 0));
			}
			Map<String, Matrix4f> vMats = EquipmentWorldRenderer.resolveEquipmentBones(vest.geo(), vest.unitsPerMeter(), motions);
			submitGeoGear(poseStack, collector, vest, vMats, Set.of(), packedLight, 0xFFFFFFFF);

			if (plate != null && kin.plateVisible()) {
				poseStack.pushPose();
				float py = (13.5f + kin.plateSlideY_u()) / UNITS_PER_M;
				float pz = ((back ? 5.2f : -5.2f) + kin.plateSlideZ_u()) / UNITS_PER_M;
				poseStack.translate(0.0f, py, pz);
				poseStack.scale(1.04f, 1.04f, 1.04f);
				Map<String, Matrix4f> pMats = EquipmentWorldRenderer.resolveEquipmentBones(plate.geo(), plate.unitsPerMeter(), Map.of());
				submitGeoGear(poseStack, collector, plate, pMats, Set.of(), packedLight, 0xFFFFFFFF);
				poseStack.popPose();
			}
			poseStack.popPose();
		}
	}

	private static void submitFirstPersonBackpackAnim(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		AvatarRenderState avatar,
		Identifier skinTex,
		int packedLight,
		PlayerGearSync sync,
		EntityGearAnim anim,
		GearClientState gearState,
		GearAssetRegistry assetsReg,
		int act,
		float t,
		boolean bpOpen
	) {
		String id = resolveActiveModelId(
			sync != null ? sync.backpackId() : "", anim.prevBackpackId, gearState.pendingLocalItemHint(),
			act == Sector0Messages.GEAR_ACTION_EQUIP_BACKPACK,
			act == Sector0Messages.GEAR_ACTION_UNEQUIP_BACKPACK,
			GearAssetRegistry::isBackpack
		);
		GearAssets bp = assetsReg.tryGet(id).orElse(null);

		float pullT = anim.backpackPullT;
		float flapDeg = anim.backpackFlapDeg;
		if (act == Sector0Messages.GEAR_ACTION_EQUIP_BACKPACK) {
			pullT = 1.0f - GearClientState.smoothstep(0.05f, 0.90f, t);
			flapDeg = 0.0f;
		} else if (act == Sector0Messages.GEAR_ACTION_UNEQUIP_BACKPACK) {
			pullT = GearClientState.smoothstep(0.05f, 0.90f, t);
			flapDeg = 0.0f;
		} else if (bpOpen && act == Sector0Messages.GEAR_ACTION_NONE) {
			pullT = 1.0f;
			flapDeg = 105.0f;
		}

		// Swing from right-shoulder off-screen into centered lower-front 1P view cleanly below BackpackScreen!
		float s = GearClientState.smoothstep(0.0f, 1.0f, pullT);
		float tx = 0.62f * (1.0f - s);
		float ty = -0.64f - 0.14f * (1.0f - s);
		float tz = -0.75f + 0.16f * (1.0f - s);
		float yawDeg = -64.0f * (1.0f - s);
		float pitchDeg = -28.0f * s - 8.0f * (1.0f - s);
		float scale = 0.64f;

		// Left hand unzips & holds flap open; right hand supports right side of pack body
		float zipSweep = (act == Sector0Messages.GEAR_ACTION_OPEN_BACKPACK || act == Sector0Messages.GEAR_ACTION_CLOSE_BACKPACK)
			? (float) Math.sin(t * Math.PI) * 0.14f
			: 0.0f;
		Vector3f rWrist = new Vector3f(tx + 0.22f, ty + 0.34f, tz + 0.08f);
		Vector3f lWrist = new Vector3f(tx - 0.20f + zipSweep, ty + 0.36f + (flapDeg / 105.0f) * 0.08f, tz + 0.06f);

		FirstPersonArmRenderer.submitFirstPersonTwoSegmentArms(
			poseStack, collector, avatar, skinTex, packedLight,
			new Vector3f(0.38f, -0.48f, -0.02f), rWrist,
			new Vector3f(-0.38f, -0.48f, -0.02f), lWrist,
			0.0f, false
		);

		if (bp != null) {
			poseStack.pushPose();
			poseStack.translate(tx, ty, tz);
			poseStack.rotateDegrees(Axis.YP, yawDeg);
			poseStack.rotateDegrees(Axis.XP, pitchDeg);
			poseStack.scale(scale, scale, scale);

			Map<String, BoneMotion> motions = new HashMap<>();
			if (flapDeg > 0.5f) {
				motions.put("flap_top", new BoneMotion(0, 0, 0, -flapDeg * DEG_TO_RAD, 0, 0));
			}
			Map<String, Matrix4f> mats = EquipmentWorldRenderer.resolveEquipmentBones(bp.geo(), bp.unitsPerMeter(), motions);
			submitGeoGear(poseStack, collector, bp, mats, Set.of("strap_left", "strap_right"), packedLight, 0xFFFFFFFF);
			poseStack.popPose();
		}
	}

	private static String resolveActiveModelId(
		String currentId,
		String prevId,
		String pendingHint,
		boolean isEquipping,
		boolean isUnequipping,
		java.util.function.Predicate<String> kindCheck
	) {
		return resolveActiveModelId(currentId, prevId, pendingHint, isEquipping, isUnequipping, kindCheck, "");
	}

	private static String resolveActiveModelId(
		String currentId,
		String prevId,
		String pendingHint,
		boolean isEquipping,
		boolean isUnequipping,
		java.util.function.Predicate<String> kindCheck,
		String equipFallbackId
	) {
		if (isEquipping && pendingHint != null && kindCheck.test(pendingHint)) {
			return pendingHint;
		}
		if (currentId != null && !currentId.isEmpty() && kindCheck.test(currentId)) {
			return currentId;
		}
		if (isEquipping && equipFallbackId != null && kindCheck.test(equipFallbackId)) {
			return equipFallbackId;
		}
		if (isUnequipping && prevId != null && kindCheck.test(prevId)) {
			return prevId;
		}
		return "";
	}

	private static void submitGeoGear(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		GearAssets assets,
		Map<String, Matrix4f> boneMats,
		Set<String> hiddenBones,
		int packedLight,
		int tintArgb
	) {
		GeoModel geo = assets.geo();
		Set<String> hidden = hiddenBones != null ? hiddenBones : Set.of();
		float unitsPerMeter = assets.unitsPerMeter();
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(assets.textureId()),
			(pose, vc) -> {
				Matrix4f basePose = pose.pose();
				Matrix3f baseNorm = pose.normal();
				Matrix4f worldMat = new Matrix4f();
				Matrix3f normalMat = new Matrix3f();
				Matrix3f boneRot = new Matrix3f();
				Vector3f pos = new Vector3f();
				Vector3f norm = new Vector3f();
				for (GeoBone bone : geo.bones()) {
					if (hidden.contains(bone.name()) || bone.quads().isEmpty()) {
						continue;
					}
					Matrix4f bm = boneMats.get(bone.name());
					if (bm == null) {
						continue;
					}
					worldMat.set(basePose).mul(bm);
					bm.get3x3(boneRot);
					normalMat.set(baseNorm).mul(boneRot).scale(unitsPerMeter);
					Sector0WorldRenderer.emitQuads(vc, bone.quads(), worldMat, normalMat, packedLight, tintArgb, pos, norm);
				}
			}
		);
	}

	/**
	 * Submits volumetric 3D Blockbench helmet &amp; plate carrier welded directly onto a living tactical NPC's
	 * 11-bone {@link ArticulatedSkeleton11} (identical to {@link #submitArticulatedPlayerGear}).
	 */
	public static void submitArticulatedNpcGear(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		ArticulatedSkeleton11 skel,
		int helmetVisualId,
		int vestVisualId,
		int packedLight,
		int tintArgb
	) {
		if (skel == null || poseStack == null || collector == null) {
			return;
		}
		GearAssetRegistry assetsReg = Sector0ClientMod.gearAssetRegistry();
		if (helmetVisualId > 0) {
			String helmetId = helmetVisualId == Sector0Messages.NPC_HELMET_VISUAL_FAST
				? EquipmentAssetRegistry.ID_HELMET_OPSCORE_FAST
				: EquipmentAssetRegistry.ID_HELMET_6B47;
			GearAssets helmet = assetsReg.tryGet(helmetId).orElse(null);
			if (helmet != null) {
				poseStack.pushPose();
				poseStack.mulPose(skel.headM());
				Map<String, Matrix4f> hMats = EquipmentWorldRenderer.resolveEquipmentBones(
					helmet.geo(), helmet.unitsPerMeter(), Map.of()
				);
				submitGeoGear(poseStack, collector, helmet, hMats, Set.of(), packedLight, tintArgb);
				poseStack.popPose();
			}
		}
		if (vestVisualId > 0) {
			String vestId = vestVisualId == Sector0Messages.NPC_VEST_VISUAL_JPC
				? EquipmentAssetRegistry.ID_VEST_JPC_AVS
				: EquipmentAssetRegistry.ID_VEST_6B45;
			GearAssets vest = assetsReg.tryGet(vestId).orElse(null);
			if (vest != null) {
				poseStack.pushPose();
				poseStack.mulPose(skel.torsoM());
				Map<String, Matrix4f> vMats = EquipmentWorldRenderer.resolveEquipmentBones(
					vest.geo(), vest.unitsPerMeter(), Map.of()
				);
				submitGeoGear(poseStack, collector, vest, vMats, Set.of(), packedLight, tintArgb);
				poseStack.popPose();
			}
		}
	}

	/**
	 * Submits volumetric 3D Blockbench helmets ({@code 6B47}/{@code Ops-Core FAST}) and plate carriers
	 * ({@code 6B45}/{@code JPC/AVS}) welded onto armored {@link com.sector0.client.vfx.RagdollNpcManager} NPCs.
	 */
	public static void submitNpcGearAttachments(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		net.minecraft.world.phys.Vec3 cam,
		net.minecraft.client.multiplayer.ClientLevel level,
		boolean flirActive,
		java.util.List<com.sector0.client.vfx.RagdollNpcManager.NpcGearAttachment> attachments
	) {
		if (poseStack == null || collector == null || cam == null || attachments == null || attachments.isEmpty()) {
			return;
		}
		GearAssetRegistry reg = Sector0ClientMod.gearAssetRegistry();
		for (var att : attachments) {
			String itemId;
			if (att.isHelmet()) {
				itemId = att.visualId() == Sector0Messages.NPC_HELMET_VISUAL_FAST
					? EquipmentAssetRegistry.ID_HELMET_OPSCORE_FAST
					: EquipmentAssetRegistry.ID_HELMET_6B47;
			} else {
				itemId = att.visualId() == Sector0Messages.NPC_VEST_VISUAL_JPC
					? EquipmentAssetRegistry.ID_VEST_JPC_AVS
					: EquipmentAssetRegistry.ID_VEST_6B45;
			}
			GearAssets assets = reg.tryGet(itemId).orElse(null);
			if (assets == null) {
				continue;
			}
			int light = flirActive
				? LightCoordsUtil.FULL_BRIGHT
				: (level != null ? Sector0WorldRenderer.sampleWorldLight(level, att.x(), att.y(), att.z()) : LightCoordsUtil.FULL_BRIGHT);
			int tint = flirActive ? (att.livingWarm() ? 0xFFDCDCDC : 0xFF888888) : 0xFFFFFFFF;
			Map<String, Matrix4f> mats = EquipmentWorldRenderer.resolveEquipmentBones(
				assets.geo(), assets.unitsPerMeter(), Map.of()
			);
			poseStack.pushPose();
			poseStack.translate(att.x() - cam.x, att.y() - cam.y, att.z() - cam.z);
			poseStack.mulPose(new Matrix4f().rotation(att.rotation()));
			// RagdollNpcManager faces +Z forward; flip 180 deg Y to match Blockbench -Z forward!
			poseStack.rotateDegrees(Axis.YP, 180.0f);
			if (att.isHelmet()) {
				poseStack.translate(0.0f, -0.23f, 0.0f);
				poseStack.scale(1.04f, 1.04f, 1.04f);
			} else {
				poseStack.translate(0.0f, -0.36f, 0.0f);
				poseStack.scale(1.06f, 1.02f, 1.08f);
			}
			submitGeoGear(poseStack, collector, assets, mats, Set.of(), light, tint);
			poseStack.popPose();
		}
	}

	private static Identifier resolveWhiteTexture() {
		if (Minecraft.getInstance() != null) {
			var atlas = Sector0ClientMod.decalAtlas();
			atlas.ensureUploaded();
			return atlas.solidWhiteTextureId();
		}
		return FALLBACK_WHITE_TEX;
	}

	private static int multiplyTint(int argb, int tint) {
		if (tint == 0xFFFFFFFF) {
			return argb;
		}
		int a = (argb >>> 24) & 0xFF;
		int r = (((argb >>> 16) & 0xFF) * ((tint >>> 16) & 0xFF)) / 255;
		int g = (((argb >>> 8) & 0xFF) * ((tint >>> 8) & 0xFF)) / 255;
		int b = ((argb & 0xFF) * (tint & 0xFF)) / 255;
		return (a << 24) | (r << 16) | (g << 8) | b;
	}

	private static void emitBox(
		VertexConsumer vc, Matrix4f m, Matrix3f nm,
		float x0, float y0, float z0, float x1, float y1, float z1,
		int argb, int light, Vector3f p, Vector3f n
	) {
		emitQuad(vc, m, nm, x0, y1, z0, x0, y1, z1, x1, y1, z1, x1, y1, z0, 0, 1, 0, argb, light, p, n);
		emitQuad(vc, m, nm, x0, y0, z0, x1, y0, z0, x1, y0, z1, x0, y0, z1, 0, -1, 0, argb, light, p, n);
		emitQuad(vc, m, nm, x0, y0, z0, x0, y1, z0, x1, y1, z0, x1, y0, z0, 0, 0, -1, argb, light, p, n);
		emitQuad(vc, m, nm, x0, y0, z1, x1, y0, z1, x1, y1, z1, x0, y1, z1, 0, 0, 1, argb, light, p, n);
		emitQuad(vc, m, nm, x0, y0, z0, x0, y0, z1, x0, y1, z1, x0, y1, z0, -1, 0, 0, argb, light, p, n);
		emitQuad(vc, m, nm, x1, y0, z0, x1, y1, z0, x1, y1, z1, x1, y0, z1, 1, 0, 0, argb, light, p, n);
	}

	private static void emitQuad(
		VertexConsumer vc, Matrix4f m, Matrix3f nm,
		float ax, float ay, float az, float bx, float by, float bz,
		float cx, float cy, float cz, float dx, float dy, float dz,
		float nx, float ny, float nz, int argb, int light, Vector3f p, Vector3f n
	) {
		nm.transform(n.set(nx, ny, nz)).normalize();
		m.transformPosition(p.set(ax, ay, az));
		vc.addVertex(p.x, p.y, p.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, n.x, n.y, n.z);
		m.transformPosition(p.set(bx, by, bz));
		vc.addVertex(p.x, p.y, p.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, n.x, n.y, n.z);
		m.transformPosition(p.set(cx, cy, cz));
		vc.addVertex(p.x, p.y, p.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, n.x, n.y, n.z);
		m.transformPosition(p.set(dx, dy, dz));
		vc.addVertex(p.x, p.y, p.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, light, n.x, n.y, n.z);
	}
}
