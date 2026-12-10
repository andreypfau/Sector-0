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
 * Fullscreen hardware-accelerated RenderPearl 3D Picture-in-Picture renderer for the tactile Sector-0
 * magazine-packing workspace: renders the real inventory ammo box (left, hinged {@code box_lid}
 * swinging {@code 0° -> -115°} with exact remaining 3D cartridges), the centered magazine (right,
 * open {@code feed_lips}, depressing {@code follower}, visible {@code round_top_1/2}), and exact
 * 1:1 cursor-tracked 3D cartridge with spring-pendulum sway &amp; smooth seating arc.
 */
public final class MagPackingPipRenderer
	extends PictureInPictureRenderer<MagPackingPipRenderer.MagPackPipState> {

	private static final Vector3f KEY_LIGHT = new Vector3f(-0.38f, 0.68f, 0.63f).normalize();
	private static final Vector3f FILL_LIGHT = new Vector3f(0.58f, 0.24f, 0.78f).normalize();

	// Canonical PiP world-space layout constants shared identically between rendering and 3D hitbox projection!
	private static final float BOX_POS_X = -0.175f;
	private static final float BOX_POS_Y = -0.005f;
	private static final float BOX_YAW_DEG = 24.0f;
	private static final float BOX_PITCH_DEG = 34.0f;
	private static final float BOX_SCALE = 1.88f;

	private static final float MAG_POS_X = 0.155f;
	private static final float MAG_POS_Y = -0.025f;
	private static final float MAG_YAW_DEG = -32.0f;
	private static final float MAG_PITCH_DEG = 24.0f;
	private static final float MAG_SCALE = 1.32f;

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

		public int width() {
			return Math.max(0, x1 - x0);
		}

		public int height() {
			return Math.max(0, y1 - y0);
		}
	}

	public record LayoutZones(
		HitRect lidZone,
		HitRect cartridgesZone,
		HitRect feedLipsZone,
		HitRect topRoundZone,
		HitRect magBodyZone
	) {
		public LayoutZones(HitRect lidZone, HitRect cartridgesZone, HitRect feedLipsZone, HitRect topRoundZone) {
			this(lidZone, cartridgesZone, feedLipsZone, topRoundZone, feedLipsZone);
		}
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
		float cursorWorldX,
		float cursorWorldY,
		float pendulumRollDeg,
		float pendulumPitchDeg,
		boolean hoverLid,
		boolean hoverBox,
		boolean hoverFeedLips,
		float openProgress01,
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
			float cursorWorldX,
			float cursorWorldY,
			float pendulumRollDeg,
			float pendulumPitchDeg,
			boolean hoverLid,
			boolean hoverBox,
			boolean hoverFeedLips,
			float openProgress01,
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
				Float.isFinite(cursorWorldX) ? cursorWorldX : 0.0f,
				Float.isFinite(cursorWorldY) ? cursorWorldY : 0.0f,
				Float.isFinite(pendulumRollDeg) ? Math.clamp(pendulumRollDeg, -45.0f, 45.0f) : 0.0f,
				Float.isFinite(pendulumPitchDeg) ? Math.clamp(pendulumPitchDeg, -45.0f, 45.0f) : 0.0f,
				hoverLid,
				hoverBox,
				hoverFeedLips,
				Math.clamp(Float.isFinite(openProgress01) ? openProgress01 : 1.0f, 0.0f, 1.0f),
				animTimeS,
				x0, y0, x1, y1, scale, scissorArea,
				PictureInPictureRenderState.getBounds(x0, y0, x1, y1, scissorArea)
			);
		}
	}

	public static float computeSceneScale(int viewportH) {
		return computeSceneScale(Math.round(viewportH * 1.77f), viewportH);
	}

	public static float computeSceneScale(int viewportW, int viewportH) {
		float effectiveH = Math.min(viewportW * 0.62f, (float) viewportH);
		return Math.max(105.0f, effectiveH * 1.56f);
	}

	/**
	 * Converts GUI cursor coordinates {@code (mx, my)} directly into exact PiP world coordinates
	 * so the 3D held cartridge follows the mouse tip 1:1 at every screen resolution and aspect ratio.
	 */
	public static float[] screenToPipWorld(double mx, double my, int vpX0, int vpY0, int vpW, int vpH, float scale) {
		float safeScale = Math.max(1.0f, scale);
		float cx = vpX0 + vpW * 0.5f;
		float cy = vpY0 + vpH * 0.5f;
		return new float[] {
			(float) ((mx - cx) / safeScale),
			(float) ((my - cy) / safeScale)
		};
	}

	/**
	 * Projects exact 3D screen-space interaction hitboxes directly from the same transforms used by
	 * {@link #renderToTexture} so clicking the lid, picking cartridges, dropping onto feed lips, and
	 * right-click unloading match the rendered 3D models identically at every resolution.
	 */
	public static LayoutZones computeLayoutZones(int vpX0, int vpY0, int vpW, int vpH) {
		float scale = computeSceneScale(vpW, vpH);
		float cx = vpX0 + vpW * 0.5f;
		float cy = vpY0 + vpH * 0.5f;

		// Project ammo box 3D bounds: geo [-1.5..1.5, 0..2.2, -1.0..0.9] at 32 u/m
		Matrix4f boxMat = buildBoxModelMatrix(1.0f / 32.0f);
		HitRect boxProj = projectBoxAabb(boxMat, -1.55f, 0.0f, -1.05f, 1.55f, 2.35f, 1.0f, cx, cy, scale, 14);
		HitRect lidZone = new HitRect(
			boxProj.x0() - 6, boxProj.y0() - 10,
			boxProj.x1() + 6, boxProj.y1() + 6
		);
		HitRect cartridgesZone = new HitRect(
			boxProj.x0() - 8, boxProj.y0() - 16,
			boxProj.x1() + 8, boxProj.y1() + 8
		);

		// Project magazine 3D bounds: geo [-0.8..0.8, -7.2..0.7, -1.8..1.3] at 32 u/m
		Matrix4f magMat = buildMagModelMatrix(1.0f / 32.0f);
		HitRect magFull = projectBoxAabb(magMat, -0.85f, -7.2f, -1.9f, 0.85f, 0.75f, 1.35f, cx, cy, scale, 14);
		HitRect feedTop = projectBoxAabb(magMat, -0.95f, -2.0f, -1.6f, 0.95f, 1.6f, 1.4f, cx, cy, scale, 18);
		// Generous feed-lips apron covering upper magazine + drop zone above lips for effortless drag-drop
		HitRect feedLipsZone = new HitRect(
			Math.max(vpX0, Math.min(magFull.x0(), feedTop.x0()) - 8),
			Math.max(vpY0, Math.min(magFull.y0(), feedTop.y0()) - 14),
			Math.min(vpX0 + vpW, Math.max(magFull.x1(), feedTop.x1()) + 8),
			Math.min(vpY0 + vpH, Math.max(feedTop.y1(), (magFull.y0() + magFull.y1()) / 2 + 12))
		);
		HitRect topRoundZone = magFull;
		return new LayoutZones(lidZone, cartridgesZone, feedLipsZone, topRoundZone, magFull);
	}

	private static Matrix4f buildBoxModelMatrix(float invU) {
		return new Matrix4f()
			.translate(BOX_POS_X, BOX_POS_Y, 0.0f)
			.rotate(buildViewRotation(BOX_YAW_DEG, BOX_PITCH_DEG))
			.scale(BOX_SCALE)
			.translate(0.0f, -0.032f, 0.0f)
			.scale(-invU, invU, invU);
	}

	private static Matrix4f buildMagModelMatrix(float invU) {
		return new Matrix4f()
			.translate(MAG_POS_X, MAG_POS_Y, 0.0f)
			.rotate(buildViewRotation(MAG_YAW_DEG, MAG_PITCH_DEG))
			.scale(MAG_SCALE)
			.translate(0.0f, 0.102f, 0.0f)
			.scale(-invU, invU, invU);
	}

	private static HitRect projectBoxAabb(
		Matrix4f m,
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		float cx, float cy, float scale,
		int padPx
	) {
		float minSx = Float.POSITIVE_INFINITY, minSy = Float.POSITIVE_INFINITY;
		float maxSx = Float.NEGATIVE_INFINITY, maxSy = Float.NEGATIVE_INFINITY;
		Vector3f v = new Vector3f();
		float[] xs = {x0, x1};
		float[] ys = {y0, y1};
		float[] zs = {z0, z1};
		for (float x : xs) {
			for (float y : ys) {
				for (float z : zs) {
					m.transformPosition(v.set(x, y, z));
					float sx = cx + v.x * scale;
					float sy = cy + v.y * scale;
					minSx = Math.min(minSx, sx);
					minSy = Math.min(minSy, sy);
					maxSx = Math.max(maxSx, sx);
					maxSy = Math.max(maxSy, sy);
				}
			}
		}
		return new HitRect(
			Math.round(minSx) - padPx,
			Math.round(minSy) - padPx,
			Math.round(maxSx) + padPx,
			Math.round(maxSy) + padPx
		);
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
		String cartId = WeaponAssetRegistry.cartridgeIdForAmmo(
			state.boxAmmoId() > 0 ? state.boxAmmoId() : (
				state.magId().contains("awm") ? WeaponAssetRegistry.AMMO_ID_338_FMJ
				: state.magId().contains("svds") ? WeaponAssetRegistry.AMMO_ID_762X54_LPS
				: state.magId().contains("glock") ? WeaponAssetRegistry.AMMO_ID_9X19_PST
				: state.magId().contains("deagle") ? WeaponAssetRegistry.AMMO_ID_50AE_JHP
				: (state.magId().contains("pmag") || state.magId().contains("surefire")
					|| WeaponAssetRegistry.ID_AMMO_BOX_556.equals(state.boxId()))
					? WeaponAssetRegistry.AMMO_ID_556_M855A1
					: WeaponAssetRegistry.AMMO_ID_545_PP
			)
		);
		WeaponModelAssets cartAssets = reg.tryGetAmmo(cartId).orElse(null);

		float openT = Pseudo3DUiToolkit.easeOutCubic(state.openProgress01());
		float introY = (1.0f - openT) * 0.06f;
		float introScale = 0.88f + 0.12f * openT;

		poseStack.pushPose();
		poseStack.translate(0.0f, introY, 0.0f);
		poseStack.scale(introScale, introScale, introScale);

		// 1) Left: Ammo Box + Hinged Lid (-115 deg) + exact boxCount 3D cartridges
		if (!state.boxId().isEmpty()) {
			WeaponModelAssets boxAssets = reg.tryGetAmmo(state.boxId()).orElse(null);
			if (boxAssets != null) {
				renderAmmoBoxAndCartridges(state, poseStack, collector, boxAssets, cartAssets, catalog);
			}
		}

		// 2) Right: Magazine with animated follower, top rounds & subtle feed-lips target cue
		WeaponModelAssets magAssets = reg.tryGetAttachment(state.magId()).orElse(null);
		if (magAssets != null) {
			renderMagazineAndSeating(state, poseStack, collector, magAssets, cartAssets, catalog, whiteTex);
		}

		poseStack.popPose();

		// 3) Exact 1:1 cursor-tracked 3D cartridge with spring-pendulum sway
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
		float lidAngleRad = (float) Math.toRadians(-118.0f * Pseudo3DUiToolkit.easeOutCubic(state.lidOpen01()));
		Map<String, BoneMotion> boxMotions = Map.of(
			"box_lid", new BoneMotion(0, 0, 0, lidAngleRad, 0, 0)
		);
		Map<String, Matrix4f> boxBones = WeaponWorldRenderer.resolveRawGeoBones(boxAssets.geo(), boxMotions);

		Quaternionf rot = buildViewRotation(BOX_YAW_DEG, BOX_PITCH_DEG);
		Matrix3f lightNorm = buildLightingNormalMat(BOX_YAW_DEG, BOX_PITCH_DEG);
		int boxTint = (state.hoverLid() && state.lidOpen01() < 0.5f)
			? 0xFFFFF4CC
			: (state.hoverBox() && state.lidOpen01() >= 0.5f ? 0xFFF2FFF5 : 0xFFFFFFFF);

		poseStack.pushPose();
		poseStack.translate(BOX_POS_X, BOX_POS_Y, 0.0f);
		poseStack.rotate(rot);
		poseStack.scale(BOX_SCALE, BOX_SCALE, BOX_SCALE);
		poseStack.translate(0.0f, -0.032f, 0.0f);

		collector.order(0).submitCustomGeometry(poseStack, solidType(boxAssets.textureId()), (p, vc) ->
			emitGeoModel(p, vc, boxAssets.geo(), boxBones, mirrorScale, lightNorm, boxTint, null, 0, 0)
		);

		// Render exact remaining 3D cartridges standing in 6x5 tray grid inside the open box
		if (cartAssets != null && state.boxCount() > 0 && state.lidOpen01() > 0.06f) {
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
					// Slightly lift the next top cartridge when hovering over the open box for instant tactile affordance!
					float hoverLift = (state.hoverBox() && idx == visibleCount - 1 && !state.holdingCartridge()) ? 0.38f : 0.0f;
					float gy = 1.12f + hoverLift;
					Matrix4f slotMat = new Matrix4f(cMirror)
						.translate(gx, gy, gz)
						.rotateX((float) Math.toRadians(90.0f))
						.scale(0.90f);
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
		float followerDropU = -2.2f * fill01 - 0.42f * state.followerDepress01();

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

		Quaternionf rot = buildViewRotation(MAG_YAW_DEG, MAG_PITCH_DEG);
		Matrix3f lightNorm = buildLightingNormalMat(MAG_YAW_DEG, MAG_PITCH_DEG);
		// Subtle downward recoil nudge on the whole magazine as each round snaps under the feed lips
		float seatBumpY = state.followerDepress01() * 0.008f;

		poseStack.pushPose();
		poseStack.translate(MAG_POS_X, MAG_POS_Y + seatBumpY, 0.0f);
		poseStack.rotate(rot);
		poseStack.scale(MAG_SCALE, MAG_SCALE, MAG_SCALE);
		poseStack.translate(0.0f, 0.102f, 0.0f);

		final int finalSkipMask = skipMask;
		int magTint = (state.hoverFeedLips() && state.holdingCartridge()) ? 0xFFF0FFF4 : 0xFFFFFFFF;
		collector.order(0).submitCustomGeometry(poseStack, solidType(magAssets.textureId()), (p, vc) ->
			emitGeoModel(p, vc, magAssets.geo(), magBones, mirrorScale, lightNorm, magTint, null, 0, finalSkipMask)
		);

		// Subtle diegetic feed-lips notch cue (visible only when holding/hovering) + live brass witness strip
		boolean showGuide = state.holdingCartridge() || state.hoverFeedLips();
		int guideColor = state.hoverFeedLips() ? 0xE66BBF73 : 0x99F0D878;
		float pulse = 0.85f + 0.15f * (float) Math.sin(state.animTimeS() * 6.0f);
		collector.order(2).submitCustomGeometry(poseStack, overlayType(whiteTex), (p, vc) -> {
			Matrix4f worldMat = new Matrix4f(p.pose()).mul(mirrorScale);
			Vector3f tmp = new Vector3f();
			if (showGuide && count < state.magCap()) {
				float yGuide = 0.82f + (1.0f - pulse) * 0.10f;
				emitFlatQuad(vc, worldMat, -0.36f, yGuide, -0.86f, 0.36f, yGuide, -0.72f, guideColor, tmp);
				emitFlatQuad(vc, worldMat, -0.36f, yGuide, 0.72f, 0.36f, yGuide, 0.86f, guideColor, tmp);
				emitFlatQuad(vc, worldMat, -0.38f, yGuide, -0.86f, -0.26f, yGuide, 0.86f, guideColor, tmp);
				emitFlatQuad(vc, worldMat, 0.26f, yGuide, -0.86f, 0.38f, yGuide, 0.86f, guideColor, tmp);
			}
			if (count > 0) {
				int topAmmoId = Byte.toUnsignedInt(state.magRounds()[count - 1]);
				int winCol = catalog.ammo(topAmmoId).map(AmmoDef::tipColorArgb).orElse(0xFFD4AE4E);
				float barH = Math.max(0.25f, 3.3f * fill01);
				emitVerticalStrip(vc, worldMat, 0.47f, -6.2f, -6.2f + barH, -0.32f, 0.14f, winCol, tmp);
			}
		});

		// Tactile 3D cartridge dropping smoothly into feed lips and snapping back under the spring
		if (state.seatingActive() && cartAssets != null) {
			float t = state.seatingProgress01();
			float dropT = Pseudo3DUiToolkit.easeOutCubic(Math.min(1.0f, t * 1.45f));
			float slideT = t < 0.42f ? 0.0f : Pseudo3DUiToolkit.easeOutCubic((t - 0.42f) / 0.58f);
			float yDrop = Mth.lerp(dropT, 2.65f, 0.34f);
			float zSlide = Mth.lerp(slideT, -0.78f, 0.0f);
			float tiltDeg = Mth.lerp(dropT, -26.0f, 0.0f);
			Map<String, Matrix4f> cartBones = WeaponWorldRenderer.resolveRawGeoBones(cartAssets.geo(), Map.of());
			int tipCol = catalog.ammo(state.seatingAmmoId()).map(AmmoDef::tipColorArgb).orElse(0xFFCFA84A);
			Matrix4f seatMat = new Matrix4f(mirrorScale)
				.translate(0.0f, yDrop, zSlide)
				.rotateX((float) Math.toRadians(tiltDeg))
				.scale(1.16f);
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

		// Align cartridge angle smoothly when hovering over the magazine feed lips!
		float yawDeg = state.hoverFeedLips() ? -34.0f : (-52.0f + state.pendulumRollDeg() * 0.45f);
		float pitchDeg = state.hoverFeedLips() ? 32.0f : (18.0f + state.pendulumPitchDeg() * 0.55f);
		Quaternionf rot = buildViewRotation(yawDeg, pitchDeg)
			.rotateZ((float) Math.toRadians(state.pendulumRollDeg()));
		Matrix3f lightNorm = buildLightingNormalMat(yawDeg, pitchDeg);

		poseStack.pushPose();
		poseStack.translate(state.cursorWorldX(), state.cursorWorldY(), -0.10f);
		poseStack.rotate(rot);
		float s = state.hoverFeedLips() ? 1.85f : 1.72f;
		poseStack.scale(s, s, s);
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
		float intensity = Math.clamp(0.58f + key + fill + rim, 0.48f, 1.15f);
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
