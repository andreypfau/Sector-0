package com.sector0.client.weapon;

import com.mojang.blaze3d.vertex.PoseStack;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.uav.UavCameraState;
import com.sector0.client.vfx.Sector0VfxRenderer;
import com.sector0.client.weapon.WeaponSpecLoader.AttachSlotKind;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import org.joml.Matrix4f;
import org.joml.Vector3f;

/**
 * Renders Sector-0 firearm optic reticles and anti-cheat Iris 2D HUD blinding glare fallback:
 * <ul>
 *   <li>Parallax-free collimator reticles ({@code 1P87} &amp; {@code EOTech EXPS3}) clipped strictly
 *       inside the 3D optic glass lens window, floating honestly on the bore line during recoil/sway
 *       and auto-dimmed under infantry NVG.</li>
 *   <li>Crisp ocular BDC scope reticles ({@code 1P78 Kashtan 2.8×} &amp; {@code ACOG TA31 4.0×}) when
 *       ADS {@code > 0.72} (disabled when {@code ACOG} backup 1× top irons are active!).</li>
 *   <li>2D HUD veiling glare + starburst fallback whenever Iris external shaders disable post-passes.</li>
 * </ul>
 */
public final class WeaponOpticReticleRenderer {
	public static final Identifier RETICLE_1P87 =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "textures/vfx/reticle_1p87.png");
	public static final Identifier RETICLE_EOTECH =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "textures/vfx/reticle_eotech.png");
	public static final Identifier RETICLE_1P78 =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "textures/vfx/reticle_1p78.png");
	public static final Identifier RETICLE_ACOG =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "textures/vfx/reticle_acog.png");
	public static final Identifier GLARE_STARBURST =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "textures/vfx/glare_starburst.png");

	public static final float MAGNIFIED_SCOPE_ADS_THRESHOLD = 0.72f;

	private WeaponOpticReticleRenderer() {
	}

	public static boolean isCollimatorOptic(String opticId) {
		return "optic_1p87".equals(opticId) || "optic_eotech_exps3".equals(opticId);
	}

	public static boolean isMagnifiedScope(String opticId) {
		return "optic_1p78_kashtan".equals(opticId) || "optic_acog_ta31".equals(opticId);
	}

	/**
	 * True once a magnified ocular scope ({@code 1P78} / {@code ACOG}) is fully engaged in ADS
	 * (not backup 1x irons, not customize mode) so the 2D ocular reticle &amp; vignette take over cleanly
	 * and the 3D 1st-person rifle/scope mesh hides instead of blocking the sight picture.
	 */
	public static boolean isMagnifiedScopeOverlayActive(
		String opticId,
		boolean backupIronsActive,
		float adsProgress01,
		boolean customizeMode
	) {
		return !customizeMode
			&& isMagnifiedScope(opticId)
			&& !backupIronsActive
			&& adsProgress01 >= MAGNIFIED_SCOPE_ADS_THRESHOLD;
	}

	public static Identifier reticleTextureFor(String opticId) {
		if (opticId == null) {
			return null;
		}
		return switch (opticId) {
			case "optic_1p87" -> RETICLE_1P87;
			case "optic_eotech_exps3" -> RETICLE_EOTECH;
			case "optic_1p78_kashtan" -> RETICLE_1P78;
			case "optic_acog_ta31" -> RETICLE_ACOG;
			default -> null;
		};
	}

	/**
	 * Projects a parallax-free collimator reticle onto the 3D optic glass lens window in 1st-person view space.
	 * Intersects the camera bore ray with the optic glass plane (infinite-focus collimated projection) and
	 * clips the reticle quad strictly against the optic lens rectangle so recoil/sway slides the reticle
	 * authentically inside the glass frame and hides it past the window rim.
	 */
	public static void submitFirstPersonCollimatorReticle(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		String opticId,
		Matrix4f opticRootMeterMat,
		Matrix4f reticleAnchorGeo,
		boolean nvgActive,
		float adsProgress01
	) {
		if (!isCollimatorOptic(opticId) || opticRootMeterMat == null || reticleAnchorGeo == null) {
			return;
		}
		Identifier tex = reticleTextureFor(opticId);
		if (tex == null) {
			return;
		}

		// Optic glass window half-extents in meters (1P87 narrower circular window, EXPS3 wider rectangular window)
		final float halfW = "optic_eotech_exps3".equals(opticId) ? 0.0145f : 0.0120f;
		final float halfH = "optic_eotech_exps3".equals(opticId) ? 0.0115f : 0.0120f;
		final float reticleHalf = "optic_eotech_exps3".equals(opticId) ? 0.0068f : 0.0056f;
		final Matrix4f lensLocal = new Matrix4f(opticRootMeterMat).mul(reticleAnchorGeo);

		// Auto-dim collimator under NVG so it stays crisp without blooming the green phosphor tube.
		int tintArgb;
		if (nvgActive) {
			tintArgb = 0x9080FF98;
		} else {
			int alpha = Math.clamp(Math.round((0.76f + 0.24f * adsProgress01) * 255.0f), 140, 255);
			tintArgb = (alpha << 24) | 0xFF3A30;
		}
		final int color = tintArgb;

		collector.submitCustomGeometry(
			poseStack,
			Sector0VfxRenderer.additiveEmissiveNoDepthWriteQuads(tex),
			(pose, vc) -> {
				Matrix4f viewFromLens = new Matrix4f(pose.pose()).mul(lensLocal);
				// Transform lens origin and local basis into camera view space (camera at origin, bore = -Z).
				Vector3f centerV = viewFromLens.transformPosition(new Vector3f(0.0f, 0.0f, 0.0f));
				if (!centerV.isFinite() || centerV.z >= -0.02f) {
					return;
				}
				Vector3f rightV = viewFromLens.transformDirection(new Vector3f(1.0f, 0.0f, 0.0f));
				Vector3f upV = viewFromLens.transformDirection(new Vector3f(0.0f, 1.0f, 0.0f));
				Vector3f fwdV = viewFromLens.transformDirection(new Vector3f(0.0f, 0.0f, -1.0f));
				if (rightV.lengthSquared() < 1e-6f || upV.lengthSquared() < 1e-6f || fwdV.lengthSquared() < 1e-6f) {
					return;
				}
				rightV.normalize();
				upV.normalize();
				fwdV.normalize();

				// Parallax-free ray: intersect line from eye along rifle bore (-Z_lens) through eye onto glass plane.
				// The eye offset relative to lens center projected onto (rightV, upV) shifts the reticle so it stays
				// locked to infinity on the rifle's forward axis while clipping cleanly to the lens window bounds!
				float eyeOffX = -centerV.dot(rightV);
				float eyeOffY = -centerV.dot(upV);

				// Clip quad [eyeOffX - r, eyeOffX + r] x [eyeOffY - r, eyeOffY + r] to [-halfW, halfW] x [-halfH, halfH]
				float qx0 = eyeOffX - reticleHalf;
				float qx1 = eyeOffX + reticleHalf;
				float qy0 = eyeOffY - reticleHalf;
				float qy1 = eyeOffY + reticleHalf;

				float cx0 = Math.max(qx0, -halfW);
				float cx1 = Math.min(qx1, halfW);
				float cy0 = Math.max(qy0, -halfH);
				float cy1 = Math.min(qy1, halfH);
				if (cx1 <= cx0 + 1e-5f || cy1 <= cy0 + 1e-5f) {
					return;
				}
				float span = 2.0f * reticleHalf;
				float u0 = (cx0 - qx0) / span;
				float u1 = (cx1 - qx0) / span;
				float v1 = 1.0f - (cy0 - qy0) / span;
				float v0 = 1.0f - (cy1 - qy0) / span;

				Vector3f p0 = new Vector3f(centerV).fma(cx0, rightV).fma(cy0, upV);
				Vector3f p1 = new Vector3f(centerV).fma(cx1, rightV).fma(cy0, upV);
				Vector3f p2 = new Vector3f(centerV).fma(cx1, rightV).fma(cy1, upV);
				Vector3f p3 = new Vector3f(centerV).fma(cx0, rightV).fma(cy1, upV);

				vc.addVertex(p0.x, p0.y, p0.z, color, u0, v1, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 0.0f, 1.0f);
				vc.addVertex(p1.x, p1.y, p1.z, color, u1, v1, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 0.0f, 1.0f);
				vc.addVertex(p2.x, p2.y, p2.z, color, u1, v0, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 0.0f, 1.0f);
				vc.addVertex(p3.x, p3.y, p3.z, color, u0, v0, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 0.0f, 1.0f);
			}
		);
	}

	/**
	 * Renders HUD-layer magnified scope BDC reticle ({@code 1P78} / {@code ACOG} when ADS {@code > 0.72}
	 * and backup 1× irons are NOT active) AND the anti-cheat Iris 2D HUD blinding glare + starburst fallback.
	 */
	public static void renderHudScopeAndIrisFallback(GuiGraphicsExtractor gfx, Minecraft mc, int screenW, int screenH) {
		if (gfx == null || mc == null || UavCameraState.shared().isActive()) {
			return;
		}
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		boolean holding = ws.isHoldingFirearm()
			&& !ws.isCustomizeMode()
			&& Sector0ClientMod.worldState().localSeat().isEmpty();
		if (holding) {
			String opticId = ws.equippedAttachment(AttachSlotKind.OPTIC);
			if (isMagnifiedScopeOverlayActive(opticId, ws.isBackupIronsActive(), ws.adsProgress01(), ws.isCustomizeMode())) {
				renderMagnifiedScopeReticle(gfx, ws, opticId, screenW, screenH);
			}
		}

		// Anti-cheat Iris fallback: when Iris shader pack disables post-passes, draw equivalent 2D glare + starburst!
		if (WeaponShaderBridge.shouldUseIrisHudGlareFallback()) {
			renderIrisHudGlareFallback(gfx, screenW, screenH);
		}
	}

	private static void renderMagnifiedScopeReticle(
		GuiGraphicsExtractor gfx,
		WeaponClientState ws,
		String opticId,
		int screenW,
		int screenH
	) {
		Identifier reticleTex = reticleTextureFor(opticId);
		if (reticleTex == null) {
			return;
		}
		float alpha01 = Math.clamp((ws.adsProgress01() - MAGNIFIED_SCOPE_ADS_THRESHOLD) / (1.0f - MAGNIFIED_SCOPE_ADS_THRESHOLD), 0.0f, 1.0f);
		if (alpha01 <= 0.02f) {
			return;
		}
		WeaponProceduralPhysics phys = ws.physics();
		int shiftX = Math.round(Math.clamp(phys.lagYawDeg() * 1.1f + phys.springRollDeg() * 1.4f, -18.0f, 18.0f));
		int shiftY = Math.round(Math.clamp(phys.springPitchDeg() * 2.4f + phys.lagPitchDeg() * 1.0f, -18.0f, 18.0f));

		int size = Math.max(64, Math.round(Math.min(screenW, screenH) * 0.74f));
		int x0 = (screenW - size) / 2 + shiftX;
		int y0 = (screenH - size) / 2 + shiftY;

		int alpha = Math.clamp(Math.round(alpha01 * 255.0f), 0, 255);
		int tint = ws.isInfantryNvgActive()
			? ((Math.round(alpha * 0.75f) << 24) | 0x98FFA8)
			: ((alpha << 24) | 0xFFFFFF);

		gfx.blit(
			GuiPipeline.TEXTURED,
			reticleTex,
			x0, y0,
			0.0f, 0.0f,
			size, size,
			size, size,
			size, size,
			tint
		);

		// Compact backup 1× reminder for ACOG TA31 when magnified
		if ("optic_acog_ta31".equals(opticId) && alpha01 > 0.6f) {
			String hint = "4×  [Колесо / LCtrl+ПКМ: 1×]";
			gfx.centeredText(Minecraft.getInstance().font, hint, screenW / 2, screenH - 22, 0x99CBD6E2);
		}
	}

	private static void renderIrisHudGlareFallback(GuiGraphicsExtractor gfx, int screenW, int screenH) {
		float glare = WeaponShaderBridge.smoothedGlare01();
		float supp = WeaponShaderBridge.suppression01();
		boolean nvg = WeaponShaderBridge.isNvgActive();

		if (supp > WeaponShaderBridge.ACTIVE_EPS) {
			int edgeAlpha = Math.clamp(Math.round(supp * 0.36f * 255.0f), 0, 140);
			int edgeCol = (edgeAlpha << 24) | 0x05070A;
			int barH = Math.max(8, Math.round(screenH * 0.14f));
			int barW = Math.max(8, Math.round(screenW * 0.14f));
			gfx.fill(0, 0, screenW, barH, edgeCol);
			gfx.fill(0, screenH - barH, screenW, screenH, edgeCol);
			gfx.fill(0, barH, barW, screenH - barH, edgeCol);
			gfx.fill(screenW - barW, barH, screenW, screenH - barH, edgeCol);
		}

		if (glare > WeaponShaderBridge.ACTIVE_EPS) {
			int baseRgb = nvg ? 0xD8FFE0 : 0xF4FAFF;
			// Full-screen veiling wash proportional to glare^1.5
			int washAlpha = Math.clamp(Math.round((float) Math.pow(glare, 1.35) * 0.78f * 255.0f), 0, 225);
			if (washAlpha > 1) {
				gfx.fill(0, 0, screenW, screenH, (washAlpha << 24) | baseRgb);
			}
			// Intense starburst centered on the projected enemy flashlight lens
			int cx = Math.round(WeaponShaderBridge.glareScreenU() * screenW);
			int cy = Math.round((1.0f - WeaponShaderBridge.glareScreenV()) * screenH);
			int starSize = Math.max(48, Math.round(Math.min(screenW, screenH) * (0.35f + 0.95f * glare)));
			int starAlpha = Math.clamp(Math.round(glare * 255.0f), 0, 255);
			gfx.blit(
				GuiPipeline.TEXTURED,
				GLARE_STARBURST,
				cx - starSize / 2,
				cy - starSize / 2,
				0.0f, 0.0f,
				starSize, starSize,
				starSize, starSize,
				starSize, starSize,
				(starAlpha << 24) | baseRgb
			);
		}
	}
}
