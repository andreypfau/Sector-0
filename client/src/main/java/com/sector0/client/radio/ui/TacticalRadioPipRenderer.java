package com.sector0.client.radio.ui;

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
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentAssetRegistry.EquipmentAssets;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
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
import org.joml.Matrix3f;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Hardware-accelerated RenderPearl 3D Picture-in-Picture renderer for {@link TacticalRadioScreen}.
 * Drives procedural bone rotations ({@code knob_freq}, {@code knob_vol}, damped spring {@code antenna}),
 * inward Bedrock-sign button travel ({@code btn_power_side +0.12 u X}, {@code btn_ptt_side -0.12 u X},
 * front keypad {@code +0.07 u Z}, all staying proudly outside the housing wall), emissive {@code led_status},
 * hover rim highlight, and exact shared orthographic projection helpers for Z-ordered bone hit-testing
 * and live {@code screen_glass} LCD alignment.
 */
public final class TacticalRadioPipRenderer extends PictureInPictureRenderer<TacticalRadioPipRenderer.TacticalRadioPipState> {
	public static final String BONE_BODY = "body";
	public static final String BONE_ANTENNA = "antenna";
	public static final String BONE_SCREEN_GLASS = "screen_glass";
	public static final String BONE_LED_STATUS = "led_status";
	public static final String BONE_KNOB_FREQ = "knob_freq";
	public static final String BONE_KNOB_VOL = "knob_vol";
	public static final String BONE_BTN_POWER_SIDE = "btn_power_side";
	public static final String BONE_BTN_PTT_SIDE = "btn_ptt_side";
	public static final String BONE_BTN_STEP_MINUS = "btn_step_minus";
	public static final String BONE_BTN_STEP_PLUS = "btn_step_plus";
	public static final String BONE_BTN_SCAN = "btn_scan";
	public static final String BONE_BTN_SQUELCH = "btn_squelch";

	public static final List<String> INTERACTIVE_BONES = List.of(
		BONE_BTN_POWER_SIDE,
		BONE_KNOB_FREQ,
		BONE_KNOB_VOL,
		BONE_BTN_PTT_SIDE,
		BONE_BTN_STEP_MINUS,
		BONE_BTN_STEP_PLUS,
		BONE_BTN_SCAN,
		BONE_BTN_SQUELCH
	);

	// Studio 3-point lighting in view space (+X right, +Y up, +Z toward viewer).
	private static final Vector3f KEY_LIGHT = new Vector3f(-0.42f, 0.68f, 0.60f).normalize();
	private static final Vector3f FILL_LIGHT = new Vector3f(0.64f, 0.22f, 0.73f).normalize();
	// Scale & orbit anchor on the radio chassis + knobs (excluding the tall whip antenna) so the body is large & readable.
	private static final float TARGET_BODY_VIEWPORT_HEIGHT_FRAC = 0.58f;
	private static final float HOVER_RIM_INFLATE_GEO = 0.048f;
	private static final int HOVER_RIM_ARGB = 0xFFFFCA58;

	private static final EntityRenderPipelineVariant RADIO_SOLID_VARIANT = new EntityRenderPipelineVariant(
		"sector0_tactical_radio_solid",
		new ColorTargetState(BlendFunction.TRANSLUCENT),
		new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, true),
		EntityRenderPipelineVariant.Lighting.NONE,
		false, true, false, true, false, true, false, false, false
	);
	private static final EntityRenderPipelineVariant RADIO_RIM_VARIANT = new EntityRenderPipelineVariant(
		"sector0_tactical_radio_rim",
		new ColorTargetState(BlendFunction.TRANSLUCENT),
		new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, false),
		EntityRenderPipelineVariant.Lighting.NONE,
		false, true, false, true, false, true, false, false, false
	);

	private static volatile RenderPipeline solidPipeline;
	private static volatile RenderPipeline rimPipeline;
	private static final ConcurrentHashMap<Identifier, RenderType> SOLID_TYPES = new ConcurrentHashMap<>();
	private static final ConcurrentHashMap<Identifier, RenderType> RIM_TYPES = new ConcurrentHashMap<>();

	public record PoseState(
		float yawDeg,
		float pitchDeg,
		float rollDeg,
		float knobFreqRad,
		float knobVolRad,
		float antennaSwayDeg,
		float powerPress01,
		float pttPress01,
		float minusPress01,
		float plusPress01,
		float scanPress01,
		float squelchPress01,
		int ledArgb,
		boolean powerOn,
		String hoveredBone
	) {
	}

	public record TacticalRadioPipState(
		PoseState radioPose,
		float offsetXNorm,
		float offsetYNorm,
		float modelScale,
		int x0,
		int y0,
		int x1,
		int y1,
		float scale,
		ScreenRectangle scissorArea,
		ScreenRectangle bounds
	) implements PictureInPictureRenderState {
		public TacticalRadioPipState(
			PoseState radioPose,
			int x0,
			int y0,
			int x1,
			int y1,
			float scale,
			ScreenRectangle scissorArea,
			ScreenRectangle bounds
		) {
			this(radioPose, 0.0f, TacticalRadioScreen.CENTER_OFFSET_Y, 1.0f, x0, y0, x1, y1, scale, scissorArea, bounds);
		}

		public TacticalRadioPipState(
			PoseState radioPose,
			int x0,
			int y0,
			int x1,
			int y1,
			float scale,
			ScreenRectangle scissorArea
		) {
			this(
				radioPose, 0.0f, TacticalRadioScreen.CENTER_OFFSET_Y, 1.0f, x0, y0, x1, y1, scale, scissorArea,
				PictureInPictureRenderState.getBounds(x0, y0, x1, y1, scissorArea)
			);
		}

		public TacticalRadioPipState(
			PoseState radioPose,
			float offsetXNorm,
			float offsetYNorm,
			float modelScale,
			int x0,
			int y0,
			int x1,
			int y1,
			float scale,
			ScreenRectangle scissorArea
		) {
			this(
				radioPose, offsetXNorm, offsetYNorm, modelScale, x0, y0, x1, y1, scale, scissorArea,
				PictureInPictureRenderState.getBounds(x0, y0, x1, y1, scissorArea)
			);
		}
	}

	public record ProjectedBoneHit(
		String boneName,
		float minX,
		float minY,
		float maxX,
		float maxY,
		float centerX,
		float centerY,
		float depthZ
	) {
		public boolean contains(double mx, double my, float padPx) {
			return mx >= minX - padPx && mx <= maxX + padPx && my >= minY - padPx && my <= maxY + padPx;
		}
	}

	private record ModelMetrics(float centerY, float heightM) {
	}

	private record ScreenQuad(
		String boneName,
		boolean interactive,
		float[] xs,
		float[] ys,
		float[] zs,
		float minX,
		float minY,
		float maxX,
		float maxY,
		float maxZ
	) {
	}

	@Override
	public Class<TacticalRadioPipState> getRenderStateClass() {
		return TacticalRadioPipState.class;
	}

	@Override
	protected float getTranslateY(int height, int guiScale) {
		return height * 0.5f;
	}

	@Override
	protected String getTextureLabel() {
		return "sector0_tactical_radio_pip";
	}

	@Override
	protected void renderToTexture(
		TacticalRadioPipState state,
		PoseStack poseStack,
		SubmitNodeCollector collector
	) {
		if (state == null || state.radioPose() == null) {
			return;
		}
		EquipmentAssets assets = Sector0ClientMod.equipmentAssetRegistry()
			.tryGet(EquipmentAssetRegistry.ID_TACTICAL_RADIO)
			.orElse(null);
		if (assets == null) {
			return;
		}

		GeoModel geo = assets.geo();
		PoseState pose = state.radioPose();
		ModelMetrics metrics = computeModelMetrics(geo, assets.unitsPerMeter());
		Map<String, BoneMotion> motions = buildBoneMotions(pose);
		Map<String, Matrix4f> boneMats = EquipmentWorldRenderer.resolveEquipmentBones(
			geo, assets.unitsPerMeter(), motions
		);

		int viewportW = Math.max(1, state.x1() - state.x0());
		int viewportH = Math.max(1, state.y1() - state.y0());
		float basePipScale = Math.max(1e-3f, state.scale());
		float dxUnits = (state.offsetXNorm() * viewportW) / basePipScale;
		float dyUnits = (state.offsetYNorm() * viewportH) / basePipScale;
		float mScale = clampFinite(state.modelScale(), 0.05f, 4.0f, 1.0f);

		Quaternionf viewRot = buildViewRotation(pose.yawDeg(), pose.pitchDeg(), pose.rollDeg());
		Matrix3f lightingNormalMat = buildLightingNormalMat(pose.yawDeg(), pose.pitchDeg(), pose.rollDeg());

		poseStack.pushPose();
		poseStack.translate(dxUnits, dyUnits, 0.0f);
		poseStack.scale(mScale, mScale, mScale);
		poseStack.rotate(viewRot);
		poseStack.translate(0.0f, -metrics.centerY(), 0.0f);

		Sector0ClientMod.decalAtlas().ensureUploaded();
		Identifier whiteTex = Sector0ClientMod.decalAtlas().solidWhiteTextureId();

		// Order 0: Textured tactical_radio casing, antenna, knobs & buttons with studio 3-point shading.
		collector.order(0).submitCustomGeometry(poseStack, radioSolidType(assets.textureId()), (p, vc) ->
			emitBodyAndControls(p, vc, geo, boneMats, assets.unitsPerMeter(), lightingNormalMat, pose)
		);

		// Order 0 (whiteTex): Emissive led_status & recessed screen_glass base.
		collector.order(0).submitCustomGeometry(poseStack, radioSolidType(whiteTex), (p, vc) ->
			emitEmissiveParts(p, vc, geo, boneMats, pose)
		);

		// Order 1: Subtle warm outer silhouette rim highlight on hovered interactive 3D bone.
		String hovered = pose.hoveredBone();
		if (hovered != null && INTERACTIVE_BONES.contains(hovered)) {
			GeoBone hovBone = geo.findBone(hovered).orElse(null);
			Matrix4f hovMat = boneMats.get(hovered);
			if (hovBone != null && hovMat != null && !hovBone.quads().isEmpty()) {
				collector.order(1).submitCustomGeometry(poseStack, radioRimType(whiteTex), (p, vc) ->
					emitHoverRim(p, vc, hovBone, hovMat)
				);
			}
		}

		poseStack.popPose();
	}

	/**
	 * Builds Bedrock geo-unit {@link BoneMotion} transforms from {@link PoseState}.
	 * Signs match {@code tactical_radio.geo.json} and {@code tactical_radio.animation.json} so every
	 * button strictly depresses INWARD into the radio housing.
	 */
	public static Map<String, BoneMotion> buildBoneMotions(PoseState pose) {
		PoseState p = pose != null ? pose : new PoseState(
			-6.0f, 3.0f, 0.0f, 0.0f, 0.0f, 0.0f,
			0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f,
			0xFF282D30, false, null
		);
		Map<String, BoneMotion> motions = new HashMap<>(10);
		motions.put(BONE_KNOB_FREQ, new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, clampFinite(p.knobFreqRad(), -200.0f, 200.0f, 0.0f), 0.0f));
		motions.put(BONE_KNOB_VOL, new BoneMotion(0.0f, 0.0f, 0.0f, 0.0f, clampFinite(p.knobVolRad(), -20.0f, 20.0f, 0.0f), 0.0f));

		float swayRad = (float) Math.toRadians(clampFinite(p.antennaSwayDeg(), -25.0f, 25.0f, 0.0f));
		motions.put(BONE_ANTENNA, new BoneMotion(0.0f, 0.0f, 0.0f, swayRad * 0.45f, 0.0f, swayRad));

		// btn_power_side protrudes 0.22 u past -1.34 u wall -> +0.12 u leaves 0.10 u proud (never sinks inside body).
		// btn_ptt_side protrudes 0.22 u past +1.32 u wall -> -0.12 u leaves 0.10 u proud.
		motions.put(BONE_BTN_POWER_SIDE, new BoneMotion(0.12f * clamp01(p.powerPress01()), 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));
		motions.put(BONE_BTN_PTT_SIDE, new BoneMotion(-0.12f * clamp01(p.pttPress01()), 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));

		// Front keypad buttons protrude 0.12 u past -0.84 u face -> +0.07 u leaves 0.05 u proud.
		motions.put(BONE_BTN_STEP_MINUS, new BoneMotion(0.0f, 0.0f, 0.07f * clamp01(p.minusPress01()), 0.0f, 0.0f, 0.0f));
		motions.put(BONE_BTN_STEP_PLUS, new BoneMotion(0.0f, 0.0f, 0.07f * clamp01(p.plusPress01()), 0.0f, 0.0f, 0.0f));
		motions.put(BONE_BTN_SCAN, new BoneMotion(0.0f, 0.0f, 0.07f * clamp01(p.scanPress01()), 0.0f, 0.0f, 0.0f));
		motions.put(BONE_BTN_SQUELCH, new BoneMotion(0.0f, 0.0f, 0.07f * clamp01(p.squelchPress01()), 0.0f, 0.0f, 0.0f));
		return motions;
	}

	public static float computePipScale(GeoModel geo, int viewportH) {
		ModelMetrics metrics = computeModelMetrics(geo, EquipmentAssetRegistry.EQUIPMENT_UNITS_PER_METER);
		return (TARGET_BODY_VIEWPORT_HEIGHT_FRAC * Math.max(1, viewportH)) / Math.max(0.1f, metrics.heightM());
	}

	public static List<ProjectedBoneHit> projectBoneHitboxes(
		GeoModel geo,
		PoseState pose,
		int viewportX0,
		int viewportY0,
		int viewportW,
		int viewportH
	) {
		return projectBoneHitboxes(geo, pose, 0.0f, TacticalRadioScreen.CENTER_OFFSET_Y, 1.0f, viewportX0, viewportY0, viewportW, viewportH);
	}

	public static List<ProjectedBoneHit> projectBoneHitboxes(
		GeoModel geo,
		PoseState pose,
		float offsetXNorm,
		float offsetYNorm,
		float modelScale,
		int viewportX0,
		int viewportY0,
		int viewportW,
		int viewportH
	) {
		Objects.requireNonNull(geo, "geo");
		float uPerM = EquipmentAssetRegistry.EQUIPMENT_UNITS_PER_METER;
		ModelMetrics metrics = computeModelMetrics(geo, uPerM);
		float basePipScale = (TARGET_BODY_VIEWPORT_HEIGHT_FRAC * Math.max(1, viewportH)) / Math.max(0.1f, metrics.heightM());
		Map<String, Matrix4f> boneMats = EquipmentWorldRenderer.resolveEquipmentBones(geo, uPerM, buildBoneMotions(pose));
		Matrix4f sceneMat = buildSceneMatrix(
			pose, offsetXNorm, offsetYNorm, modelScale,
			basePipScale, metrics.centerY(), viewportW, viewportH
		);

		float cxScreen = viewportX0 + viewportW * 0.5f;
		float cyScreen = viewportY0 + viewportH * 0.5f;

		List<ProjectedBoneHit> out = new ArrayList<>(INTERACTIVE_BONES.size());
		Vector3f tmp = new Vector3f();
		for (String boneName : INTERACTIVE_BONES) {
			GeoBone bone = geo.findBone(boneName).orElse(null);
			Matrix4f bm = boneMats.get(boneName);
			if (bone == null || bm == null || bone.quads().isEmpty()) {
				continue;
			}
			float minX = Float.POSITIVE_INFINITY;
			float minY = Float.POSITIVE_INFINITY;
			float minZ = Float.POSITIVE_INFINITY;
			float maxX = Float.NEGATIVE_INFINITY;
			float maxY = Float.NEGATIVE_INFINITY;
			float maxZ = Float.NEGATIVE_INFINITY;

			// Track outermost cap vertices so centerX/centerY stays on the exposed face even when depressed.
			float capSumX = 0.0f;
			float capSumY = 0.0f;
			int capCount = 0;
			float extremeCoord = isSideOrFrontControl(boneName) ? initCapExtreme(boneName) : 0.0f;

			for (BakedQuad q : bone.quads()) {
				for (BakedVertex v : q.vertices()) {
					if (isSideOrFrontControl(boneName)) {
						float metric = capMetric(boneName, v);
						if (isBetterCapMetric(boneName, metric, extremeCoord)) {
							extremeCoord = metric;
						}
					}
					bm.transformPosition(tmp.set(v.x(), v.y(), v.z()));
					sceneMat.transformPosition(tmp);
					float sx = cxScreen + basePipScale * tmp.x;
					float sy = cyScreen + basePipScale * tmp.y;
					float sz = -basePipScale * tmp.z;
					minX = Math.min(minX, sx);
					minY = Math.min(minY, sy);
					minZ = Math.min(minZ, sz);
					maxX = Math.max(maxX, sx);
					maxY = Math.max(maxY, sy);
					maxZ = Math.max(maxZ, sz);
				}
			}

			if (isSideOrFrontControl(boneName)) {
				for (BakedQuad q : bone.quads()) {
					for (BakedVertex v : q.vertices()) {
						if (Math.abs(capMetric(boneName, v) - extremeCoord) <= 0.14f) {
							bm.transformPosition(tmp.set(v.x(), v.y(), v.z()));
							sceneMat.transformPosition(tmp);
							capSumX += cxScreen + basePipScale * tmp.x;
							capSumY += cyScreen + basePipScale * tmp.y;
							capCount++;
						}
					}
				}
			}

			float centerX = capCount > 0 ? (capSumX / capCount) : (minX + maxX) * 0.5f;
			float centerY = capCount > 0 ? (capSumY / capCount) : (minY + maxY) * 0.5f;
			float depthZ = (minZ + maxZ) * 0.5f;
			out.add(new ProjectedBoneHit(boneName, minX, minY, maxX, maxY, centerX, centerY, depthZ));
		}

		out.sort(Comparator.comparingDouble(ProjectedBoneHit::depthZ).reversed());
		return List.copyOf(out);
	}

	/**
	 * Resolves which interactive 3D bone lies directly under {@code (mouseX, mouseY)}, using per-quad
	 * Z-buffer depth sorting and {@code body} occlusion so rear bones cannot be clicked through the casing.
	 */
	public static String hitTestBone(
		GeoModel geo,
		PoseState pose,
		float offsetXNorm,
		float offsetYNorm,
		float modelScale,
		int viewportX0,
		int viewportY0,
		int viewportW,
		int viewportH,
		double mouseX,
		double mouseY
	) {
		if (geo == null || !Double.isFinite(mouseX) || !Double.isFinite(mouseY)) {
			return null;
		}
		float uPerM = EquipmentAssetRegistry.EQUIPMENT_UNITS_PER_METER;
		ModelMetrics metrics = computeModelMetrics(geo, uPerM);
		float basePipScale = (TARGET_BODY_VIEWPORT_HEIGHT_FRAC * Math.max(1, viewportH)) / Math.max(0.1f, metrics.heightM());
		Map<String, Matrix4f> boneMats = EquipmentWorldRenderer.resolveEquipmentBones(geo, uPerM, buildBoneMotions(pose));
		Matrix4f sceneMat = buildSceneMatrix(
			pose, offsetXNorm, offsetYNorm, modelScale,
			basePipScale, metrics.centerY(), viewportW, viewportH
		);
		float cxScreen = viewportX0 + viewportW * 0.5f;
		float cyScreen = viewportY0 + viewportH * 0.5f;

		List<ScreenQuad> quads = new ArrayList<>(384);
		collectScreenQuads(geo, boneMats, sceneMat, cxScreen, cyScreen, basePipScale, BONE_BODY, false, quads);
		for (String boneName : INTERACTIVE_BONES) {
			collectScreenQuads(geo, boneMats, sceneMat, cxScreen, cyScreen, basePipScale, boneName, true, quads);
		}

		// Pass 1: Exact Z-buffered quad intersection across interactive controls + body casing.
		float bestZ = Float.NEGATIVE_INFINITY;
		String bestBone = null;
		float bestBodyZ = Float.NEGATIVE_INFINITY;

		for (ScreenQuad sq : quads) {
			if (mouseX < sq.minX() - 0.5 || mouseX > sq.maxX() + 0.5
				|| mouseY < sq.minY() - 0.5 || mouseY > sq.maxY() + 0.5) {
				continue;
			}
			float hitZ = sampleQuadDepth(sq, (float) mouseX, (float) mouseY, 0.25f);
			if (!Float.isFinite(hitZ)) {
				continue;
			}
			if (sq.interactive()) {
				if (hitZ > bestZ) {
					bestZ = hitZ;
					bestBone = sq.boneName();
				}
			} else if (hitZ > bestBodyZ) {
				bestBodyZ = hitZ;
			}
		}

		if (bestBone != null && bestZ >= bestBodyZ - 0.35f) {
			return bestBone;
		}

		// Pass 2: Small 2.0 px edge tolerance for small controls, still blocked if body strictly occludes from front.
		float padBestZ = Float.NEGATIVE_INFINITY;
		String padBestBone = null;
		for (ScreenQuad sq : quads) {
			if (!sq.interactive()) {
				continue;
			}
			if (mouseX < sq.minX() - 2.0 || mouseX > sq.maxX() + 2.0
				|| mouseY < sq.minY() - 2.0 || mouseY > sq.maxY() + 2.0) {
				continue;
			}
			float hitZ = sampleQuadDepth(sq, (float) mouseX, (float) mouseY, 2.0f);
			if (!Float.isFinite(hitZ)) {
				continue;
			}
			if (hitZ >= bestBodyZ - 0.45f && hitZ > padBestZ) {
				padBestZ = hitZ;
				padBestBone = sq.boneName();
			}
		}
		return padBestBone;
	}

	public static float[] projectScreenGlassQuad(
		GeoModel geo,
		PoseState pose,
		int viewportX0,
		int viewportY0,
		int viewportW,
		int viewportH
	) {
		return projectScreenGlassQuad(geo, pose, 0.0f, TacticalRadioScreen.CENTER_OFFSET_Y, 1.0f, viewportX0, viewportY0, viewportW, viewportH);
	}

	/**
	 * Projects the 4 front corners of {@code screen_glass} ({@code TL, TR, BR, BL}) in GUI pixels
	 * using the exact PiP transform so the live LCD overlay sits pixel-for-pixel inside the 3D frame.
	 */
	public static float[] projectScreenGlassQuad(
		GeoModel geo,
		PoseState pose,
		float offsetXNorm,
		float offsetYNorm,
		float modelScale,
		int viewportX0,
		int viewportY0,
		int viewportW,
		int viewportH
	) {
		Objects.requireNonNull(geo, "geo");
		float uPerM = EquipmentAssetRegistry.EQUIPMENT_UNITS_PER_METER;
		ModelMetrics metrics = computeModelMetrics(geo, uPerM);
		float basePipScale = (TARGET_BODY_VIEWPORT_HEIGHT_FRAC * Math.max(1, viewportH)) / Math.max(0.1f, metrics.heightM());
		Map<String, Matrix4f> boneMats = EquipmentWorldRenderer.resolveEquipmentBones(geo, uPerM, buildBoneMotions(pose));
		Matrix4f sceneMat = buildSceneMatrix(
			pose, offsetXNorm, offsetYNorm, modelScale,
			basePipScale, metrics.centerY(), viewportW, viewportH
		);

		GeoBone screenBone = geo.findBone(BONE_SCREEN_GLASS).orElse(null);
		Matrix4f screenMat = boneMats.get(BONE_SCREEN_GLASS);
		if (screenBone == null || screenMat == null || screenBone.quads().isEmpty()) {
			return new float[8];
		}

		// Find exact front-face (-Z_geo) rectangle of screen_glass in bone-local geo units.
		float minX = Float.POSITIVE_INFINITY;
		float maxX = Float.NEGATIVE_INFINITY;
		float minY = Float.POSITIVE_INFINITY;
		float maxY = Float.NEGATIVE_INFINITY;
		float frontZ = Float.POSITIVE_INFINITY;
		for (BakedQuad q : screenBone.quads()) {
			for (BakedVertex v : q.vertices()) {
				minX = Math.min(minX, v.x());
				maxX = Math.max(maxX, v.x());
				minY = Math.min(minY, v.y());
				maxY = Math.max(maxY, v.y());
				frontZ = Math.min(frontZ, v.z());
			}
		}

		// Slight 0.02 u inner margin keeps the LCD cleanly nested inside the 3D bezel lips.
		float inset = 0.02f;
		float xL = minX + inset;
		float xR = maxX - inset;
		float yT = maxY - inset;
		float yB = minY + inset;
		float z = frontZ - 0.005f;

		float[][] corners = {
			{xL, yT, z}, // TL
			{xR, yT, z}, // TR
			{xR, yB, z}, // BR
			{xL, yB, z}  // BL
		};
		float cxScreen = viewportX0 + viewportW * 0.5f;
		float cyScreen = viewportY0 + viewportH * 0.5f;
		float[] out = new float[8];
		Vector3f tmp = new Vector3f();
		for (int i = 0; i < 4; i++) {
			screenMat.transformPosition(tmp.set(corners[i][0], corners[i][1], corners[i][2]));
			sceneMat.transformPosition(tmp);
			out[i * 2] = cxScreen + basePipScale * tmp.x;
			out[i * 2 + 1] = cyScreen + basePipScale * tmp.y;
		}
		return out;
	}

	private static void emitBodyAndControls(
		PoseStack.Pose pose,
		VertexConsumer vc,
		GeoModel geo,
		Map<String, Matrix4f> boneMats,
		float unitsPerMeter,
		Matrix3f lightingNormalMat,
		PoseState poseState
	) {
		Matrix4f basePose = pose.pose();
		Matrix4f worldMat = new Matrix4f();
		Matrix3f boneRot = new Matrix3f();
		Matrix3f viewNormMat = new Matrix3f();
		Vector3f pos = new Vector3f();
		Vector3f viewNorm = new Vector3f();

		for (GeoBone bone : geo.bones()) {
			String name = bone.name();
			if (BONE_LED_STATUS.equals(name) || BONE_SCREEN_GLASS.equals(name)) {
				continue;
			}
			Matrix4f bm = boneMats.get(name);
			if (bm == null || bone.quads().isEmpty()) {
				continue;
			}
			int baseTint = 0xFFFFFFFF;
			if (poseState.powerOn() && BONE_BTN_SCAN.equals(name) && poseState.scanPress01() > 0.25f) {
				baseTint = 0xFFD2FAFF;
			} else if (poseState.powerOn() && BONE_BTN_SQUELCH.equals(name) && poseState.squelchPress01() > 0.25f) {
				baseTint = 0xFFFFEBCC;
			}
			if (name.equals(poseState.hoveredBone())) {
				baseTint = Pseudo3DUiToolkit.lerpArgb(baseTint, 0xFFFFF4D8, 0.25f);
			}

			worldMat.set(basePose).mul(bm);
			boneRot.set(bm);
			viewNormMat.set(lightingNormalMat).mul(boneRot).scale(unitsPerMeter);

			for (BakedQuad q : bone.quads()) {
				viewNormMat.transform(viewNorm.set(q.nx(), q.ny(), q.nz())).normalize();
				int shaded = computeStudioShade(baseTint, viewNorm);
				emitShadedQuad(vc, worldMat, q, shaded, pos);
			}
		}
	}

	private static void emitEmissiveParts(
		PoseStack.Pose pose,
		VertexConsumer vc,
		GeoModel geo,
		Map<String, Matrix4f> boneMats,
		PoseState poseState
	) {
		Matrix4f basePose = pose.pose();
		Vector3f pos = new Vector3f();

		GeoBone ledBone = geo.findBone(BONE_LED_STATUS).orElse(null);
		Matrix4f ledMat = boneMats.get(BONE_LED_STATUS);
		if (ledBone != null && ledMat != null && !ledBone.quads().isEmpty()) {
			Matrix4f worldMat = new Matrix4f(basePose).mul(ledMat);
			for (BakedQuad q : ledBone.quads()) {
				emitFlatWhiteQuad(vc, worldMat, q, poseState.ledArgb(), pos);
			}
		}

		GeoBone scrBone = geo.findBone(BONE_SCREEN_GLASS).orElse(null);
		Matrix4f scrMat = boneMats.get(BONE_SCREEN_GLASS);
		if (scrBone != null && scrMat != null && !scrBone.quads().isEmpty()) {
			Matrix4f worldMat = new Matrix4f(basePose).mul(scrMat);
			int screenBg = poseState.powerOn() ? 0xFF142416 : 0xFF141816;
			for (BakedQuad q : scrBone.quads()) {
				emitFlatWhiteQuad(vc, worldMat, q, screenBg, pos);
			}
		}
	}

	private static void emitHoverRim(
		PoseStack.Pose pose,
		VertexConsumer vc,
		GeoBone bone,
		Matrix4f boneMat
	) {
		Matrix4f worldMat = new Matrix4f(pose.pose()).mul(boneMat);
		Vector3f pos = new Vector3f();

		float cx = 0.0f, cy = 0.0f, cz = 0.0f;
		int count = 0;
		for (BakedQuad q : bone.quads()) {
			for (BakedVertex v : q.vertices()) {
				cx += v.x();
				cy += v.y();
				cz += v.z();
				count++;
			}
		}
		if (count == 0) {
			return;
		}
		cx /= count;
		cy /= count;
		cz /= count;

		for (BakedQuad q : bone.quads()) {
			// Reverse vertex order (v3, v2, v1, v0) with outward inflation so backface culling reveals only a crisp rim!
			BakedVertex[] verts = {q.v3(), q.v2(), q.v1(), q.v0()};
			for (BakedVertex v : verts) {
				float dx = v.x() - cx;
				float dy = v.y() - cy;
				float dz = v.z() - cz;
				float len = (float) Math.sqrt(dx * dx + dy * dy + dz * dz);
				float inv = len > 1e-5f ? HOVER_RIM_INFLATE_GEO / len : 0.0f;
				float rx = v.x() + dx * inv + q.nx() * (HOVER_RIM_INFLATE_GEO * 0.55f);
				float ry = v.y() + dy * inv + q.ny() * (HOVER_RIM_INFLATE_GEO * 0.55f);
				float rz = v.z() + dz * inv + q.nz() * (HOVER_RIM_INFLATE_GEO * 0.55f);
				worldMat.transformPosition(pos.set(rx, ry, rz));
				vc.addVertex(
					pos.x, pos.y, pos.z, HOVER_RIM_ARGB,
					0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT,
					0.0f, 1.0f, 0.0f
				);
			}
		}
	}

	private static void emitShadedQuad(
		VertexConsumer vc,
		Matrix4f worldMat,
		BakedQuad q,
		int color,
		Vector3f pos
	) {
		BakedVertex[] verts = q.vertices();
		for (BakedVertex v : verts) {
			worldMat.transformPosition(pos.set(v.x(), v.y(), v.z()));
			vc.addVertex(
				pos.x, pos.y, pos.z, color,
				v.u(), v.v(), OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT,
				0.0f, 1.0f, 0.0f
			);
		}
	}

	private static void emitFlatWhiteQuad(
		VertexConsumer vc,
		Matrix4f worldMat,
		BakedQuad q,
		int color,
		Vector3f pos
	) {
		BakedVertex[] verts = q.vertices();
		for (BakedVertex v : verts) {
			worldMat.transformPosition(pos.set(v.x(), v.y(), v.z()));
			vc.addVertex(
				pos.x, pos.y, pos.z, color,
				0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT,
				0.0f, 1.0f, 0.0f
			);
		}
	}

	private static int computeStudioShade(int baseTintArgb, Vector3f viewNorm) {
		float key = Math.max(0.0f, viewNorm.dot(KEY_LIGHT)) * 0.44f;
		float fill = Math.max(0.0f, viewNorm.dot(FILL_LIGHT)) * 0.20f;
		float rim = (float) Math.pow(Math.max(0.0f, 1.0f - Math.abs(viewNorm.z)), 2.2) * 0.14f;
		float intensity = Math.clamp(0.58f + key + fill + rim, 0.46f, 1.15f);
		return Pseudo3DUiToolkit.scaleRgb(baseTintArgb, intensity);
	}

	private static Matrix4f buildSceneMatrix(
		PoseState pose,
		float offsetXNorm,
		float offsetYNorm,
		float modelScale,
		float basePipScale,
		float modelCenterY,
		int viewportW,
		int viewportH
	) {
		PoseState p = pose != null ? pose : new PoseState(
			-6.0f, 3.0f, 0.0f, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF282D30, false, null
		);
		float safeScale = Math.max(1e-3f, basePipScale);
		float dxUnits = (clampFinite(offsetXNorm, -2.0f, 2.0f, 0.0f) * Math.max(1, viewportW)) / safeScale;
		float dyUnits = (clampFinite(offsetYNorm, -2.0f, 2.0f, 0.0f) * Math.max(1, viewportH)) / safeScale;
		float mScale = clampFinite(modelScale, 0.05f, 4.0f, 1.0f);
		Quaternionf viewRot = buildViewRotation(p.yawDeg(), p.pitchDeg(), p.rollDeg());
		return new Matrix4f()
			.translate(dxUnits, dyUnits, 0.0f)
			.scale(mScale, mScale, mScale)
			.rotate(viewRot)
			.translate(0.0f, -modelCenterY, 0.0f);
	}

	private static Quaternionf buildViewRotation(float yawDeg, float pitchDeg, float rollDeg) {
		return new Quaternionf()
			.rotationX((float) Math.PI + (float) Math.toRadians(clampFinite(pitchDeg, -89.0f, 89.0f, 0.0f)))
			.rotateY((float) Math.PI + (float) Math.toRadians(wrapDegrees(yawDeg)))
			.rotateZ((float) Math.toRadians(clampFinite(rollDeg, -45.0f, 45.0f, 0.0f)));
	}

	private static Matrix3f buildLightingNormalMat(float yawDeg, float pitchDeg, float rollDeg) {
		return new Matrix3f().rotation(
			new Quaternionf()
				.rotationX((float) Math.toRadians(clampFinite(pitchDeg, -89.0f, 89.0f, 0.0f)))
				.rotateY((float) Math.PI + (float) Math.toRadians(wrapDegrees(yawDeg)))
				.rotateZ((float) Math.toRadians(clampFinite(rollDeg, -45.0f, 45.0f, 0.0f)))
		);
	}

	private static ModelMetrics computeModelMetrics(GeoModel geo, float unitsPerMeter) {
		float invU = 1.0f / Math.max(1.0f, unitsPerMeter);
		float bodyMinY = Float.POSITIVE_INFINITY;
		float bodyMaxY = Float.NEGATIVE_INFINITY;
		float allMinY = Float.POSITIVE_INFINITY;
		float allMaxY = Float.NEGATIVE_INFINITY;
		for (GeoBone bone : geo.bones()) {
			boolean isAntenna = BONE_ANTENNA.equals(bone.name());
			for (BakedQuad q : bone.quads()) {
				for (BakedVertex v : q.vertices()) {
					float y = v.y() * invU;
					allMinY = Math.min(allMinY, y);
					allMaxY = Math.max(allMaxY, y);
					if (!isAntenna) {
						bodyMinY = Math.min(bodyMinY, y);
						bodyMaxY = Math.max(bodyMaxY, y);
					}
				}
			}
		}
		if (Float.isFinite(bodyMinY) && Float.isFinite(bodyMaxY) && bodyMaxY > bodyMinY) {
			return new ModelMetrics((bodyMinY + bodyMaxY) * 0.5f, bodyMaxY - bodyMinY);
		}
		if (!Float.isFinite(allMinY) || !Float.isFinite(allMaxY) || allMaxY <= allMinY) {
			return new ModelMetrics(0.185f, 0.373f);
		}
		return new ModelMetrics((allMinY + allMaxY) * 0.5f, allMaxY - allMinY);
	}

	private static void collectScreenQuads(
		GeoModel geo,
		Map<String, Matrix4f> boneMats,
		Matrix4f sceneMat,
		float cxScreen,
		float cyScreen,
		float basePipScale,
		String boneName,
		boolean interactive,
		List<ScreenQuad> out
	) {
		GeoBone bone = geo.findBone(boneName).orElse(null);
		Matrix4f bm = boneMats.get(boneName);
		if (bone == null || bm == null || bone.quads().isEmpty()) {
			return;
		}
		Vector3f tmp = new Vector3f();
		for (BakedQuad q : bone.quads()) {
			float[] xs = new float[4];
			float[] ys = new float[4];
			float[] zs = new float[4];
			float minX = Float.POSITIVE_INFINITY;
			float minY = Float.POSITIVE_INFINITY;
			float maxX = Float.NEGATIVE_INFINITY;
			float maxY = Float.NEGATIVE_INFINITY;
			float maxZ = Float.NEGATIVE_INFINITY;
			BakedVertex[] verts = q.vertices();
			for (int i = 0; i < 4; i++) {
				BakedVertex v = verts[i];
				bm.transformPosition(tmp.set(v.x(), v.y(), v.z()));
				sceneMat.transformPosition(tmp);
				xs[i] = cxScreen + basePipScale * tmp.x;
				ys[i] = cyScreen + basePipScale * tmp.y;
				zs[i] = -basePipScale * tmp.z;
				minX = Math.min(minX, xs[i]);
				minY = Math.min(minY, ys[i]);
				maxX = Math.max(maxX, xs[i]);
				maxY = Math.max(maxY, ys[i]);
				maxZ = Math.max(maxZ, zs[i]);
			}
			out.add(new ScreenQuad(boneName, interactive, xs, ys, zs, minX, minY, maxX, maxY, maxZ));
		}
	}

	private static float sampleQuadDepth(ScreenQuad sq, float px, float py, float padPx) {
		float z0 = sampleTriangleDepth(
			sq.xs()[0], sq.ys()[0], sq.zs()[0],
			sq.xs()[1], sq.ys()[1], sq.zs()[1],
			sq.xs()[2], sq.ys()[2], sq.zs()[2],
			px, py, padPx
		);
		float z1 = sampleTriangleDepth(
			sq.xs()[0], sq.ys()[0], sq.zs()[0],
			sq.xs()[2], sq.ys()[2], sq.zs()[2],
			sq.xs()[3], sq.ys()[3], sq.zs()[3],
			px, py, padPx
		);
		if (Float.isFinite(z0) && Float.isFinite(z1)) {
			return Math.max(z0, z1);
		}
		return Float.isFinite(z0) ? z0 : z1;
	}

	private static float sampleTriangleDepth(
		float ax, float ay, float az,
		float bx, float by, float bz,
		float cx, float cy, float cz,
		float px, float py, float padPx
	) {
		float v0x = bx - ax;
		float v0y = by - ay;
		float v1x = cx - ax;
		float v1y = cy - ay;
		float area2 = v0x * v1y - v0y * v1x;
		if (Math.abs(area2) < 1e-4f) {
			return Float.NaN;
		}
		float invArea = 1.0f / area2;
		float v2x = px - ax;
		float v2y = py - ay;
		float u = (v2x * v1y - v2y * v1x) * invArea;
		float v = (v0x * v2y - v0y * v2x) * invArea;
		float w = 1.0f - u - v;

		float tol = padPx > 0.0f ? (padPx / Math.max(1.0f, (float) Math.sqrt(Math.abs(area2)))) : 0.01f;
		if (u >= -tol && v >= -tol && w >= -tol) {
			return w * az + u * bz + v * cz;
		}
		return Float.NaN;
	}

	private static boolean isSideOrFrontControl(String boneName) {
		return BONE_BTN_POWER_SIDE.equals(boneName)
			|| BONE_BTN_PTT_SIDE.equals(boneName)
			|| BONE_BTN_STEP_MINUS.equals(boneName)
			|| BONE_BTN_STEP_PLUS.equals(boneName)
			|| BONE_BTN_SCAN.equals(boneName)
			|| BONE_BTN_SQUELCH.equals(boneName);
	}

	private static float initCapExtreme(String boneName) {
		return BONE_BTN_PTT_SIDE.equals(boneName) ? Float.NEGATIVE_INFINITY : Float.POSITIVE_INFINITY;
	}

	private static float capMetric(String boneName, BakedVertex v) {
		if (BONE_BTN_POWER_SIDE.equals(boneName) || BONE_BTN_PTT_SIDE.equals(boneName)) {
			return v.x();
		}
		return v.z();
	}

	private static boolean isBetterCapMetric(String boneName, float candidate, float current) {
		return BONE_BTN_PTT_SIDE.equals(boneName) ? (candidate > current) : (candidate < current);
	}

	private static RenderPipeline radioSolidPipeline() {
		RenderPipeline cached = solidPipeline;
		if (cached != null) {
			return cached;
		}
		RenderPipeline created = RenderPipelines.entity(new RenderPipelines.EntityParameters(RADIO_SOLID_VARIANT, null));
		solidPipeline = created;
		return created;
	}

	private static RenderPipeline radioRimPipeline() {
		RenderPipeline cached = rimPipeline;
		if (cached != null) {
			return cached;
		}
		RenderPipeline created = RenderPipelines.entity(new RenderPipelines.EntityParameters(RADIO_RIM_VARIANT, null));
		rimPipeline = created;
		return created;
	}

	private static RenderType radioSolidType(Identifier textureId) {
		return SOLID_TYPES.computeIfAbsent(
			Objects.requireNonNull(textureId, "textureId"),
			id -> RenderType.create(
				"sector0_tactical_radio_solid",
				RenderSetup.builder(stage -> radioSolidPipeline())
					.withTexture("Sampler0", id)
					.useLightmap()
					.useOverlay()
					.createRenderSetup()
			)
		);
	}

	private static RenderType radioRimType(Identifier textureId) {
		return RIM_TYPES.computeIfAbsent(
			Objects.requireNonNull(textureId, "textureId"),
			id -> RenderType.create(
				"sector0_tactical_radio_rim",
				RenderSetup.builder(stage -> radioRimPipeline())
					.withTexture("Sampler0", id)
					.useLightmap()
					.useOverlay()
					.createRenderSetup()
			)
		);
	}

	private static float clamp01(float v) {
		return Float.isFinite(v) ? Math.clamp(v, 0.0f, 1.0f) : 0.0f;
	}

	private static float clampFinite(float v, float min, float max, float fallback) {
		return Float.isFinite(v) ? Math.clamp(v, min, max) : fallback;
	}

	private static float wrapDegrees(float deg) {
		if (!Float.isFinite(deg)) {
			return 0.0f;
		}
		float wrapped = deg % 360.0f;
		if (wrapped > 180.0f) {
			wrapped -= 360.0f;
		} else if (wrapped < -180.0f) {
			wrapped += 360.0f;
		}
		return wrapped;
	}
}
