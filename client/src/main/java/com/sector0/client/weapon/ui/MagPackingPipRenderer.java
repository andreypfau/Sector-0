package com.sector0.client.weapon.ui;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.renderpearl.api.pipeline.BlendFunction;
import com.mojang.renderpearl.api.pipeline.ColorTargetState;
import com.mojang.renderpearl.api.pipeline.CompareOp;
import com.mojang.renderpearl.api.pipeline.DepthStencilState;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit;
import com.sector0.client.weapon.WeaponAssetRegistry;
import com.sector0.client.weapon.WeaponAssetRegistry.WeaponModelAssets;
import com.sector0.client.weapon.WeaponSpecLoader.AmmoDef;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import com.sector0.client.weapon.WeaponWorldRenderer;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import net.minecraft.client.gui.navigation.ScreenRectangle;
import net.minecraft.client.gui.render.pip.PictureInPictureRenderer;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.pipeline.RenderPipelines;
import net.minecraft.client.renderer.pipeline.variant.EntityRenderPipelineVariant;
import net.minecraft.client.renderer.rendertype.RenderSetup;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.state.gui.pip.PictureInPictureRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.util.Mth;
import org.joml.Matrix3f;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Hardware-accelerated RenderPearl 3D Picture-in-Picture renderer for the tactile Sector-0
 * magazine-packing minigame: renders the real inventory ammo box with hinged {@code box_lid}
 * ({@code 0° -> -115°}) and exact remaining 3D cartridges on the left, the magazine with open
 * {@code feed_lips}, animated depressing {@code follower}, visible {@code round_top_1/2} and
 * witness window in the center, plus the animated seating / cursor-held 3D cartridge.
 */
public final class MagPackingPipRenderer
	extends PictureInPictureRenderer<MagPackingPipRenderer.MagPackPipState> {

	private static final Vector3f KEY_LIGHT = new Vector3f(-0.38f, 0.68f, 0.63f).normalize();
	private static final Vector3f FILL_LIGHT = new Vector3f(0.58f, 0.24f, 0.78f).normalize();

	private static final EntityRenderPipelineVariant MAG_SOLID_VARIANT = new EntityRenderPipelineVariant(
		"sector0_mag_pack_pip_solid",
		new ColorTargetState(BlendFunction.TRANSLUCENT),
		new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, true),
		EntityRenderPipelineVariant.Lighting.NONE,
		false, true, false, true, false, true, false, false, false
	);
	private static final EntityRenderPipelineVariant MAG_OVERLAY_VARIANT = new EntityRenderPipelineVariant(
		"sector0_mag_pack_pip_overlay",
		new ColorTargetState(BlendFunction.TRANSLUCENT),
		new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, false),
		EntityRenderPipelineVariant.Lighting.NONE,
		false, true, false, true, false, true, false, false, false
	);

	private static volatile RenderPipeline solidPipeline;
	private static volatile RenderPipeline overlayPipeline;
	private static final ConcurrentHashMap<Identifier, RenderType> SOLID_TYPES = new ConcurrentHashMap<>();
	private static final ConcurrentHashMap<Identifier, RenderType> OVERLAY_TYPES = new ConcurrentHashMap<>();

	public record HitRect(int x0, int y0, int x1, int y1) {
		public boolean contains(double mx, double my) {
			return mx >= x0 && mx <= x1 && my >= y0 && my <= y1;
		}

		public int centerX() {
			return (x0 + x1) / 2;
		}

		public int centerY() {
			return (y0 + y1) / 2;
		}
	}

	public record LayoutZones(
		HitRect lidZone,
		HitRect cartridgesZone,
		HitRect feedLipsZone,
		HitRect topRoundZone
	) {
	}

	public record MagPackPipState(
		String magId,
		int magCap,
		byte[] magRounds,
		String boxId,
		int boxAmmoId,
		int boxCount,
		int boxCap,
		float lidOpen01,
		float followerDepress01,
		boolean seatingActive,
		float seatingProgress01,
		int seatingAmmoId,
		boolean holdingCartridge,
		int heldAmmoId,
		float cursorNormX,
		float cursorNormY,
		boolean hoverLid,
		boolean hoverFeedLips,
		float animTimeS,
		int x0,
		int y0,
		int x1,
		int y1,
		float scale,
		ScreenRectangle scissorArea,
		ScreenRectangle bounds
	) implements PictureInPictureRenderState {
		public MagPackPipState(
			String magId,
			int magCap,
			byte[] magRounds,
			String boxId,
			int boxAmmoId,
			int boxCount,
			int boxCap,
			float lidOpen01,
			float followerDepress01,
			boolean seatingActive,
			float seatingProgress01,
			int seatingAmmoId,
			boolean holdingCartridge,
			int heldAmmoId,
			float cursorNormX,
			float cursorNormY,
			boolean hoverLid,
			boolean hoverFeedLips,
			float animTimeS,
			int x0,
			int y0,
			int x1,
			int y1,
			float scale,
			ScreenRectangle scissorArea
		) {
			this(
				magId == null ? "" : magId,
				Math.max(1, magCap),
				magRounds == null ? new byte[0] : magRounds.clone(),
				boxId == null ? "" : boxId,
				boxAmmoId,
				Math.max(0, boxCount),
				Math.max(1, boxCap),
				Math.clamp(Float.isFinite(lidOpen01) ? lidOpen01 : 0.0f, 0.0f, 1.0f),
				Math.clamp(Float.isFinite(followerDepress01) ? followerDepress01 : 0.0f, 0.0f, 1.0f),
				seatingActive,
				Math.clamp(Float.isFinite(seatingProgress01) ? seatingProgress01 : 0.0f, 0.0f, 1.0f),
				seatingAmmoId,
				holdingCartridge,
				heldAmmoId,
				Float.isFinite(cursorNormX) ? cursorNormX : 0.0f,
				Float.isFinite(cursorNormY) ? cursorNormY : 0.0f,
				hoverLid,
				hoverFeedLips,
				animTimeS,
				x0, y0, x1, y1, scale, scissorArea,
				PictureInPictureRenderState.getBounds(x0, y0, x1, y1, scissorArea)
			);
		}
	}

	public static LayoutZones computeLayoutZones(int vpX0, int vpY0, int vpW, int vpH) {
		int leftCx = vpX0 + Math.round(vpW * 0.27f);
		int rightCx = vpX0 + Math.round(vpW * 0.68f);
		int midY = vpY0 + Math.round(vpH * 0.52f);
		int boxHalfW = Math.max(38, Math.round(vpW * 0.17f));
		int boxHalfH = Math.max(28, Math.round(vpH * 0.16f));

		HitRect lidZone = new HitRect(leftCx - boxHalfW, midY - boxHalfH - 22, leftCx + boxHalfW, midY + 4);
		HitRect cartridgesZone = new HitRect(leftCx - boxHalfW, midY - boxHalfH, leftCx + boxHalfW, midY + boxHalfH + 10);

		int magHalfW = Math.max(36, Math.round(vpW * 0.15f));
		int feedY0 = vpY0 + Math.round(vpH * 0.18f);
		int feedY1 = vpY0 + Math.round(vpH * 0.50f);
		HitRect feedLipsZone = new HitRect(rightCx - magHalfW, feedY0, rightCx + magHalfW, feedY1);
		HitRect topRoundZone = new HitRect(rightCx - magHalfW, feedY0 + 8, rightCx + magHalfW, feedY1 + 12);
		return new LayoutZones(lidZone, cartridgesZone, feedLipsZone, topRoundZone);
	}

	public static float computeSceneScale(int viewportH) {
		return Math.max(60.0f, viewportH * 1.95f);
	}

	@Override
	public Class<MagPackPipState> getRenderStateClass() {
		return MagPackPipState.class;
	}

	@Override
	protected float getTranslateY(int height, int guiScale) {
		return height * 0.5f;
	}

	@Override
	protected String getTextureLabel() {
		return "sector0_mag_packing_pip";
	}

	@Override
	protected void renderToTexture(
		MagPackPipState state,
		PoseStack poseStack,
		SubmitNodeCollector collector
	) {
		if (state == null) {
			return;
		}
		Sector0ClientMod.decalAtlas().ensureUploaded();
		Identifier whiteTex = Sector0ClientMod.decalAtlas().solidWhiteTextureId();
		WeaponAssetRegistry reg = Sector0ClientMod.weaponAssetRegistry();
		WeaponCatalog catalog = reg.catalog();
		boolean is556 = state.magId().contains("pmag") || state.magId().contains("surefire")
			|| WeaponAssetRegistry.ID_AMMO_BOX_556.equals(state.boxId());
		String cartId = is556 ? WeaponAssetRegistry.ID_CARTRIDGE_556 : WeaponAssetRegistry.ID_CARTRIDGE_545;
		WeaponModelAssets cartAssets = reg.tryGetAmmo(cartId).orElse(null);

		// 1) Left: Ammo Box + Hinged Lid (-115 deg) + exact boxCount 3D cartridges
		if (!state.boxId().isEmpty()) {
			WeaponModelAssets boxAssets = reg.tryGetAmmo(state.boxId()).orElse(null);
			if (boxAssets != null) {
				renderAmmoBoxAndCartridges(state, poseStack, collector, boxAssets, cartAssets, catalog);
			}
		}

		// 2) Right/Center: Magazine with animated follower, top rounds & feed-lips notch marker
		WeaponModelAssets magAssets = reg.tryGetAttachment(state.magId()).orElse(null);
		if (magAssets != null) {
			renderMagazineAndSeating(state, poseStack, collector, magAssets, cartAssets, catalog, whiteTex);
		}

		// 3) Cursor-held 3D cartridge hovering toward the magazine feed lips
		if (state.holdingCartridge() && cartAssets != null) {
			renderHeldCartridge(state, poseStack, collector, cartAssets, catalog);
		}
	}

	private void renderAmmoBoxAndCartridges(
		MagPackPipState state,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		WeaponModelAssets boxAssets,
		WeaponModelAssets cartAssets,
		WeaponCatalog catalog
	) {
		float invU = 1.0f / boxAssets.unitsPerMeter();
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);
		float lidAngleRad = (float) Math.toRadians(-115.0f * state.lidOpen01());
		Map<String, BoneMotion> boxMotions = Map.of(
			"box_lid", new BoneMotion(0, 0, 0, lidAngleRad, 0, 0)
		);
		Map<String, Matrix4f> boxBones = WeaponWorldRenderer.resolveRawGeoBones(boxAssets.geo(), boxMotions);

		float yawDeg = 22.0f;
		float pitchDeg = 32.0f;
		Quaternionf rot = buildViewRotation(yawDeg, pitchDeg);
		Matrix3f lightNorm = buildLightingNormalMat(yawDeg, pitchDeg);
		int boxTint = state.hoverLid() && state.lidOpen01() < 0.5f ? 0xFFFFF4C8 : 0xFFFFFFFF;

		poseStack.pushPose();
		poseStack.translate(-0.145f, 0.03f, 0.0f);
		poseStack.rotate(rot);
		poseStack.scale(1.55f, 1.55f, 1.55f);
		poseStack.translate(0.0f, -0.03f, 0.0f);

		collector.order(0).submitCustomGeometry(poseStack, solidType(boxAssets.textureId()), (p, vc) ->
			emitGeoModel(p, vc, boxAssets.geo(), boxBones, mirrorScale, lightNorm, boxTint, null, 0, 0)
		);

		// Render exact remaining 3D cartridges standing in 6x5 tray grid when lid starts opening
		if (cartAssets != null && state.boxCount() > 0 && state.lidOpen01() > 0.08f) {
			Map<String, Matrix4f> cartBones = WeaponWorldRenderer.resolveRawGeoBones(cartAssets.geo(), Map.of());
			int tipColor = catalog.ammo(state.boxAmmoId()).map(AmmoDef::tipColorArgb).orElse(0xFFCFA84A);
			int visibleCount = Math.min(state.boxCount(), 30);
			float cInvU = 1.0f / cartAssets.unitsPerMeter();
			Matrix4f cMirror = new Matrix4f().scaling(-cInvU, cInvU, cInvU);

			collector.order(1).submitCustomGeometry(poseStack, solidType(cartAssets.textureId()), (p, vc) -> {
				for (int idx = 0; idx < visibleCount; idx++) {
					int col = idx % 6;
					int row = idx / 6;
					float gx = -1.02f + col * 0.41f;
					float gz = -0.62f + row * 0.31f;
					float gy = 1.05f;
					Matrix4f slotMat = new Matrix4f(cMirror)
						.translate(gx, gy, gz)
						.rotateX((float) Math.toRadians(90.0f)) // stand bullet_tip straight up (+Y)
						.scale(0.88f);
					emitGeoModel(p, vc, cartAssets.geo(), cartBones, slotMat, lightNorm, 0xFFFFFFFF, "bullet_tip", tipColor, 0);
				}
			});
		}

		poseStack.popPose();
	}

	private void renderMagazineAndSeating(
		MagPackPipState state,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		WeaponModelAssets magAssets,
		WeaponModelAssets cartAssets,
		WeaponCatalog catalog,
		Identifier whiteTex
	) {
		float invU = 1.0f / magAssets.unitsPerMeter();
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);
		int count = state.magRounds().length;
		float fill01 = Math.clamp((float) count / (float) state.magCap(), 0.0f, 1.0f);
		float followerDropU = -2.2f * fill01 - 0.35f * state.followerDepress01();

		Map<String, BoneMotion> magMotions = new HashMap<>();
		magMotions.put("follower", new BoneMotion(0.0f, followerDropU, 0.0f, 0.0f, 0.0f, 0.0f));
		magMotions.put("spring_marker", new BoneMotion(0.0f, followerDropU, 0.0f, 0.0f, 0.0f, 0.0f));
		Map<String, Matrix4f> magBones = WeaponWorldRenderer.resolveRawGeoBones(magAssets.geo(), magMotions);

		int skipMask = 0;
		if (count < 1) {
			skipMask |= 1;
		}
		if (count < 2) {
			skipMask |= 2;
		}

		float yawDeg = -34.0f;
		float pitchDeg = 28.0f;
		Quaternionf rot = buildViewRotation(yawDeg, pitchDeg);
		Matrix3f lightNorm = buildLightingNormalMat(yawDeg, pitchDeg);

		poseStack.pushPose();
		poseStack.translate(0.115f, -0.06f, 0.0f);
		poseStack.rotate(rot);
		poseStack.scale(1.18f, 1.18f, 1.18f);
		poseStack.translate(0.0f, 0.095f, 0.0f);

		final int finalSkipMask = skipMask;
		collector.order(0).submitCustomGeometry(poseStack, solidType(magAssets.textureId()), (p, vc) ->
			emitGeoModel(p, vc, magAssets.geo(), magBones, mirrorScale, lightNorm, 0xFFFFFFFF, null, 0, finalSkipMask)
		);

		// Diegetic feed-lips notch guide & side witness fill column
		int guideColor = state.hoverFeedLips()
			? 0xDD6BBF73
			: (state.holdingCartridge() ? 0xBBFFE082 : 0x5588A8B8);
		float pulse = 0.85f + 0.15f * (float) Math.sin(state.animTimeS() * 5.0f);
		collector.order(2).submitCustomGeometry(poseStack, overlayType(whiteTex), (p, vc) -> {
			Matrix4f worldMat = new Matrix4f(p.pose()).mul(mirrorScale);
			Vector3f tmp = new Vector3f();
			// Subtle notch frame above feed_lips
			float yGuide = 0.78f + (1.0f - pulse) * 0.08f;
			emitFlatQuad(vc, worldMat, -0.34f, yGuide, -0.82f, 0.34f, yGuide, -0.70f, guideColor, tmp);
			emitFlatQuad(vc, worldMat, -0.34f, yGuide, 0.70f, 0.34f, yGuide, 0.82f, guideColor, tmp);
			emitFlatQuad(vc, worldMat, -0.36f, yGuide, -0.82f, -0.26f, yGuide, 0.82f, guideColor, tmp);
			emitFlatQuad(vc, worldMat, 0.26f, yGuide, -0.82f, 0.36f, yGuide, 0.82f, guideColor, tmp);

			// Side witness window live brass/steel fill column (reflects actual LIFO rounds loaded)
			if (count > 0) {
				int topAmmoId = Byte.toUnsignedInt(state.magRounds()[count - 1]);
				int winCol = catalog.ammo(topAmmoId).map(AmmoDef::tipColorArgb).orElse(0xFFD4AE4E);
				float barH = Math.max(0.25f, 3.2f * fill01);
				emitVerticalStrip(vc, worldMat, 0.47f, -6.2f, -6.2f + barH, -0.32f, 0.14f, winCol, tmp);
			}
		});

		// Animated seating 3D cartridge dropping down onto follower and snapping under feed_lips (0.28 s)
		if (state.seatingActive() && cartAssets != null) {
			float t = state.seatingProgress01();
			float yDrop = Mth.lerp(Math.min(1.0f, t * 1.6f), 2.1f, 0.36f);
			float zSlide = t < 0.5f ? -0.55f : Mth.lerp((t - 0.5f) * 2.0f, -0.55f, 0.0f);
			float tiltDeg = Mth.lerp(Math.min(1.0f, t * 1.4f), -18.0f, 0.0f);
			Map<String, Matrix4f> cartBones = WeaponWorldRenderer.resolveRawGeoBones(cartAssets.geo(), Map.of());
			int tipCol = catalog.ammo(state.seatingAmmoId()).map(AmmoDef::tipColorArgb).orElse(0xFFCFA84A);
			Matrix4f seatMat = new Matrix4f(mirrorScale)
				.translate(0.0f, yDrop, zSlide)
				.rotateX((float) Math.toRadians(tiltDeg))
				.scale(1.12f);
			collector.order(1).submitCustomGeometry(poseStack, solidType(cartAssets.textureId()), (p, vc) ->
				emitGeoModel(p, vc, cartAssets.geo(), cartBones, seatMat, lightNorm, 0xFFFFFFFF, "bullet_tip", tipCol, 0)
			);
		}

		poseStack.popPose();
	}

	private void renderHeldCartridge(
		MagPackPipState state,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		WeaponModelAssets cartAssets,
		WeaponCatalog catalog
	) {
		float invU = 1.0f / cartAssets.unitsPerMeter();
		Matrix4f mirrorScale = new Matrix4f().scaling(-invU, invU, invU);
		Map<String, Matrix4f> cartBones = WeaponWorldRenderer.resolveRawGeoBones(cartAssets.geo(), Map.of());
		int tipCol = catalog.ammo(state.heldAmmoId()).map(AmmoDef::tipColorArgb).orElse(0xFFCFA84A);

		float cx = state.cursorNormX() * 0.25f;
		float cy = state.cursorNormY() * 0.16f;
		Quaternionf rot = buildViewRotation(-52.0f, 18.0f);
		Matrix3f lightNorm = buildLightingNormalMat(-52.0f, 18.0f);

		poseStack.pushPose();
		poseStack.translate(cx, cy, -0.06f);
		poseStack.rotate(rot);
		poseStack.scale(1.65f, 1.65f, 1.65f);
		collector.order(3).submitCustomGeometry(poseStack, solidType(cartAssets.textureId()), (p, vc) ->
			emitGeoModel(p, vc, cartAssets.geo(), cartBones, mirrorScale, lightNorm, 0xFFFFFFFF, "bullet_tip", tipCol, 0)
		);
		poseStack.popPose();
	}

	private static void emitGeoModel(
		PoseStack.Pose pose,
		VertexConsumer vc,
		GeoModel geo,
		Map<String, Matrix4f> rawGeoBones,
		Matrix4f localTransform,
		Matrix3f lightNorm,
		int baseTintArgb,
		String accentBone,
		int accentArgb,
		int skipMagRoundMask
	) {
		Matrix4f worldMat = new Matrix4f();
		Vector3f pos = new Vector3f();
		Vector3f norm = new Vector3f();
		for (GeoBone bone : geo.bones()) {
			if ((skipMagRoundMask & 1) != 0 && "round_top_1".equals(bone.name())) {
				continue;
			}
			if ((skipMagRoundMask & 2) != 0 && "round_top_2".equals(bone.name())) {
				continue;
			}
			Matrix4f bm = rawGeoBones.get(bone.name());
			if (bm == null || bone.quads().isEmpty()) {
				continue;
			}
			int boneTint = (accentBone != null && accentBone.equals(bone.name())) ? accentArgb : baseTintArgb;
			worldMat.set(pose.pose()).mul(localTransform).mul(bm);
			for (BakedQuad q : bone.quads()) {
				lightNorm.transform(norm.set(q.nx(), q.ny(), q.nz())).normalize();
				int shaded = computeStudioShade(boneTint, norm);
				for (BakedVertex v : q.vertices()) {
					worldMat.transformPosition(pos.set(v.x(), v.y(), v.z()));
					vc.addVertex(
						pos.x, pos.y, pos.z, shaded, v.u(), v.v(),
						OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f
					);
				}
			}
		}
	}

	private static void emitFlatQuad(
		VertexConsumer vc,
		Matrix4f m,
		float x0, float y, float z0,
		float x1, float y1, float z1,
		int argb,
		Vector3f p
	) {
		float[][] pts = {{x0, y, z0}, {x1, y, z0}, {x1, y1, z1}, {x0, y1, z1}};
		for (float[] pt : pts) {
			m.transformPosition(p.set(pt[0], pt[1], pt[2]));
			vc.addVertex(p.x, p.y, p.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0, 1, 0);
		}
		for (int i = 3; i >= 0; i--) {
			m.transformPosition(p.set(pts[i][0], pts[i][1], pts[i][2]));
			vc.addVertex(p.x, p.y, p.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0, -1, 0);
		}
	}

	private static void emitVerticalStrip(
		VertexConsumer vc,
		Matrix4f m,
		float x, float y0, float y1, float z0, float z1,
		int argb,
		Vector3f p
	) {
		float[][] pts = {{x, y0, z0}, {x, y0, z1}, {x, y1, z1}, {x, y1, z0}};
		for (float[] pt : pts) {
			m.transformPosition(p.set(pt[0], pt[1], pt[2]));
			vc.addVertex(p.x, p.y, p.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 1, 0, 0);
		}
		for (int i = 3; i >= 0; i--) {
			m.transformPosition(p.set(pts[i][0], pts[i][1], pts[i][2]));
			vc.addVertex(p.x, p.y, p.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, -1, 0, 0);
		}
	}

	private static Quaternionf buildViewRotation(float yawDeg, float pitchDeg) {
		return new Quaternionf()
			.rotationX((float) Math.PI + (float) Math.toRadians(Math.clamp(pitchDeg, -65.0f, 65.0f)))
			.rotateY((float) Math.PI + (float) Math.toRadians(yawDeg));
	}

	private static Matrix3f buildLightingNormalMat(float yawDeg, float pitchDeg) {
		return new Matrix3f().rotation(
			new Quaternionf()
				.rotationX((float) Math.toRadians(Math.clamp(pitchDeg, -65.0f, 65.0f)))
				.rotateY((float) Math.PI + (float) Math.toRadians(yawDeg))
		);
	}

	private static int computeStudioShade(int baseTintArgb, Vector3f viewNorm) {
		float key = Math.max(0.0f, viewNorm.dot(KEY_LIGHT)) * 0.42f;
		float fill = Math.max(0.0f, viewNorm.dot(FILL_LIGHT)) * 0.22f;
		float rim = (float) Math.pow(Math.max(0.0f, 1.0f - Math.abs(viewNorm.z)), 2.0) * 0.14f;
		float intensity = Math.clamp(0.56f + key + fill + rim, 0.46f, 1.15f);
		return Pseudo3DUiToolkit.scaleRgb(baseTintArgb, intensity);
	}

	private static RenderType solidType(Identifier tex) {
		return SOLID_TYPES.computeIfAbsent(tex, id -> RenderType.create(
			"sector0_mag_pack_pip_solid",
			RenderSetup.builder(stage -> {
				if (solidPipeline == null) {
					solidPipeline = RenderPipelines.entity(new RenderPipelines.EntityParameters(MAG_SOLID_VARIANT, null));
				}
				return solidPipeline;
			}).withTexture("Sampler0", id).useLightmap().useOverlay().createRenderSetup()
		));
	}

	private static RenderType overlayType(Identifier tex) {
		return OVERLAY_TYPES.computeIfAbsent(tex, id -> RenderType.create(
			"sector0_mag_pack_pip_overlay",
			RenderSetup.builder(stage -> {
				if (overlayPipeline == null) {
					overlayPipeline = RenderPipelines.entity(new RenderPipelines.EntityParameters(MAG_OVERLAY_VARIANT, null));
				}
				return overlayPipeline;
			}).withTexture("Sampler0", id).useLightmap().useOverlay().createRenderSetup()
		));
	}
}
