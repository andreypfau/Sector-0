package com.sector0.client.hud;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.renderpearl.api.pipeline.BlendFunction;
import com.mojang.renderpearl.api.pipeline.ColorTargetState;
import com.mojang.renderpearl.api.pipeline.CompareOp;
import com.mojang.renderpearl.api.pipeline.DepthStencilState;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.hud.VehicleXRay3DMeshBuilder.DamageVisualTier;
import com.sector0.client.hud.VehicleXRay3DMeshBuilder.InternalBox;
import com.sector0.client.hud.VehicleXRay3DMeshBuilder.ModelBounds;
import com.sector0.client.hud.VehicleXRay3DMeshBuilder.ModuleVisualState;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.TrackSplineSolver;
import com.sector0.client.model.TrackSplineSolver.TrackLinkPose;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.DeployBoneAnimDef;
import com.sector0.client.model.VehicleSpec.ModuleDef;
import com.sector0.client.model.VehicleSpec.ModuleKind;
import com.sector0.client.model.VehicleSpec.WheelDef;
import com.sector0.client.protocol.Sector0Messages.SpallRay;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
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
 * Hardware-accelerated Vulkan/RenderPearl 3D Picture-in-Picture HUD renderers for:
 * <ol>
 *   <li>{@link OwnTankHologramRenderer}: live bottom-left War Thunder 3D translucent vehicle status hologram
 *       rendered directly from the active vehicle's {@link GeoModel} + detailed 3D internal modules &amp; seated
 *       cubic Minecraft crewmen.</li>
 *   <li>{@link XRayHitcamRenderer}: animated top-right War Thunder 3D X-Ray penetration &amp; spall hit-cam
 *       rendered directly from the struck vehicle's real {@link GeoModel}.</li>
 * </ol>
 * Using two distinct {@link PictureInPictureRenderer} subclasses guarantees each widget retains its own
 * persistent GPU color+depth texture with zero per-frame texture reallocations.
 */
public final class VehicleXRayPipRenderer {
	private static final float[][] FACE_NORMALS = {
		{ 0.0f, -1.0f,  0.0f},
		{ 0.0f,  1.0f,  0.0f},
		{ 0.0f,  0.0f, -1.0f},
		{ 0.0f,  0.0f,  1.0f},
		{-1.0f,  0.0f,  0.0f},
		{ 1.0f,  0.0f,  0.0f}
	};
	private static final float[][][] UNIT_FACE_CORNERS = {
		{{-0.5f, -0.5f, -0.5f}, { 0.5f, -0.5f, -0.5f}, { 0.5f, -0.5f,  0.5f}, {-0.5f, -0.5f,  0.5f}}, // -Y
		{{-0.5f,  0.5f, -0.5f}, {-0.5f,  0.5f,  0.5f}, { 0.5f,  0.5f,  0.5f}, { 0.5f,  0.5f, -0.5f}}, // +Y
		{{-0.5f, -0.5f, -0.5f}, {-0.5f,  0.5f, -0.5f}, { 0.5f,  0.5f, -0.5f}, { 0.5f, -0.5f, -0.5f}}, // -Z
		{{-0.5f, -0.5f,  0.5f}, { 0.5f, -0.5f,  0.5f}, { 0.5f,  0.5f,  0.5f}, {-0.5f,  0.5f,  0.5f}}, // +Z
		{{-0.5f, -0.5f, -0.5f}, {-0.5f, -0.5f,  0.5f}, {-0.5f,  0.5f,  0.5f}, {-0.5f,  0.5f, -0.5f}}, // -X
		{{ 0.5f, -0.5f, -0.5f}, { 0.5f,  0.5f, -0.5f}, { 0.5f,  0.5f,  0.5f}, { 0.5f, -0.5f,  0.5f}}  // +X
	};

	private static final EntityRenderPipelineVariant XRAY_SOLID_VARIANT = new EntityRenderPipelineVariant(
		"sector0_xray_solid_studio",
		new ColorTargetState(BlendFunction.TRANSLUCENT),
		new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, true),
		EntityRenderPipelineVariant.Lighting.NONE,
		false, true, false, true, false, true, false, false, false
	);
	private static final EntityRenderPipelineVariant XRAY_SHELL_VARIANT = new EntityRenderPipelineVariant(
		"sector0_xray_shell_fresnel",
		new ColorTargetState(BlendFunction.TRANSLUCENT),
		new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, false),
		EntityRenderPipelineVariant.Lighting.NONE,
		false, true, false, true, false, true, false, false, false
	);
	private static final EntityRenderPipelineVariant XRAY_GLOW_VARIANT = new EntityRenderPipelineVariant(
		"sector0_xray_ballistics_glow",
		new ColorTargetState(BlendFunction.LIGHTNING),
		new DepthStencilState(CompareOp.ALWAYS_PASS, false),
		EntityRenderPipelineVariant.Lighting.NONE,
		false, true, false, false, false, true, false, false, true
	);

	private static volatile RenderPipeline solidPipeline;
	private static volatile RenderPipeline shellPipeline;
	private static volatile RenderPipeline glowPipeline;
	private static final ConcurrentHashMap<Identifier, RenderType> SOLID_TYPES = new ConcurrentHashMap<>();
	private static final ConcurrentHashMap<Identifier, RenderType> SHELL_TYPES = new ConcurrentHashMap<>();
	private static final ConcurrentHashMap<Identifier, RenderType> GLOW_TYPES = new ConcurrentHashMap<>();

	private VehicleXRayPipRenderer() {
	}

	public static float quantizeAngleRad(float rad, float stepDeg) {
		if (!Float.isFinite(rad) || !Float.isFinite(stepDeg) || stepDeg <= 0.0f) {
			return 0.0f;
		}
		float stepRad = (float) Math.toRadians(stepDeg);
		return Math.round(rad / stepRad) * stepRad;
	}

	public static float quantizeStep(float value, float step) {
		if (!Float.isFinite(value) || !Float.isFinite(step) || step <= 0.0f) {
			return 0.0f;
		}
		return Math.round(value / step) * step;
	}

	public static float[] quantizeOffsets(float[] offsets, float step) {
		if (offsets == null || offsets.length == 0) {
			return offsets;
		}
		float[] out = new float[offsets.length];
		for (int i = 0; i < offsets.length; i++) {
			out[i] = quantizeStep(offsets[i], step);
		}
		return out;
	}

	private static boolean floatArrayListEquals(List<float[]> a, List<float[]> b) {
		if (a == b) {
			return true;
		}
		if (a == null || b == null || a.size() != b.size()) {
			return false;
		}
		for (int i = 0; i < a.size(); i++) {
			if (!Arrays.equals(a.get(i), b.get(i))) {
				return false;
			}
		}
		return true;
	}

	private static int floatArrayListHashCode(List<float[]> list) {
		if (list == null) {
			return 0;
		}
		int h = 1;
		for (float[] arr : list) {
			h = 31 * h + Arrays.hashCode(arr);
		}
		return h;
	}

	public record HitcamBallistics(
		float[] incomingStartHull,
		float[] entryHull,
		List<float[]> pathHull,
		List<SpallRay> spallRaysHull,
		float[] apheBurstHull,
		float shellProgress,
		float entryFlashAlpha,
		float spallProgress
	) {
		@Override
		public boolean equals(Object o) {
			if (this == o) return true;
			if (!(o instanceof HitcamBallistics other)) return false;
			return Float.compare(shellProgress, other.shellProgress) == 0
				&& Float.compare(entryFlashAlpha, other.entryFlashAlpha) == 0
				&& Float.compare(spallProgress, other.spallProgress) == 0
				&& Arrays.equals(incomingStartHull, other.incomingStartHull)
				&& Arrays.equals(entryHull, other.entryHull)
				&& floatArrayListEquals(pathHull, other.pathHull)
				&& Objects.equals(spallRaysHull, other.spallRaysHull)
				&& Arrays.equals(apheBurstHull, other.apheBurstHull);
		}

		@Override
		public int hashCode() {
			int h = Objects.hash(spallRaysHull, shellProgress, entryFlashAlpha, spallProgress);
			h = 31 * h + Arrays.hashCode(incomingStartHull);
			h = 31 * h + Arrays.hashCode(entryHull);
			h = 31 * h + floatArrayListHashCode(pathHull);
			h = 31 * h + Arrays.hashCode(apheBurstHull);
			return h;
		}
	}

	public record SceneData(
		VehicleAssets assets,
		Map<String, Matrix4f> hullBones,
		float[] leftWheelOffsets,
		float[] rightWheelOffsets,
		float leftTrackDist,
		float rightTrackDist,
		ModelBounds bounds,
		List<InternalBox> internalBoxes,
		DamageVisualTier leftTrackTier,
		DamageVisualTier rightTrackTier,
		float viewYawRad,
		float viewPitchRad,
		float masterAlpha,
		boolean hitcamMode,
		HitcamBallistics ballistics,
		Map<String, DamageVisualTier> boneDamageTiers
	) {
		public SceneData {
			boneDamageTiers = boneDamageTiers == null ? Map.of() : Map.copyOf(boneDamageTiers);
		}

		public SceneData(
			VehicleAssets assets,
			Map<String, Matrix4f> hullBones,
			float[] leftWheelOffsets,
			float[] rightWheelOffsets,
			float leftTrackDist,
			float rightTrackDist,
			ModelBounds bounds,
			List<InternalBox> internalBoxes,
			DamageVisualTier leftTrackTier,
			DamageVisualTier rightTrackTier,
			float viewYawRad,
			float viewPitchRad,
			float masterAlpha,
			boolean hitcamMode,
			HitcamBallistics ballistics
		) {
			this(
				assets, hullBones, leftWheelOffsets, rightWheelOffsets,
				leftTrackDist, rightTrackDist, bounds, internalBoxes,
				leftTrackTier, rightTrackTier, viewYawRad, viewPitchRad,
				masterAlpha, hitcamMode, ballistics, Map.of()
			);
		}

		@Override
		public boolean equals(Object o) {
			if (this == o) return true;
			if (!(o instanceof SceneData other)) return false;
			return Float.compare(leftTrackDist, other.leftTrackDist) == 0
				&& Float.compare(rightTrackDist, other.rightTrackDist) == 0
				&& Float.compare(viewYawRad, other.viewYawRad) == 0
				&& Float.compare(viewPitchRad, other.viewPitchRad) == 0
				&& Float.compare(masterAlpha, other.masterAlpha) == 0
				&& hitcamMode == other.hitcamMode
				&& Objects.equals(assets, other.assets)
				&& Objects.equals(hullBones, other.hullBones)
				&& Arrays.equals(leftWheelOffsets, other.leftWheelOffsets)
				&& Arrays.equals(rightWheelOffsets, other.rightWheelOffsets)
				&& Objects.equals(bounds, other.bounds)
				&& Objects.equals(internalBoxes, other.internalBoxes)
				&& leftTrackTier == other.leftTrackTier
				&& rightTrackTier == other.rightTrackTier
				&& Objects.equals(ballistics, other.ballistics)
				&& Objects.equals(boneDamageTiers, other.boneDamageTiers);
		}

		@Override
		public int hashCode() {
			int h = Objects.hash(
				assets, hullBones, leftTrackDist, rightTrackDist, bounds, internalBoxes,
				leftTrackTier, rightTrackTier, viewYawRad, viewPitchRad, masterAlpha,
				hitcamMode, ballistics, boneDamageTiers
			);
			h = 31 * h + Arrays.hashCode(leftWheelOffsets);
			h = 31 * h + Arrays.hashCode(rightWheelOffsets);
			return h;
		}
	}

	/**
	 * Maps damaged exterior bones (6x6 tires, rocket pods, rear spades, hydraulic outriggers)
	 * to their worst {@link DamageVisualTier} so 3D X-Ray PiP highlights damaged hardware directly on the mesh.
	 */
	public static Map<String, DamageVisualTier> buildModuleBoneDamageTiers(
		VehicleSpec spec,
		Map<String, ModuleVisualState> visualStates
	) {
		if (spec == null || visualStates == null || visualStates.isEmpty()) {
			return Map.of();
		}
		Map<String, DamageVisualTier> out = new HashMap<>();
		if (spec.wheeled() != null) {
			for (WheelDef wheel : spec.wheeled().wheels()) {
				ModuleVisualState st = visualStates.get(wheel.moduleId());
				if (st != null) {
					mergeBoneTier(out, wheel.bone(), st.tier());
				}
			}
		}
		for (ModuleDef mod : spec.modules()) {
			ModuleVisualState st = visualStates.get(mod.id());
			if (st == null || st.tier() == DamageVisualTier.INTACT) {
				continue;
			}
			ModuleKind kind = mod.kind();
			if (kind == ModuleKind.WHEEL_TIRE || kind == ModuleKind.ROCKET_POD || kind == ModuleKind.STABILIZER_JACK) {
				mergeBoneTier(out, mod.parentBone(), st.tier());
			}
			if (kind == ModuleKind.STABILIZER_JACK && spec.deploy() != null) {
				for (DeployBoneAnimDef anim : spec.deploy().animatedBones()) {
					String lower = anim.bone().toLowerCase(Locale.ROOT);
					if (lower.contains("outrigger") || lower.contains("spade") || lower.contains("jack")) {
						mergeBoneTier(out, anim.bone(), st.tier());
					}
				}
			}
		}
		return out.isEmpty() ? Map.of() : Map.copyOf(out);
	}

	private static void mergeBoneTier(Map<String, DamageVisualTier> out, String boneName, DamageVisualTier tier) {
		if (boneName == null || boneName.isEmpty() || tier == null || tier == DamageVisualTier.INTACT) {
			return;
		}
		DamageVisualTier prev = out.get(boneName);
		if (prev == null || tier.ordinal() > prev.ordinal()) {
			out.put(boneName, tier);
		}
	}

	public record OwnTankHologramState(
		SceneData scene,
		int x0,
		int y0,
		int x1,
		int y1,
		float scale,
		ScreenRectangle scissorArea,
		ScreenRectangle bounds
	) implements PictureInPictureRenderState {
		public OwnTankHologramState(
			SceneData scene,
			int x0, int y0, int x1, int y1,
			float scale,
			ScreenRectangle scissorArea
		) {
			this(scene, x0, y0, x1, y1, scale, scissorArea, PictureInPictureRenderState.getBounds(x0, y0, x1, y1, scissorArea));
		}
	}

	public record XRayHitcamState(
		SceneData scene,
		int x0,
		int y0,
		int x1,
		int y1,
		float scale,
		ScreenRectangle scissorArea,
		ScreenRectangle bounds
	) implements PictureInPictureRenderState {
		public XRayHitcamState(
			SceneData scene,
			int x0, int y0, int x1, int y1,
			float scale,
			ScreenRectangle scissorArea
		) {
			this(scene, x0, y0, x1, y1, scale, scissorArea, PictureInPictureRenderState.getBounds(x0, y0, x1, y1, scissorArea));
		}
	}

	public static final class OwnTankHologramRenderer extends PictureInPictureRenderer<OwnTankHologramState> {
		private SceneData lastRenderedScene;
		private float lastRenderedScale = Float.NaN;

		@Override
		public Class<OwnTankHologramState> getRenderStateClass() {
			return OwnTankHologramState.class;
		}

		@Override
		protected boolean textureIsReadyToBlit(OwnTankHologramState state) {
			return lastRenderedScene != null
				&& Float.compare(lastRenderedScale, state.scale()) == 0
				&& Objects.equals(lastRenderedScene, state.scene());
		}

		@Override
		protected float getTranslateY(int height, int guiScale) {
			return height * 0.5f;
		}

		@Override
		protected void renderToTexture(
			OwnTankHologramState state,
			PoseStack poseStack,
			SubmitNodeCollector collector
		) {
			renderXRayScene(state.scene(), poseStack, collector);
			lastRenderedScene = state.scene();
			lastRenderedScale = state.scale();
		}

		@Override
		public void close() {
			lastRenderedScene = null;
			lastRenderedScale = Float.NaN;
			super.close();
		}

		@Override
		protected String getTextureLabel() {
			return "sector0_own_tank_hologram";
		}
	}

	public static final class XRayHitcamRenderer extends PictureInPictureRenderer<XRayHitcamState> {
		private SceneData lastRenderedScene;
		private float lastRenderedScale = Float.NaN;

		@Override
		public Class<XRayHitcamState> getRenderStateClass() {
			return XRayHitcamState.class;
		}

		@Override
		protected boolean textureIsReadyToBlit(XRayHitcamState state) {
			return lastRenderedScene != null
				&& Float.compare(lastRenderedScale, state.scale()) == 0
				&& Objects.equals(lastRenderedScene, state.scene());
		}

		@Override
		protected float getTranslateY(int height, int guiScale) {
			return height * 0.5f;
		}

		@Override
		protected void renderToTexture(
			XRayHitcamState state,
			PoseStack poseStack,
			SubmitNodeCollector collector
		) {
			renderXRayScene(state.scene(), poseStack, collector);
			lastRenderedScene = state.scene();
			lastRenderedScale = state.scale();
		}

		@Override
		public void close() {
			lastRenderedScene = null;
			lastRenderedScale = Float.NaN;
			super.close();
		}

		@Override
		protected String getTextureLabel() {
			return "sector0_xray_hitcam";
		}
	}

	private static void renderXRayScene(
		SceneData scene,
		PoseStack poseStack,
		SubmitNodeCollector collector
	) {
		if (scene == null || scene.masterAlpha() <= 0.01f) {
			return;
		}
		Sector0ClientMod.decalAtlas().ensureUploaded();
		Identifier whiteTex = Sector0ClientMod.decalAtlas().solidWhiteTextureId();

		VehicleAssets va = scene.assets();
		GeoModel geo = va.geo();
		VehicleSpec spec = va.spec();
		ModelBounds b = scene.bounds();
		float unitsPerMeter = Float.isFinite(spec.unitsPerMeter()) && spec.unitsPerMeter() > 0.0f
			? spec.unitsPerMeter()
			: 16.0f;

		// Build right-handed Y-up +Z-toward-camera view rotation inside MC's Y-down PiP ortho PoseStack.
		Quaternionf viewRot = new Quaternionf()
			.rotationX((float) Math.PI + scene.viewPitchRad())
			.rotateY(scene.viewYawRad());
		// Pure view-space rotation (without the PI X-flip) for studio lighting & Fresnel normal math (+Y up, +Z toward viewer).
		Matrix3f lightingNormalMat = new Matrix3f().rotation(
			new Quaternionf().rotationX(scene.viewPitchRad()).rotateY(scene.viewYawRad())
		);

		poseStack.pushPose();
		poseStack.rotate(viewRot);
		poseStack.translate(-b.centerX(), -b.centerY(), -b.centerZ());

		float masterAlpha = Math.clamp(scene.masterAlpha(), 0.0f, 1.0f);
		List<InternalBox> boxes = scene.internalBoxes();

		// Order 0: Opaque 3D studio-shaded internal modules & seated cubic Minecraft crewmen (writes depth!)
		if (!boxes.isEmpty()) {
			collector.order(0).submitCustomGeometry(poseStack, xraySolidType(whiteTex), (pose, vc) ->
				emitInternalBoxes(pose, vc, boxes, lightingNormalMat, masterAlpha)
			);
		}

		// Order 1: War Thunder inverted-hull orange/red 3D silhouette outline around damaged crew & modules!
		boolean hasAnyOutline = false;
		for (InternalBox box : boxes) {
			if (box.outlineArgb() != 0) {
				hasAnyOutline = true;
				break;
			}
		}
		if (hasAnyOutline) {
			collector.order(1).submitCustomGeometry(poseStack, xrayShellType(whiteTex), (pose, vc) ->
				emitSilhouetteOutlines(pose, vc, boxes, masterAlpha)
			);
		}

		// Order 2: Real .geo.json vehicle exterior + live track links rendered with War Thunder Fresnel translucency!
		List<TrackLinkPose> leftLinks = spec.tracksLeft() != null
			? TrackSplineSolver.solve(spec.tracksLeft(), scene.leftWheelOffsets(), scene.leftTrackDist())
			: List.of();
		List<TrackLinkPose> rightLinks = spec.tracksRight() != null
			? TrackSplineSolver.solve(spec.tracksRight(), scene.rightWheelOffsets(), scene.rightTrackDist())
			: List.of();
		collector.order(2).submitCustomGeometry(poseStack, xrayShellType(whiteTex), (pose, vc) -> {
			emitGeoXRayShell(
				pose, vc, geo, spec, scene.hullBones(), unitsPerMeter,
				lightingNormalMat, scene.leftTrackTier(), scene.rightTrackTier(),
				scene.boneDamageTiers(), scene.hitcamMode(), masterAlpha
			);
			emitTrackLinksXRay(
				pose, vc, va.leftLinkQuads(), leftLinks, unitsPerMeter,
				lightingNormalMat, scene.leftTrackTier(), scene.hitcamMode(), masterAlpha
			);
			emitTrackLinksXRay(
				pose, vc, va.rightLinkQuads(), rightLinks, unitsPerMeter,
				lightingNormalMat, scene.rightTrackTier(), scene.hitcamMode(), masterAlpha
			);
		});

		// Order 3: Animated 3D shell projectile, entry starburst flash, penetration rod & fiery 3D spall cone (Hit-Cam!)
		if (scene.ballistics() != null) {
			HitcamBallistics bal = scene.ballistics();
			collector.order(3).submitCustomGeometry(poseStack, xrayGlowType(whiteTex), (pose, vc) ->
				emitHitcamBallistics(pose, vc, bal, masterAlpha)
			);
		}

		poseStack.popPose();
	}

	private static void emitInternalBoxes(
		PoseStack.Pose pose,
		VertexConsumer vc,
		List<InternalBox> boxes,
		Matrix3f lightingRot,
		float masterAlpha
	) {
		Matrix4f basePose = pose.pose();
		Matrix4f boxMat = new Matrix4f();
		Matrix3f boxRotMat = new Matrix3f();
		Vector3f pos = new Vector3f();
		Vector3f viewNorm = new Vector3f();

		for (InternalBox b : boxes) {
			boxMat.set(basePose).translate(b.cx(), b.cy(), b.cz()).rotate(b.rot()).scale(b.sx(), b.sy(), b.sz());
			boxRotMat.set(lightingRot).rotate(b.rot());

			for (int f = 0; f < 6; f++) {
				float[] fn = FACE_NORMALS[f];
				boxRotMat.transform(viewNorm.set(fn[0], fn[1], fn[2])).normalize();
				int shaded = VehicleXRay3DMeshBuilder.computeStudioShade(b.baseArgb(), viewNorm);
				int color = applyAlpha(shaded, masterAlpha);
				float[][] corners = UNIT_FACE_CORNERS[f];
				for (int i = 0; i < 4; i++) {
					float[] c = corners[i];
					boxMat.transformPosition(pos.set(c[0], c[1], c[2]));
					vc.addVertex(
						pos.x, pos.y, pos.z, color,
						0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT,
						0.0f, 1.0f, 0.0f
					);
				}
			}
		}
	}

	/**
	 * Emits slightly inflated inverted-winding boxes around damaged modules &amp; seated Minecraft crewmen.
	 * Because backface culling drops the front faces and depth-testing against Order 0 hides occluded interior,
	 * only the crisp outer War Thunder silhouette rim survives!
	 */
	private static void emitSilhouetteOutlines(
		PoseStack.Pose pose,
		VertexConsumer vc,
		List<InternalBox> boxes,
		float masterAlpha
	) {
		Matrix4f basePose = pose.pose();
		Matrix4f boxMat = new Matrix4f();
		Vector3f pos = new Vector3f();

		for (InternalBox b : boxes) {
			if (b.outlineArgb() == 0) {
				continue;
			}
			float pad = b.isCrew() ? 0.036f : 0.028f;
			boxMat.set(basePose)
				.translate(b.cx(), b.cy(), b.cz())
				.rotate(b.rot())
				.scale(b.sx() + pad, b.sy() + pad, b.sz() + pad);
			int color = applyAlpha(b.outlineArgb(), 0.92f * masterAlpha);
			for (int f = 0; f < 6; f++) {
				float[][] corners = UNIT_FACE_CORNERS[f];
				// Reversed winding (3, 2, 1, 0) renders inner backfaces as a clean outer contour!
				for (int i = 3; i >= 0; i--) {
					float[] c = corners[i];
					boxMat.transformPosition(pos.set(c[0], c[1], c[2]));
					vc.addVertex(
						pos.x, pos.y, pos.z, color,
						0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT,
						0.0f, 1.0f, 0.0f
					);
				}
			}
		}
	}

	private static void emitGeoXRayShell(
		PoseStack.Pose pose,
		VertexConsumer vc,
		GeoModel geo,
		VehicleSpec spec,
		Map<String, Matrix4f> hullBones,
		float unitsPerMeter,
		Matrix3f lightingRot,
		DamageVisualTier leftTrackTier,
		DamageVisualTier rightTrackTier,
		Map<String, DamageVisualTier> boneDamageTiers,
		boolean hitcamMode,
		float masterAlpha
	) {
		Matrix4f basePose = pose.pose();
		Matrix4f worldMat = new Matrix4f();
		Matrix3f boneRot = new Matrix3f();
		Matrix3f viewNormalMat = new Matrix3f();
		Vector3f pos = new Vector3f();
		Vector3f viewNorm = new Vector3f();

		String leftTrackRoot = spec.tracksLeft() != null ? spec.tracksLeft().rootBone() : null;
		String rightTrackRoot = spec.tracksRight() != null ? spec.tracksRight().rootBone() : null;
		String wheeledRoot = spec.wheeled() != null ? spec.wheeled().rootBone() : null;
		String hideLeft = spec.tracksLeft() != null ? spec.tracksLeft().beltBoneToHide() : null;
		String hideRight = spec.tracksRight() != null ? spec.tracksRight().beltBoneToHide() : null;

		for (GeoBone bone : geo.bones()) {
			String name = bone.name();
			if (name.equals(hideLeft) || name.equals(hideRight)) {
				continue;
			}
			Matrix4f boneHullMat = hullBones.get(name);
			if (boneHullMat == null || bone.quads().isEmpty()) {
				continue;
			}

			boolean isLeftTrack = VehicleXRay3DMeshBuilder.isTrackBone(geo, name, leftTrackRoot);
			boolean isRightTrack = !isLeftTrack && VehicleXRay3DMeshBuilder.isTrackBone(geo, name, rightTrackRoot);
			boolean isWheelBone = !isLeftTrack && !isRightTrack
				&& VehicleXRay3DMeshBuilder.isTrackBone(geo, name, wheeledRoot);
			boolean isTurret = !isLeftTrack && !isRightTrack && !isWheelBone
				&& VehicleXRay3DMeshBuilder.isTurretSubtreeBone(geo, spec, name);
			String lowerName = name.toLowerCase(Locale.ROOT);
			boolean isBarrel = isTurret && (lowerName.contains("barrel") || lowerName.contains("rocket_p"));
			DamageVisualTier boneDmg = boneDamageTiers.getOrDefault(name, DamageVisualTier.INTACT);

			int baseRgb;
			float centerAlpha;
			float edgeAlpha;

			if (boneDmg != DamageVisualTier.INTACT) {
				baseRgb = trackDamageRgb(boneDmg);
				centerAlpha = 0.45f;
				edgeAlpha = 0.88f;
			} else if (isLeftTrack && leftTrackTier != DamageVisualTier.INTACT) {
				baseRgb = trackDamageRgb(leftTrackTier);
				centerAlpha = 0.45f;
				edgeAlpha = 0.88f;
			} else if (isRightTrack && rightTrackTier != DamageVisualTier.INTACT) {
				baseRgb = trackDamageRgb(rightTrackTier);
				centerAlpha = 0.45f;
				edgeAlpha = 0.88f;
			} else if (hitcamMode) {
				// War Thunder hit-cam: crisp dark smoked glass exterior so 3D modules, cubic crew & fiery spall pop!
				if (isBarrel) {
					baseRgb = 0xA8B6C4;
					centerAlpha = 0.22f;
					edgeAlpha = 0.52f;
				} else if (isTurret) {
					baseRgb = 0x7A8896;
					centerAlpha = 0.065f;
					edgeAlpha = 0.34f;
				} else if (isLeftTrack || isRightTrack || isWheelBone) {
					baseRgb = 0x5E6A76;
					centerAlpha = isWheelBone ? 0.075f : 0.09f;
					edgeAlpha = isWheelBone ? 0.28f : 0.32f;
				} else {
					baseRgb = 0x6C7884;
					centerAlpha = 0.055f;
					edgeAlpha = 0.30f;
				}
			} else {
				// War Thunder own-tank hologram: crisp smoked hull + distinctive cool steel-blue turret accent!
				if (isBarrel) {
					baseRgb = 0xC4DEFA;
					centerAlpha = 0.32f;
					edgeAlpha = 0.68f;
				} else if (isTurret) {
					baseRgb = 0x588CE4;
					centerAlpha = 0.11f;
					edgeAlpha = 0.44f;
				} else if (isLeftTrack || isRightTrack || isWheelBone) {
					baseRgb = 0x6E7C8A;
					centerAlpha = isWheelBone ? 0.09f : 0.12f;
					edgeAlpha = isWheelBone ? 0.34f : 0.38f;
				} else {
					baseRgb = 0x7C8C9E;
					centerAlpha = 0.075f;
					edgeAlpha = 0.34f;
				}
			}

			worldMat.set(basePose).mul(boneHullMat);
			boneRot.set(boneHullMat);
			viewNormalMat.set(lightingRot).mul(boneRot).scale(unitsPerMeter);

			for (BakedQuad q : bone.quads()) {
				viewNormalMat.transform(viewNorm.set(q.nx(), q.ny(), q.nz())).normalize();
				int color = VehicleXRay3DMeshBuilder.computeFresnelShellColor(
					baseRgb, centerAlpha, edgeAlpha, viewNorm, masterAlpha
				);
				if (((color >>> 24) & 0xFF) < 4) {
					continue;
				}
				emitGeoQuad(vc, worldMat, q, color, pos);
			}
		}
	}

	private static void emitTrackLinksXRay(
		PoseStack.Pose pose,
		VertexConsumer vc,
		List<BakedQuad> linkQuads,
		List<TrackLinkPose> links,
		float unitsPerMeter,
		Matrix3f lightingRot,
		DamageVisualTier tier,
		boolean hitcamMode,
		float masterAlpha
	) {
		if (linkQuads.isEmpty() || links.isEmpty()) {
			return;
		}
		float invU = 1.0f / unitsPerMeter;
		Matrix4f basePose = pose.pose();
		Matrix4f worldMat = new Matrix4f();
		Matrix3f viewNormalMat = new Matrix3f();
		Vector3f pos = new Vector3f();
		Vector3f viewNorm = new Vector3f();

		int baseRgb = tier != DamageVisualTier.INTACT
			? trackDamageRgb(tier)
			: (hitcamMode ? 0x5E6A76 : 0x6E7C8A);
		float centerAlpha = tier != DamageVisualTier.INTACT ? 0.50f : (hitcamMode ? 0.09f : 0.14f);
		float edgeAlpha = tier != DamageVisualTier.INTACT ? 0.90f : (hitcamMode ? 0.32f : 0.40f);

		// Render every 2nd track link in X-Ray mode (keeps smooth continuous belt silhouette at half the vertices).
		for (int i = 0; i < links.size(); i += 2) {
			TrackLinkPose lp = links.get(i);
			worldMat.set(basePose).scale(-invU, invU, invU).translate(lp.x(), lp.y(), lp.z()).rotateX(lp.pitchRad());
			viewNormalMat.set(lightingRot).scale(-1.0f, 1.0f, 1.0f).rotateX(lp.pitchRad());
			for (BakedQuad q : linkQuads) {
				viewNormalMat.transform(viewNorm.set(q.nx(), q.ny(), q.nz())).normalize();
				int color = VehicleXRay3DMeshBuilder.computeFresnelShellColor(
					baseRgb, centerAlpha, edgeAlpha, viewNorm, masterAlpha
				);
				emitGeoQuad(vc, worldMat, q, color, pos);
			}
		}
	}

	private static void emitGeoQuad(
		VertexConsumer vc,
		Matrix4f worldMat,
		BakedQuad q,
		int color,
		Vector3f pos
	) {
		worldMat.transformPosition(pos.set(q.v0().x(), q.v0().y(), q.v0().z()));
		vc.addVertex(pos.x, pos.y, pos.z, color, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
		worldMat.transformPosition(pos.set(q.v1().x(), q.v1().y(), q.v1().z()));
		vc.addVertex(pos.x, pos.y, pos.z, color, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
		worldMat.transformPosition(pos.set(q.v2().x(), q.v2().y(), q.v2().z()));
		vc.addVertex(pos.x, pos.y, pos.z, color, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
		worldMat.transformPosition(pos.set(q.v3().x(), q.v3().y(), q.v3().z()));
		vc.addVertex(pos.x, pos.y, pos.z, color, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
	}

	private static void emitHitcamBallistics(
		PoseStack.Pose pose,
		VertexConsumer vc,
		HitcamBallistics bal,
		float masterAlpha
	) {
		Matrix4f mat = pose.pose();
		float[] inc = bal.incomingStartHull();
		float[] ent = bal.entryHull();

		// 1. Animated incoming glowing shell streak (0.0 -> 0.22 s)
		float inProg = Math.clamp(bal.shellProgress() / 0.65f, 0.0f, 1.0f);
		float tipX = inc[0] + (ent[0] - inc[0]) * inProg;
		float tipY = inc[1] + (ent[1] - inc[1]) * inProg;
		float tipZ = inc[2] + (ent[2] - inc[2]) * inProg;
		emitRibbon3D(mat, vc, inc[0], inc[1], inc[2], tipX, tipY, tipZ, 0.055f,
			applyAlpha(0x88FFE4A0, masterAlpha), applyAlpha(0xFFFFF8D8, masterAlpha));
		emitRibbon3D(mat, vc, inc[0], inc[1], inc[2], tipX, tipY, tipZ, 0.025f,
			applyAlpha(0xFFFFFFFF, masterAlpha), applyAlpha(0xFFFFFFFF, masterAlpha));

		// 2. Internal penetration core path (cyan-white glowing lance!)
		List<float[]> path = bal.pathHull();
		if (bal.shellProgress() > 0.60f && path.size() >= 2) {
			float penT = Math.clamp((bal.shellProgress() - 0.60f) / 0.40f, 0.0f, 1.0f);
			int segs = path.size() - 1;
			float scaled = penT * segs;
			for (int i = 0; i < segs; i++) {
				float segT = Math.clamp(scaled - i, 0.0f, 1.0f);
				if (segT <= 1e-3f) {
					break;
				}
				float[] a = path.get(i);
				float[] b = path.get(i + 1);
				float ex = a[0] + (b[0] - a[0]) * segT;
				float ey = a[1] + (b[1] - a[1]) * segT;
				float ez = a[2] + (b[2] - a[2]) * segT;
				emitRibbon3D(mat, vc, a[0], a[1], a[2], ex, ey, ez, 0.062f,
					applyAlpha(0xCCFF8824, masterAlpha), applyAlpha(0x88FF4414, masterAlpha));
				emitRibbon3D(mat, vc, a[0], a[1], a[2], ex, ey, ez, 0.028f,
					applyAlpha(0xFFFFF4C0, masterAlpha), applyAlpha(0xFF56F0FF, masterAlpha));
			}
		}

		// 3. Expanding volumetric 3D War Thunder fiery orange-yellow spall cone!
		if (bal.spallProgress() > 0.01f && !bal.spallRaysHull().isEmpty()) {
			float sp = bal.spallProgress();
			for (SpallRay ray : bal.spallRaysHull()) {
				float[] o = ray.origin();
				float[] d = ray.end();
				float ex = o[0] + (d[0] - o[0]) * sp;
				float ey = o[1] + (d[1] - o[1]) * sp;
				float ez = o[2] + (d[2] - o[2]) * sp;
				// Bright hot orange-yellow inner streak + red-amber outer halo
				emitRibbon3D(mat, vc, o[0], o[1], o[2], ex, ey, ez, 0.044f,
					applyAlpha(0xEEFFCC48, masterAlpha), applyAlpha(0x55FF340C, masterAlpha));
				emitRibbon3D(mat, vc, o[0], o[1], o[2], ex, ey, ez, 0.018f,
					applyAlpha(0xFFFFF8D0, masterAlpha), applyAlpha(0xCCFF8A22, masterAlpha));
			}
		}

		// 4. APHE internal explosive burst sphere (360-deg fiery core expanding inside fighting compartment!)
		float[] aphe = bal.apheBurstHull();
		if (aphe != null && aphe.length == 3 && bal.spallProgress() > 0.01f) {
			float burstR = 0.18f + 0.42f * bal.spallProgress();
			float burstAlpha = Math.clamp(1.15f - 0.55f * bal.spallProgress(), 0.25f, 1.0f) * masterAlpha;
			emitStarburst3D(mat, vc, aphe[0], aphe[1], aphe[2], burstR * 1.35f,
				applyAlpha(0xFFFFF8C0, burstAlpha), applyAlpha(0x00FF3808, burstAlpha));
			emitStarburst3D(mat, vc, aphe[0], aphe[1], aphe[2], burstR * 0.72f,
				applyAlpha(0xFFFFFFFF, burstAlpha), applyAlpha(0x88FF9620, burstAlpha));
		}

		// 5. Armor entry golden-red starburst impact flash!
		float flashR = 0.16f + 0.36f * bal.entryFlashAlpha();
		float flashAlpha = Math.max(inProg >= 0.92f ? 0.65f : 0.0f, bal.entryFlashAlpha()) * masterAlpha;
		if (flashAlpha > 0.02f) {
			emitStarburst3D(mat, vc, ent[0], ent[1], ent[2], flashR,
				applyAlpha(0xFFFFF6B8, flashAlpha), applyAlpha(0x00FF4410, flashAlpha));
		}
	}

	private static void emitRibbon3D(
		Matrix4f mat,
		VertexConsumer vc,
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		float halfWidth,
		int c0,
		int c1
	) {
		float dx = x1 - x0, dy = y1 - y0, dz = z1 - z0;
		float lenSq = dx * dx + dy * dy + dz * dz;
		if (lenSq < 1e-6f) {
			return;
		}
		float invLen = 1.0f / (float) Math.sqrt(lenSq);
		Vector3f dir = new Vector3f(dx * invLen, dy * invLen, dz * invLen);
		Vector3f ref = Math.abs(dir.y) > 0.9f ? new Vector3f(1.0f, 0.0f, 0.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f u = dir.cross(ref, new Vector3f()).normalize().mul(halfWidth);
		Vector3f v = dir.cross(u, new Vector3f()).normalize().mul(halfWidth);

		// Crossed 2-plane 3D ribbon visible from any camera angle!
		emitQuadGlow(mat, vc,
			x0 - u.x, y0 - u.y, z0 - u.z, c0,
			x0 + u.x, y0 + u.y, z0 + u.z, c0,
			x1 + u.x * 0.45f, y1 + u.y * 0.45f, z1 + u.z * 0.45f, c1,
			x1 - u.x * 0.45f, y1 - u.y * 0.45f, z1 - u.z * 0.45f, c1
		);
		emitQuadGlow(mat, vc,
			x0 - v.x, y0 - v.y, z0 - v.z, c0,
			x0 + v.x, y0 + v.y, z0 + v.z, c0,
			x1 + v.x * 0.45f, y1 + v.y * 0.45f, z1 + v.z * 0.45f, c1,
			x1 - v.x * 0.45f, y1 - v.y * 0.45f, z1 - v.z * 0.45f, c1
		);
	}

	private static void emitStarburst3D(
		Matrix4f mat,
		VertexConsumer vc,
		float cx, float cy, float cz,
		float r,
		int coreCol,
		int edgeCol
	) {
		float[][] axes = {{r, 0, 0}, {0, r, 0}, {0, 0, r}};
		float t = r * 0.28f;
		for (int i = 0; i < 3; i++) {
			float[] a = axes[i];
			float[] b = axes[(i + 1) % 3];
			float bx = b[0] * (t / r), by = b[1] * (t / r), bz = b[2] * (t / r);
			emitQuadGlow(mat, vc,
				cx - a[0], cy - a[1], cz - a[2], edgeCol,
				cx - bx, cy - by, cz - bz, coreCol,
				cx + a[0], cy + a[1], cz + a[2], edgeCol,
				cx + bx, cy + by, cz + bz, coreCol
			);
		}
	}

	private static void emitQuadGlow(
		Matrix4f mat,
		VertexConsumer vc,
		float x0, float y0, float z0, int c0,
		float x1, float y1, float z1, int c1,
		float x2, float y2, float z2, int c2,
		float x3, float y3, float z3, int c3
	) {
		Vector3f p = new Vector3f();
		mat.transformPosition(p.set(x0, y0, z0));
		vc.addVertex(p.x, p.y, p.z, c0, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
		mat.transformPosition(p.set(x1, y1, z1));
		vc.addVertex(p.x, p.y, p.z, c1, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
		mat.transformPosition(p.set(x2, y2, z2));
		vc.addVertex(p.x, p.y, p.z, c2, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
		mat.transformPosition(p.set(x3, y3, z3));
		vc.addVertex(p.x, p.y, p.z, c3, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
	}

	private static int trackDamageRgb(DamageVisualTier tier) {
		return switch (tier) {
			case INTACT -> 0x84909C;
			case LIGHT -> 0xF2D03A;
			case HEAVY -> 0xF48020;
			case DESTROYED -> 0xE6282E;
		};
	}

	private static int applyAlpha(int argb, float mult) {
		int a = Math.clamp(Math.round(((argb >>> 24) & 0xFF) * Math.clamp(mult, 0.0f, 1.0f)), 0, 255);
		return (a << 24) | (argb & 0x00FFFFFF);
	}

	static RenderPipeline xraySolidPipeline() {
		RenderPipeline cached = solidPipeline;
		if (cached != null) {
			return cached;
		}
		RenderPipeline created = RenderPipelines.entity(new RenderPipelines.EntityParameters(XRAY_SOLID_VARIANT, null));
		solidPipeline = created;
		return created;
	}

	static RenderPipeline xrayShellPipeline() {
		RenderPipeline cached = shellPipeline;
		if (cached != null) {
			return cached;
		}
		RenderPipeline created = RenderPipelines.entity(new RenderPipelines.EntityParameters(XRAY_SHELL_VARIANT, null));
		shellPipeline = created;
		return created;
	}

	static RenderPipeline xrayGlowPipeline() {
		RenderPipeline cached = glowPipeline;
		if (cached != null) {
			return cached;
		}
		RenderPipeline created = RenderPipelines.entity(new RenderPipelines.EntityParameters(XRAY_GLOW_VARIANT, null));
		glowPipeline = created;
		return created;
	}

	private static RenderType xraySolidType(Identifier textureId) {
		return SOLID_TYPES.computeIfAbsent(
			Objects.requireNonNull(textureId, "textureId"),
			id -> RenderType.create(
				"sector0_xray_solid_studio",
				RenderSetup.builder(stage -> xraySolidPipeline())
					.withTexture("Sampler0", id)
					.useLightmap()
					.useOverlay()
					.createRenderSetup()
			)
		);
	}

	private static RenderType xrayShellType(Identifier textureId) {
		return SHELL_TYPES.computeIfAbsent(
			Objects.requireNonNull(textureId, "textureId"),
			id -> RenderType.create(
				"sector0_xray_shell_fresnel",
				RenderSetup.builder(stage -> xrayShellPipeline())
					.withTexture("Sampler0", id)
					.useLightmap()
					.useOverlay()
					.sortOnUpload()
					.createRenderSetup()
			)
		);
	}

	private static RenderType xrayGlowType(Identifier textureId) {
		return GLOW_TYPES.computeIfAbsent(
			Objects.requireNonNull(textureId, "textureId"),
			id -> RenderType.create(
				"sector0_xray_ballistics_glow",
				RenderSetup.builder(stage -> xrayGlowPipeline())
					.withTexture("Sampler0", id)
					.useLightmap()
					.useOverlay()
					.createRenderSetup()
			)
		);
	}
}
