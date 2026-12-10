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
import net.minecraft.client.renderer.rendertype.RenderTypes;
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
	public static final Identifier RETICLE_PM2_8X =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "textures/vfx/reticle_pm2_8x.png");
	public static final Identifier RETICLE_PSO1_4X =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "textures/vfx/reticle_pso1_4x.png");
	public static final Identifier GLARE_STARBURST =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "textures/vfx/glare_starburst.png");

	public static final float MAGNIFIED_SCOPE_ADS_THRESHOLD = 0.72f;
	public static final float MAGNIFIED_OCULAR_3D_ADS_THRESHOLD = 0.15f;
	private static final int OCULAR_RETICLE_SEGMENTS = 16;
	private static final int OCULAR_SHADOW_SEGMENTS = 24;

	/**
	 * Clamped eye-relief scope shadow parameters inside the 3D ocular lens plane (meters).
	 */
	public record EyeReliefShadowParams(
		float offXM,
		float offYM,
		float innerClearRadiusM,
		float alpha01
	) {
	}

	private WeaponOpticReticleRenderer() {
	}

	public static boolean isCollimatorOptic(String opticId) {
		return "optic_1p87".equals(opticId) || "optic_eotech_exps3".equals(opticId);
	}

	public static boolean isMagnifiedScope(String opticId) {
		return "optic_1p78_kashtan".equals(opticId)
			|| "optic_acog_ta31".equals(opticId)
			|| "optic_pm2_8x".equals(opticId)
			|| "optic_pso1_4x".equals(opticId);
	}

	/**
	 * Always {@code false}: Sector-0 uses non-fullscreen 3D ocular scopes (Approach A) so the 3D rifle,
	 * hollow scope housing, and hands NEVER disappear in ADS.
	 */
	public static boolean isMagnifiedScopeOverlayActive(
		String opticId,
		boolean backupIronsActive,
		float adsProgress01,
		boolean customizeMode
	) {
		return false;
	}

	/**
	 * Right-handed camera-facing orthonormal basis of an optic glass/reticle plane in view space,
	 * immune to negative-determinant X-mirroring ({@code mirrorScale}) so reticles and shadows are
	 * never horizontally mirrored or back-face culled.
	 */
	public record OcularPlaneBasis(
		Vector3f centerV,
		Vector3f rightV,
		Vector3f upV,
		Vector3f backV
	) {
	}

	/**
	 * Computes an orthonormal right-handed view-space basis {@code (rightV, upV, backV)} facing the camera
	 * from {@code viewFromPlane}, returning {@code null} if degenerate or behind the near plane.
	 */
	public static OcularPlaneBasis resolveViewFacingOcularBasis(Matrix4f viewFromPlane) {
		if (viewFromPlane == null) {
			return null;
		}
		Vector3f centerV = viewFromPlane.transformPosition(new Vector3f(0.0f, 0.0f, 0.0f));
		// pose.pose() in renderItemInHand has world camera yaw/pitch baked in: check 3D distance from eye, NOT view Z!
		if (!centerV.isFinite() || centerV.lengthSquared() < 0.02f * 0.02f) {
			return null;
		}
		Vector3f backV = viewFromPlane.transformDirection(new Vector3f(0.0f, 0.0f, 1.0f));
		Vector3f rawUpV = viewFromPlane.transformDirection(new Vector3f(0.0f, 1.0f, 0.0f));
		if (!backV.isFinite() || !rawUpV.isFinite()
			|| backV.lengthSquared() < 1e-6f || rawUpV.lengthSquared() < 1e-6f) {
			return null;
		}
		backV.normalize();
		// Ensure +backV always points toward the camera at the origin (-centerV)
		if (backV.dot(-centerV.x, -centerV.y, -centerV.z) < 0.0f) {
			backV.negate();
		}
		rawUpV.normalize();
		Vector3f rightV = rawUpV.cross(backV, new Vector3f());
		if (rightV.lengthSquared() < 1e-6f) {
			return null;
		}
		rightV.normalize();
		Vector3f upV = backV.cross(rightV, new Vector3f()).normalize();
		return new OcularPlaneBasis(centerV, rightV, upV, backV);
	}

	public static boolean opticHasBackupIrons(String opticId) {
		return "optic_acog_ta31".equals(opticId);
	}

	/**
	 * True when a magnified optic ({@code 1P78} / {@code ACOG}) should render its 3D circularly clipped
	 * reticle and dynamic eye-relief shadow directly inside its hollow 3D scope tube.
	 */
	public static boolean isMagnifiedOcular3DActive(
		String opticId,
		boolean backupIronsActive,
		float adsProgress01,
		boolean customizeMode
	) {
		boolean effectiveBackup = backupIronsActive && opticHasBackupIrons(opticId);
		return !customizeMode
			&& isMagnifiedScope(opticId)
			&& !effectiveBackup
			&& Float.isFinite(adsProgress01)
			&& adsProgress01 > MAGNIFIED_OCULAR_3D_ADS_THRESHOLD;
	}

	/**
	 * Computes dynamically shifted crescent eye-relief scope shadow parameters inside the circular 3D lens.
	 * Guards non-finite inputs and clamps offset {@code <= 0.65 * lensRadiusM} so extreme recoil never locks black.
	 */
	public static EyeReliefShadowParams computeEyeReliefShadowOffset(
		float lagYawDeg,
		float lagPitchDeg,
		float springYawDeg,
		float springPitchDeg,
		float adsProgress01,
		float lensRadiusM
	) {
		float lensR = (Float.isFinite(lensRadiusM) && lensRadiusM > 0.0f)
			? Math.clamp(lensRadiusM, 0.005f, 0.08f)
			: 0.022f;
		float safeLagYaw = Float.isFinite(lagYawDeg) ? lagYawDeg : 0.0f;
		float safeLagPitch = Float.isFinite(lagPitchDeg) ? lagPitchDeg : 0.0f;
		float safeSpringYaw = Float.isFinite(springYawDeg) ? springYawDeg : 0.0f;
		float safeSpringPitch = Float.isFinite(springPitchDeg) ? springPitchDeg : 0.0f;
		float ads = Float.isFinite(adsProgress01) ? Math.clamp(adsProgress01, 0.0f, 1.0f) : 0.0f;

		float rawX = (-safeLagYaw * 0.14f + safeSpringYaw * 0.14f) * lensR;
		float rawY = (safeSpringPitch * 0.19f - safeLagPitch * 0.14f) * lensR;
		float maxOff = lensR * 0.65f;
		float mag = (float) Math.hypot(rawX, rawY);
		float offX = rawX;
		float offY = rawY;
		if (mag > maxOff && mag > 1e-6f) {
			float s = maxOff / mag;
			offX *= s;
			offY *= s;
			mag = maxOff;
		}

		float adsT = Math.clamp((ads - MAGNIFIED_OCULAR_3D_ADS_THRESHOLD) / 0.72f, 0.0f, 1.0f);
		float adsOpen = adsT * adsT * (3.0f - 2.0f * adsT);
		float disp01 = Math.clamp(mag / Math.max(maxOff, 1e-5f), 0.0f, 1.0f);
		float innerRatio = Math.clamp(
			(0.38f + (0.96f - 0.38f) * adsOpen) - disp01 * 0.34f,
			0.36f,
			0.96f
		);
		float alpha01 = Math.clamp(0.82f + 0.18f * (1.0f - adsOpen) + 0.18f * disp01, 0.82f, 1.00f);
		return new EyeReliefShadowParams(offX, offY, lensR * innerRatio, alpha01);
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
			case "optic_pm2_8x" -> RETICLE_PM2_8X;
			case "optic_pso1_4x" -> RETICLE_PSO1_4X;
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

		// Auto-dim collimator under NVG (additive phosphor); crisp alpha-blended crimson in daylight so sky never washes it out!
		int tintArgb;
		if (nvgActive) {
			tintArgb = 0x9080FF98;
		} else {
			int alpha = Math.clamp(Math.round((0.86f + 0.14f * adsProgress01) * 255.0f), 190, 255);
			tintArgb = (alpha << 24) | 0xFF2820;
		}
		final int color = tintArgb;

		collector.submitCustomGeometry(
			poseStack,
			nvgActive
				? Sector0VfxRenderer.additiveEmissiveNoDepthWriteQuads(tex)
				: Sector0VfxRenderer.translucentNoDepthWriteQuads(tex),
			(pose, vc) -> {
				Matrix4f viewFromLens = new Matrix4f(pose.pose()).mul(lensLocal);
				OcularPlaneBasis basis = resolveViewFacingOcularBasis(viewFromLens);
				if (basis == null) {
					return;
				}
				Vector3f centerV = basis.centerV();
				Vector3f rightV = basis.rightV();
				Vector3f upV = basis.upV();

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
	 * Renders a circularly clipped 16-segment 3D BDC reticle and a dynamic 24-segment eye-relief scope shadow
	 * annulus directly inside the hollow 3D ocular tube of {@code 1P78} / {@code ACOG} (zero GL11 stencil).
	 */
	public static void submitFirstPersonMagnifiedOcularScope(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		String opticId,
		Matrix4f opticRootMeterMat,
		Matrix4f lensRearGeo,
		Matrix4f reticleGeo,
		float lensRadiusM,
		EyeReliefShadowParams shadow,
		boolean nvgActive,
		float adsProgress01
	) {
		if (!isMagnifiedScope(opticId)
			|| opticRootMeterMat == null
			|| lensRearGeo == null
			|| !Float.isFinite(lensRadiusM)
			|| lensRadiusM <= 0.002f) {
			return;
		}
		Identifier reticleTex = reticleTextureFor(opticId);
		if (reticleTex == null) {
			return;
		}
		EyeReliefShadowParams safeShadow = shadow != null
			? shadow
			: computeEyeReliefShadowOffset(0.0f, 0.0f, 0.0f, 0.0f, adsProgress01, lensRadiusM);
		final float radiusM = Math.clamp(lensRadiusM, 0.005f, 0.08f);
		final Matrix4f lensLocal = new Matrix4f(opticRootMeterMat).mul(lensRearGeo);

		// Fade 3D reticle in only once the ocular rim approaches eye alignment (prevents floating reticle mid-ADS).
		float fade01 = Math.clamp((adsProgress01 - 0.55f) / 0.35f, 0.0f, 1.0f);
		int retAlpha = Math.clamp(Math.round(fade01 * 255.0f), 0, 255);
		final int reticleArgb = nvgActive
			? ((Math.round(retAlpha * 0.78f) << 24) | 0x90FFA0)
			: ((retAlpha << 24) | 0xFFFFFF);

		// 1) Circularly clipped 16-segment BDC reticle placed right inside lens_rear (-0.0025m behind eye-relief shadow)
		if (retAlpha > 4) {
			collector.submitCustomGeometry(
				poseStack,
				Sector0VfxRenderer.translucentNoDepthWriteQuads(reticleTex),
				(pose, vc) -> {
					Matrix4f viewFromRet = new Matrix4f(pose.pose()).mul(lensLocal);
					OcularPlaneBasis basis = resolveViewFacingOcularBasis(viewFromRet);
					if (basis == null) {
						return;
					}
					Vector3f centerV = new Vector3f(basis.centerV()).fma(-0.0025f, basis.backV());
					Vector3f rightV = basis.rightV();
					Vector3f upV = basis.upV();

					// Gentle parallax lock to bore clamped strictly inside safe UV margin (zero texture tiling!)
					float clipR = radiusM * 0.97f;
					float maxShift = radiusM * 0.16f;
					float parallaxX = Math.clamp(-centerV.dot(rightV) * 0.35f, -maxShift, maxShift);
					float parallaxY = Math.clamp(-centerV.dot(upV) * 0.35f, -maxShift, maxShift);
					float invSpan = 1.0f / (2.0f * radiusM * 1.18f);

					float cu = Math.clamp(0.5f - parallaxX * invSpan, 0.01f, 0.99f);
					float cv = Math.clamp(0.5f + parallaxY * invSpan, 0.01f, 0.99f);

					Vector3f pA = new Vector3f();
					Vector3f pB = new Vector3f();
					for (int i = 0; i < OCULAR_RETICLE_SEGMENTS; i++) {
						double a0 = (2.0 * Math.PI * i) / OCULAR_RETICLE_SEGMENTS;
						double a1 = (2.0 * Math.PI * (i + 1)) / OCULAR_RETICLE_SEGMENTS;
						float x0 = (float) Math.cos(a0) * clipR;
						float y0 = (float) Math.sin(a0) * clipR;
						float x1 = (float) Math.cos(a1) * clipR;
						float y1 = (float) Math.sin(a1) * clipR;

						float u0 = Math.clamp(0.5f + (x0 - parallaxX) * invSpan, 0.01f, 0.99f);
						float v0 = Math.clamp(0.5f - (y0 - parallaxY) * invSpan, 0.01f, 0.99f);
						float u1 = Math.clamp(0.5f + (x1 - parallaxX) * invSpan, 0.01f, 0.99f);
						float v1 = Math.clamp(0.5f - (y1 - parallaxY) * invSpan, 0.01f, 0.99f);

						pA.set(centerV).fma(x0, rightV).fma(y0, upV);
						pB.set(centerV).fma(x1, rightV).fma(y1, upV);

						vc.addVertex(centerV.x, centerV.y, centerV.z, reticleArgb, cu, cv, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
						vc.addVertex(pA.x, pA.y, pA.z, reticleArgb, u0, v0, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
						vc.addVertex(pB.x, pB.y, pB.z, reticleArgb, u1, v1, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
						vc.addVertex(pB.x, pB.y, pB.z, reticleArgb, u1, v1, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
					}
				}
			);
		}

		// 2) Dynamic 24-segment eye-relief crescent scope shadow inside lens_rear (+0.001m toward eye to avoid z-fight)
		Sector0ClientMod.decalAtlas().ensureUploaded();
		Identifier whiteTex = Sector0ClientMod.decalAtlas().solidWhiteTextureId();
		int shadowAlpha = Math.clamp(Math.round(safeShadow.alpha01() * 255.0f), 0, 255);
		if (shadowAlpha <= 4) {
			return;
		}
		final int solidShadowArgb = 0xFF020304;
		final int outerShadowArgb = (shadowAlpha << 24) | 0x020304;
		final int softZeroArgb = 0x00020304;

		// 2a) Solid outer eye-relief crescent rendered opaque WITH depth-write so s0_atmosphere.fsh sees
		// foreground hand depth (< 0.55 m) and NEVER bleeds bright horizon haze through the dark scope shadow!
		collector.submitCustomGeometry(
			poseStack,
			RenderTypes.entityCutoutCull(whiteTex),
			(pose, vc) -> emitEyeReliefShadowGeometry(pose, vc, lensLocal, radiusM, safeShadow, true, solidShadowArgb, softZeroArgb)
		);

		// 2b) Soft optical penumbra strip fading smoothly from clear center into the opaque shadow rim
		collector.submitCustomGeometry(
			poseStack,
			Sector0VfxRenderer.translucentNoDepthWriteQuads(whiteTex),
			(pose, vc) -> emitEyeReliefShadowGeometry(pose, vc, lensLocal, radiusM, safeShadow, false, outerShadowArgb, softZeroArgb)
		);
	}

	private static void emitEyeReliefShadowGeometry(
		PoseStack.Pose pose,
		com.mojang.blaze3d.vertex.VertexConsumer vc,
		Matrix4f lensLocal,
		float radiusM,
		EyeReliefShadowParams safeShadow,
		boolean solidOuterRing,
		int outerArgb,
		int softZeroArgb
	) {
		Matrix4f viewFromLens = new Matrix4f(pose.pose()).mul(lensLocal);
		OcularPlaneBasis basis = resolveViewFacingOcularBasis(viewFromLens);
		if (basis == null) {
			return;
		}
		Vector3f centerV = new Vector3f(basis.centerV()).fma(0.0012f, basis.backV());
		Vector3f rightV = basis.rightV();
		Vector3f upV = basis.upV();

		// Extend outer ring into octagonal ocular_rim corners (depth-tested behind opaque 3D rim -> zero leak!)
		float outerR = radiusM * 1.14f;
		float innerR = Math.min(safeShadow.innerClearRadiusM(), radiusM * 0.99f);
		float softR = innerR * 0.80f;
		float cx = safeShadow.offXM();
		float cy = safeShadow.offYM();

		Vector3f o0 = new Vector3f(), o1 = new Vector3f();
		Vector3f i0 = new Vector3f(), i1 = new Vector3f();
		Vector3f s0 = new Vector3f(), s1 = new Vector3f();

		for (int seg = 0; seg < OCULAR_SHADOW_SEGMENTS; seg++) {
			double a0 = (2.0 * Math.PI * seg) / OCULAR_SHADOW_SEGMENTS;
			double a1 = (2.0 * Math.PI * (seg + 1)) / OCULAR_SHADOW_SEGMENTS;
			float c0 = (float) Math.cos(a0), sn0 = (float) Math.sin(a0);
			float c1 = (float) Math.cos(a1), sn1 = (float) Math.sin(a1);

			float ox0 = c0 * outerR, oy0 = sn0 * outerR;
			float ox1 = c1 * outerR, oy1 = sn1 * outerR;

			float ix0 = cx + c0 * innerR, iy0 = cy + sn0 * innerR;
			float d0 = (float) Math.hypot(ix0, iy0);
			if (d0 > outerR && d0 > 1e-6f) {
				ix0 *= outerR / d0;
				iy0 *= outerR / d0;
			}
			float ix1 = cx + c1 * innerR, iy1 = cy + sn1 * innerR;
			float d1 = (float) Math.hypot(ix1, iy1);
			if (d1 > outerR && d1 > 1e-6f) {
				ix1 *= outerR / d1;
				iy1 *= outerR / d1;
			}

			i0.set(centerV).fma(ix0, rightV).fma(iy0, upV);
			i1.set(centerV).fma(ix1, rightV).fma(iy1, upV);

			if (solidOuterRing) {
				o0.set(centerV).fma(ox0, rightV).fma(oy0, upV);
				o1.set(centerV).fma(ox1, rightV).fma(oy1, upV);
				vc.addVertex(i0.x, i0.y, i0.z, outerArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
				vc.addVertex(o0.x, o0.y, o0.z, outerArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
				vc.addVertex(o1.x, o1.y, o1.z, outerArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
				vc.addVertex(i1.x, i1.y, i1.z, outerArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
			} else {
				float sx0 = cx + c0 * softR, sy0 = cy + sn0 * softR;
				float sd0 = (float) Math.hypot(sx0, sy0);
				if (sd0 > outerR && sd0 > 1e-6f) {
					sx0 *= outerR / sd0;
					sy0 *= outerR / sd0;
				}
				float sx1 = cx + c1 * softR, sy1 = cy + sn1 * softR;
				float sd1 = (float) Math.hypot(sx1, sy1);
				if (sd1 > outerR && sd1 > 1e-6f) {
					sx1 *= outerR / sd1;
					sy1 *= outerR / sd1;
				}
				s0.set(centerV).fma(sx0, rightV).fma(sy0, upV);
				s1.set(centerV).fma(sx1, rightV).fma(sy1, upV);
				vc.addVertex(s0.x, s0.y, s0.z, softZeroArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
				vc.addVertex(i0.x, i0.y, i0.z, outerArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
				vc.addVertex(i1.x, i1.y, i1.z, outerArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
				vc.addVertex(s1.x, s1.y, s1.z, softZeroArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
			}
		}
	}

	/**
	 * Renders compact ACOG 1× backup hint (zero 2D scope overlay!) and the anti-cheat Iris 2D HUD
	 * blinding glare + starburst fallback.
	 */
	public static void renderHudScopeAndIrisFallback(GuiGraphicsExtractor gfx, Minecraft mc, int screenW, int screenH) {
		if (gfx == null || mc == null || UavCameraState.shared().isActive()) {
			return;
		}
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		boolean holding = ws.isHoldingFirearm()
			&& !ws.isCustomizeMode()
			&& Sector0ClientMod.worldState().localSeat().isEmpty();
		if (holding && mc.options != null && mc.options.getCameraType().isFirstPerson()) {
			String opticId = ws.equippedAttachment(AttachSlotKind.OPTIC);
			if ("optic_acog_ta31".equals(opticId)
				&& isMagnifiedOcular3DActive(opticId, ws.isBackupIronsActive(), ws.adsProgress01(), ws.isCustomizeMode())
				&& ws.adsProgress01() >= MAGNIFIED_SCOPE_ADS_THRESHOLD) {
				String hint = "4×  [Колесо / LCtrl+ПКМ: 1×]";
				int tw = mc.font.width(hint);
				int bx = (screenW - tw) / 2 - 5;
				int by = 6;
				gfx.fill(bx, by, bx + tw + 10, by + 13, 0x88081016);
				gfx.centeredText(mc.font, hint, screenW / 2, by + 3, 0xDDE6F0F8);
			}
		}

		// Anti-cheat Iris fallback: when Iris shader pack disables post-passes, draw equivalent 2D glare + starburst!
		if (WeaponShaderBridge.shouldUseIrisHudGlareFallback()) {
			renderIrisHudGlareFallback(gfx, screenW, screenH);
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
