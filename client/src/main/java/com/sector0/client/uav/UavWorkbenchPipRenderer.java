package com.sector0.client.uav;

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
import com.sector0.client.model.OrdnanceAssetRegistry;
import com.sector0.client.model.OrdnanceAssetRegistry.OrdnanceAssets;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit;
import com.sector0.client.uav.UavAssetRegistry.UavAssets;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import net.minecraft.client.Minecraft;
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
 * Hardware-accelerated RenderPearl 3D Picture-in-Picture renderer for {@link UavWorkbenchScreen}.
 * Renders the 360-deg rotatable/flippable drone ({@code fpv_quad_10}, {@code mavic_3t}, {@code rq20_puma}),
 * mounted modules with snap-seat animation, accessibility-gated slot rings, right-side tray 3D previews,
 * and the actively pulled {@code LMB} module swinging on a 2-axis damped pendulum in a single PiP pass.
 */
public final class UavWorkbenchPipRenderer extends PictureInPictureRenderer<UavWorkbenchPipRenderer.UavWorkbenchPipState> {
	public static final int HOVER_RIM_ARGB = 0xFFFFCA58;
	public static final int SNAP_RIM_ARGB = 0xFF56F08A;
	public static final int IDLE_SLOT_ARGB = 0x557FA896;

	private static final Vector3f KEY_LIGHT = new Vector3f(-0.42f, 0.68f, 0.60f).normalize();
	private static final Vector3f FILL_LIGHT = new Vector3f(0.64f, 0.22f, 0.73f).normalize();
	private static final float TARGET_DRONE_FRAC = 0.50f;
	private static final float DROP_ATTACHED_SCALE = 0.30f;
	private static final float HOVER_RIM_INFLATE_GEO = 0.055f;
	private static final float SNAP_SLIDE_GAP_M = 0.14f;
	private static final float MAVIC_BATTERY_SNAP_SLIDE_GEO_Z = 2.4f;
	private static final float REAR_SLOT_ACCESS_MAX_VIEW_Z = 0.0872f;

	public enum SlotId {
		BATTERY("battery", true),
		PAYLOAD_MOUNT("payload_mount", false),
		SPOOL_MOUNT("spool_mount", false),
		DROP_MOUNT("drop_mount", false);

		private final String boneName;
		private final boolean topSide;

		SlotId(String boneName, boolean topSide) {
			this.boneName = boneName;
			this.topSide = topSide;
		}

		public String boneName() {
			return boneName;
		}

		public boolean topSide() {
			return topSide;
		}
	}

	public record TrayCardRender(
		String itemId,
		float centerX,
		float centerY,
		float sizePx,
		float yawDeg,
		float pitchDeg,
		boolean hovered,
		boolean enabled
	) {
	}

	public record DraggedModulePose(
		String itemId,
		float screenX,
		float screenY,
		float scale,
		float pendulumRollDeg,
		float pendulumPitchDeg,
		float snapBlend01,
		SlotId targetSlot
	) {
	}

	public record UavPose(
		String droneId,
		float yawDeg,
		float pitchDeg,
		float rollDeg,
		float zoom,
		float offsetXNorm,
		float offsetYNorm,
		float modelScale,
		float recoilOffsetYNorm,
		boolean batteryInstalled,
		String payloadId,
		int payloadCount,
		boolean fiberSpool,
		SlotId hoveredSlot,
		SlotId snapPreviewSlot,
		float snapSeatProgress01,
		SlotId snapAnimatingSlot,
		DraggedModulePose dragged
	) {
	}

	public record UavWorkbenchPipState(
		UavPose dronePose,
		List<TrayCardRender> trayItems,
		int x0,
		int y0,
		int x1,
		int y1,
		float scale,
		ScreenRectangle scissorArea,
		ScreenRectangle bounds
	) implements PictureInPictureRenderState {
		public UavWorkbenchPipState {
			trayItems = trayItems == null ? List.of() : List.copyOf(trayItems);
		}

		public UavWorkbenchPipState(
			UavPose dronePose,
			List<TrayCardRender> trayItems,
			int x0,
			int y0,
			int x1,
			int y1,
			float scale,
			ScreenRectangle scissorArea
		) {
			this(
				dronePose, trayItems, x0, y0, x1, y1, scale, scissorArea,
				PictureInPictureRenderState.getBounds(x0, y0, x1, y1, scissorArea)
			);
		}
	}

	public record ProjectedSlotHit(
		SlotId slot,
		float centerX,
		float centerY,
		float depthZ,
		float radiusPx,
		boolean accessible,
		boolean occupied
	) {
		public boolean contains(double mx, double my, float extraPadPx) {
			double r = radiusPx + extraPadPx;
			double dx = mx - centerX;
			double dy = my - centerY;
			return dx * dx + dy * dy <= r * r;
		}
	}

	private record ModelMetrics(
		float centerX,
		float centerY,
		float centerZ,
		float aabbMinX,
		float aabbMaxX,
		float aabbMinY,
		float aabbMaxY,
		float aabbMinZ,
		float aabbMaxZ,
		float boundDiameterM
	) {
		float boundRadiusM() {
			return boundDiameterM * 0.5f;
		}
	}

	private record BatteryPartModel(
		Identifier textureId,
		List<BakedQuad> centeredQuadsGeo,
		float unitsPerMeter,
		float maxSpanM
	) {
	}

	private static final EntityRenderPipelineVariant WORKBENCH_SOLID_VARIANT = new EntityRenderPipelineVariant(
		"sector0_uav_workbench_solid",
		new ColorTargetState(BlendFunction.TRANSLUCENT),
		new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, true),
		EntityRenderPipelineVariant.Lighting.NONE,
		false, true, false, true, false, true, false, false, false
	);
	private static final EntityRenderPipelineVariant WORKBENCH_RIM_VARIANT = new EntityRenderPipelineVariant(
		"sector0_uav_workbench_rim",
		new ColorTargetState(BlendFunction.TRANSLUCENT),
		new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, false),
		EntityRenderPipelineVariant.Lighting.NONE,
		false, true, false, true, false, true, false, false, false
	);

	private static volatile RenderPipeline solidPipeline;
	private static volatile RenderPipeline rimPipeline;
	private static final ConcurrentHashMap<Identifier, RenderType> SOLID_TYPES = new ConcurrentHashMap<>();
	private static final ConcurrentHashMap<Identifier, RenderType> RIM_TYPES = new ConcurrentHashMap<>();
	private static final ConcurrentHashMap<String, ModelMetrics> UAV_METRICS_CACHE = new ConcurrentHashMap<>();
	private static final ConcurrentHashMap<String, float[]> ORDNANCE_BOUNDS_M = new ConcurrentHashMap<>();
	private static volatile BatteryPartModel cachedFpvBatteryModel;

	@Override
	public Class<UavWorkbenchPipState> getRenderStateClass() {
		return UavWorkbenchPipState.class;
	}

	@Override
	protected float getTranslateY(int height, int guiScale) {
		return height * 0.5f;
	}

	@Override
	protected String getTextureLabel() {
		return "sector0_uav_workbench_pip";
	}

	@Override
	protected void renderToTexture(
		UavWorkbenchPipState state,
		PoseStack poseStack,
		SubmitNodeCollector collector
	) {
		if (state == null || state.dronePose() == null) {
			return;
		}
		UavPose pose = state.dronePose();
		UavAssets uavAssets = Sector0ClientMod.uavAssetRegistry().tryGet(pose.droneId()).orElse(null);
		if (uavAssets == null) {
			return;
		}

		GeoModel uavGeo = uavAssets.geo();
		float uPerM = uavAssets.unitsPerMeter();
		ModelMetrics metrics = computeModelMetrics(pose.droneId(), uavGeo, uPerM);
		Map<String, EquipmentWorldRenderer.BoneMotion> boneMotions = Map.of();
		if (UavAssetRegistry.ID_MAVIC_3T.equals(pose.droneId())
			&& pose.batteryInstalled()
			&& pose.snapAnimatingSlot() == SlotId.BATTERY) {
			float eased = Pseudo3DUiToolkit.easeOutCubic(clamp01(pose.snapSeatProgress01()));
			float slideGeoZ = (1.0f - eased) * MAVIC_BATTERY_SNAP_SLIDE_GEO_Z;
			if (slideGeoZ > 1e-4f) {
				boneMotions = Map.of(
					"battery",
					new EquipmentWorldRenderer.BoneMotion(0.0f, 0.0f, slideGeoZ, 0.0f, 0.0f, 0.0f)
				);
			}
		}
		Map<String, Matrix4f> droneBones = EquipmentWorldRenderer.resolveEquipmentBones(uavGeo, uPerM, boneMotions);
		Set<String> hiddenBones = computeHiddenBones(pose.droneId(), uavGeo, pose.batteryInstalled(), pose.fiberSpool());

		int viewportW = Math.max(1, state.x1() - state.x0());
		int viewportH = Math.max(1, state.y1() - state.y0());
		float basePipScale = Math.max(1e-3f, state.scale());
		float mScale = clampFinite(pose.modelScale(), 0.05f, 4.0f, 1.0f);
		float zoom = clampFinite(pose.zoom(), 0.5f, 2.0f, 1.0f);
		float totalScale = mScale * zoom;
		float dxUnits = (pose.offsetXNorm() * viewportW) / basePipScale;
		float dyUnits = ((pose.offsetYNorm() + pose.recoilOffsetYNorm()) * viewportH) / basePipScale;

		Quaternionf viewRot = buildViewRotation(pose.yawDeg(), pose.pitchDeg(), pose.rollDeg());
		Matrix3f lightingNormalMat = buildLightingNormalMat(pose.yawDeg(), pose.pitchDeg(), pose.rollDeg());

		Sector0ClientMod.decalAtlas().ensureUploaded();
		Identifier whiteTex = Sector0ClientMod.decalAtlas().solidWhiteTextureId();
		OrdnanceAssetRegistry ordReg = OrdnanceAssetRegistry.shared();

		// 1. Center-left rotatable 3D drone, installed modules & slot highlight rings.
		poseStack.pushPose();
		poseStack.translate(dxUnits, dyUnits, 0.0f);
		poseStack.scale(totalScale, totalScale, totalScale);
		poseStack.rotate(viewRot);
		poseStack.translate(-metrics.centerX(), -metrics.centerY(), -metrics.centerZ());

		collector.order(0).submitCustomGeometry(poseStack, workbenchSolidType(uavAssets.textureId()), (p, vc) ->
			emitGeoBody(p, vc, uavGeo, droneBones, hiddenBones, uPerM, lightingNormalMat, 0xFFFFFFFF, null)
		);

		// Render external battery ONLY on drones lacking a dedicated "battery" bone (rq20_puma; never mavic_3t or fpv_quad_10).
		if (pose.batteryInstalled()
			&& !UavAssetRegistry.ID_FPV_QUAD_10.equals(pose.droneId())
			&& !UavAssetRegistry.ID_MAVIC_3T.equals(pose.droneId())
			&& uavGeo.findBone("battery").isEmpty()) {
			renderVirtualBayBattery(poseStack, collector, lightingNormalMat, whiteTex, pose.droneId(), uavGeo, droneBones, pose);
		}

		// Render attached payload / drop munitions.
		if (pose.payloadId() != null && !pose.payloadId().isEmpty()) {
			OrdnanceAssets payOrd = ordReg.tryGet(pose.payloadId()).orElse(null);
			if (payOrd != null) {
				float slideOffsetM = computeSnapSlideGapM(pose, SlotId.PAYLOAD_MOUNT, SlotId.DROP_MOUNT);
				renderAttachedOrdnance(
					poseStack, collector, lightingNormalMat, uavAssets, payOrd,
					pose.payloadCount(), slideOffsetM
				);
			}
		}

		// Render attached rear fiber spool module on fpv_quad_10.
		if (pose.fiberSpool() && UavAssetRegistry.ID_FPV_QUAD_10.equals(pose.droneId())) {
			OrdnanceAssets spoolOrd = ordReg.tryGet(OrdnanceAssetRegistry.ID_FIBER_SPOOL_MODULE).orElse(null);
			if (spoolOrd != null) {
				float slideOffsetM = computeSnapSlideGapM(pose, SlotId.SPOOL_MOUNT, null);
				Matrix4f spoolMountMat = UavWorldRenderer.computeMountMatrixMeters(uavGeo, uPerM, "spool_mount", 0.0f);
				poseStack.pushPose();
				applyRigidTransform(poseStack, spoolMountMat);
				if (slideOffsetM > 0.0f) {
					poseStack.translate(0.0f, -slideOffsetM, 0.0f);
				}
				submitShadedOrdnance(poseStack, collector, lightingNormalMat, spoolOrd, 0xFFFFFFFF);
				poseStack.popPose();
			}
		}

		// Order 1: Glowing military rim highlights on accessible slots / hovered battery bone.
		renderSlotHighlights(poseStack, collector, whiteTex, uavGeo, droneBones, pose);

		poseStack.popPose();

		// 2. Active RMB dragged 3D module swinging on 2-axis pendulum (+ magnetic alignment blend).
		DraggedModulePose dragged = pose.dragged();
		if (dragged != null && dragged.itemId() != null) {
			float foregroundZ = safeForegroundZ(metrics.boundRadiusM() * totalScale + 0.35f, basePipScale);
			float cxScreen = viewportW * 0.5f;
			float cyScreen = viewportH * 0.5f;
			float freeX = (dragged.screenX() - cxScreen) / basePipScale;
			float freeY = (dragged.screenY() - cyScreen) / basePipScale;

			float renderX = freeX;
			float renderY = freeY;
			float renderZ = foregroundZ;
			Quaternionf dragRot = new Quaternionf()
				.rotationX((float) Math.PI + (float) Math.toRadians(18.0 + dragged.pendulumPitchDeg()))
				.rotateY((float) Math.PI + (float) Math.toRadians(-24.0))
				.rotateZ((float) Math.toRadians(dragged.pendulumRollDeg()));

			if (dragged.targetSlot() != null && dragged.snapBlend01() > 1e-3f) {
				SlotAnchor anchor = resolveSlotAnchor(pose.droneId(), uavGeo, droneBones, uPerM, dragged.targetSlot());
				if (anchor != null) {
					Matrix4f sceneMat = buildSceneMatrix(pose, metrics, basePipScale, viewportW, viewportH);
					Vector3f slotView = new Vector3f(anchor.posM()).mulPosition(sceneMat);
					Vector3f slotNormal = new Vector3f(anchor.normal()).mulDirection(sceneMat).normalize();
					float gap = SNAP_SLIDE_GAP_M * 0.65f * totalScale;
					float b = clamp01(dragged.snapBlend01());
					renderX = freeX + (slotView.x + slotNormal.x * gap - freeX) * b;
					renderY = freeY + (slotView.y + slotNormal.y * gap - freeY) * b;
					renderZ = foregroundZ + (slotView.z + slotNormal.z * gap - foregroundZ) * b;

					Quaternionf alignedRot = new Quaternionf(viewRot)
						.rotateZ((float) Math.toRadians(dragged.pendulumRollDeg() * (1.0f - b)))
						.rotateX((float) Math.toRadians(dragged.pendulumPitchDeg() * (1.0f - b)));
					dragRot.slerp(alignedRot, b);
				}
			}

			float dragScale = clampFinite(dragged.scale(), 0.1f, 2.0f, 1.0f) * totalScale;
			poseStack.pushPose();
			poseStack.translate(renderX, renderY, renderZ);
			poseStack.scale(dragScale, dragScale, dragScale);
			poseStack.rotate(dragRot);
					Matrix3f dragLightMat = new Matrix3f()
						.rotationX((float) (-Math.PI))
						.mul(new Matrix3f().rotation(dragRot));
					renderStandaloneModule(poseStack, collector, dragLightMat, whiteTex, dragged.itemId(), 0xFFFFF4DC);
			poseStack.popPose();
		}

		// 3. Miniature 3D tray item icons in right-hand olive-slate glass drawer (same studio light pass).
		if (!state.trayItems().isEmpty()) {
			float cxScreen = viewportW * 0.5f;
			float cyScreen = viewportH * 0.5f;
			float trayZ = safeForegroundZ(metrics.boundRadiusM() * totalScale + 0.55f, basePipScale);
			for (TrayCardRender card : state.trayItems()) {
				float cardX = (card.centerX() - cxScreen) / basePipScale;
				float cardY = (card.centerY() - cyScreen) / basePipScale;
				float spanM = moduleMaxSpanM(card.itemId());
				float hoverMul = card.hovered() ? 1.12f : 1.0f;
				float cardScale = ((Math.max(12.0f, card.sizePx()) * 0.78f * hoverMul) / basePipScale) / Math.max(0.08f, spanM);
				Quaternionf cardRot = buildViewRotation(card.yawDeg(), card.pitchDeg(), 0.0f);
				Matrix3f cardLight = buildLightingNormalMat(card.yawDeg(), card.pitchDeg(), 0.0f);
				int tint = card.enabled() ? (card.hovered() ? 0xFFFFF6DE : 0xFFFFFFFF) : 0xFF707874;

				poseStack.pushPose();
				poseStack.translate(cardX, cardY, trayZ);
				poseStack.scale(cardScale, cardScale, cardScale);
				poseStack.rotate(cardRot);
				renderCenteredModule(poseStack, collector, cardLight, whiteTex, card.itemId(), tint);
				poseStack.popPose();
			}
		}
	}

	// ---- Public Pure-Java Math, Compatibility & Projection Helpers ----

	public static List<SlotId> compatibleSlotsForDrone(String droneId) {
		if (UavAssetRegistry.ID_FPV_QUAD_10.equals(droneId)) {
			return List.of(SlotId.BATTERY, SlotId.PAYLOAD_MOUNT, SlotId.SPOOL_MOUNT);
		}
		if (UavAssetRegistry.ID_MAVIC_3T.equals(droneId)) {
			return List.of(SlotId.BATTERY, SlotId.DROP_MOUNT);
		}
		if (UavAssetRegistry.ID_RQ20_PUMA.equals(droneId)) {
			return List.of(SlotId.BATTERY);
		}
		return List.of();
	}

	public static boolean isItemCompatibleWithSlot(String droneId, String itemId, SlotId slot) {
		if (droneId == null || itemId == null || slot == null) {
			return false;
		}
		if (EquipmentAssetRegistry.ID_UAV_BATTERY.equals(itemId)) {
			return slot == SlotId.BATTERY && compatibleSlotsForDrone(droneId).contains(SlotId.BATTERY);
		}
		if (UavAssetRegistry.ID_FPV_QUAD_10.equals(droneId)) {
			if (slot == SlotId.PAYLOAD_MOUNT) {
				return OrdnanceAssetRegistry.ID_PG7VL_WARHEAD.equals(itemId)
					|| OrdnanceAssetRegistry.ID_OG7V_WARHEAD.equals(itemId);
			}
			if (slot == SlotId.SPOOL_MOUNT) {
				return OrdnanceAssetRegistry.ID_FIBER_SPOOL_MODULE.equals(itemId);
			}
		}
		if (UavAssetRegistry.ID_MAVIC_3T.equals(droneId) && slot == SlotId.DROP_MOUNT) {
			return OrdnanceAssetRegistry.ID_VOG_17_DROP.equals(itemId)
				|| OrdnanceAssetRegistry.ID_HEDP_DROP_MUN.equals(itemId)
				|| OrdnanceAssetRegistry.ID_M67_FRAG_GRENADE.equals(itemId)
				|| OrdnanceAssetRegistry.ID_F1_FRAG_GRENADE.equals(itemId);
		}
		return false;
	}

	/**
	 * Checks slot accessibility accounting for rear-facing slots ({@code mavic_3t} tail battery bay
	 * with outward normal {@code (0, 0, +1)}) as well as top/underside pitch-gated slots.
	 */
	public static boolean isSlotAccessible(String droneId, SlotId slot, float yawDeg, float pitchDeg) {
		if (slot == null) {
			return false;
		}
		if (UavAssetRegistry.ID_MAVIC_3T.equals(droneId) && slot == SlotId.BATTERY) {
			Vector3f viewNormal = buildViewRotation(yawDeg, pitchDeg, 0.0f)
				.transform(new Vector3f(0.0f, 0.0f, 1.0f));
			return viewNormal.z < REAR_SLOT_ACCESS_MAX_VIEW_Z;
		}
		return isSlotAccessibleForPitch(slot, pitchDeg);
	}

	/**
	 * Top {@code battery} slot opens when upright ({@code |pitch| < 95 deg});
	 * underside {@code payload_mount}/{@code spool_mount}/{@code drop_mount} unlock when flipped ({@code |pitch| > 85 deg}).
	 */
	public static boolean isSlotAccessibleForPitch(SlotId slot, float pitchDeg) {
		if (slot == null) {
			return false;
		}
		float absPitch = Math.abs(wrapDeg180(pitchDeg));
		return slot.topSide() ? (absPitch < 95.0f) : (absPitch > 85.0f);
	}

	public static float wrapDeg180(float deg) {
		if (!Float.isFinite(deg)) {
			return 0.0f;
		}
		double w = ((deg % 360.0) + 540.0) % 360.0 - 180.0;
		return w <= -180.0 ? 180.0f : (float) w;
	}

	public static Set<String> computeHiddenBones(
		String droneId,
		GeoModel geo,
		boolean batteryInstalled,
		boolean fiberSpool
	) {
		if (droneId == null || geo == null) {
			return Set.of();
		}
		int flags = fiberSpool ? Sector0Flags.UAV_FLAG_FIBER_OPTIC : 0;
		Set<String> base = UavWorldRenderer.computeHiddenBones(droneId, geo, flags);
		if (!batteryInstalled
			&& (UavAssetRegistry.ID_FPV_QUAD_10.equals(droneId) || UavAssetRegistry.ID_MAVIC_3T.equals(droneId))) {
			Set<String> out = new HashSet<>(base);
			out.add("battery");
			return Set.copyOf(out);
		}
		return base;
	}

	public static float computePipScale(GeoModel geo, int viewportH) {
		return computePipScale(geo, Math.round(Math.max(1, viewportH) * 1.4f), viewportH);
	}

	public static float computePipScale(GeoModel geo, int viewportW, int viewportH) {
		ModelMetrics m = computeModelMetrics(geo, UavAssetRegistry.UAV_UNITS_PER_METER);
		float avail = Math.min(Math.max(1, viewportW) * TARGET_DRONE_FRAC, Math.max(1, viewportH) * 0.62f);
		return avail / Math.max(0.25f, m.boundDiameterM());
	}

	public static List<ProjectedSlotHit> projectSlotHits(
		GeoModel geo,
		UavPose pose,
		int viewportX0,
		int viewportY0,
		int viewportW,
		int viewportH
	) {
		if (geo == null || pose == null) {
			return List.of();
		}
		List<SlotId> slots = compatibleSlotsForDrone(pose.droneId());
		if (slots.isEmpty()) {
			return List.of();
		}
		float uPerM = UavAssetRegistry.UAV_UNITS_PER_METER;
		ModelMetrics metrics = computeModelMetrics(pose.droneId(), geo, uPerM);
		float basePipScale = computePipScale(geo, viewportW, viewportH);
		Map<String, Matrix4f> droneBones = EquipmentWorldRenderer.resolveEquipmentBones(geo, uPerM, Map.of());
		Matrix4f sceneMat = buildSceneMatrix(pose, metrics, basePipScale, viewportW, viewportH);

		float cxScreen = viewportX0 + viewportW * 0.5f;
		float cyScreen = viewportY0 + viewportH * 0.5f;
		List<ProjectedSlotHit> out = new ArrayList<>(slots.size());
		Vector3f tmp = new Vector3f();
		for (SlotId slot : slots) {
			SlotAnchor anchor = resolveSlotAnchor(pose.droneId(), geo, droneBones, uPerM, slot);
			if (anchor == null) {
				continue;
			}
			tmp.set(anchor.posM()).mulPosition(sceneMat);
			float sx = cxScreen + basePipScale * tmp.x;
			float sy = cyScreen + basePipScale * tmp.y;
			float sz = -basePipScale * tmp.z;
			float radiusPx = Math.clamp(anchor.radiusM() * basePipScale * clampFinite(pose.zoom(), 0.5f, 2.0f, 1.0f), 16.0f, 44.0f);
			boolean accessible = isSlotAccessible(pose.droneId(), slot, pose.yawDeg(), pose.pitchDeg());
			boolean occupied = switch (slot) {
				case BATTERY -> pose.batteryInstalled();
				case PAYLOAD_MOUNT, DROP_MOUNT -> pose.payloadId() != null && !pose.payloadId().isEmpty();
				case SPOOL_MOUNT -> pose.fiberSpool();
			};
			out.add(new ProjectedSlotHit(slot, sx, sy, sz, radiusPx, accessible, occupied));
		}
		return List.copyOf(out);
	}

	/**
	 * Projects the posed 3D drone AABB corners and compatible slot bounds into GUI screen coordinates
	 * {@code [minX, minY, maxX, maxY]} with a small hover margin so RMB clicks on the frame or empty slots
	 * do not close the workbench.
	 */
	public static float[] projectDroneBounds(
		GeoModel geo,
		UavPose pose,
		int viewportX0,
		int viewportY0,
		int viewportW,
		int viewportH
	) {
		if (geo == null || pose == null) {
			return null;
		}
		float uPerM = UavAssetRegistry.UAV_UNITS_PER_METER;
		ModelMetrics metrics = computeModelMetrics(pose.droneId(), geo, uPerM);
		float basePipScale = computePipScale(geo, viewportW, viewportH);
		Matrix4f sceneMat = buildSceneMatrix(pose, metrics, basePipScale, viewportW, viewportH);
		float cxScreen = viewportX0 + viewportW * 0.5f;
		float cyScreen = viewportY0 + viewportH * 0.5f;

		float[] xs = {metrics.aabbMinX(), metrics.aabbMaxX()};
		float[] ys = {metrics.aabbMinY(), metrics.aabbMaxY()};
		float[] zs = {metrics.aabbMinZ(), metrics.aabbMaxZ()};

		float minSx = Float.POSITIVE_INFINITY;
		float minSy = Float.POSITIVE_INFINITY;
		float maxSx = Float.NEGATIVE_INFINITY;
		float maxSy = Float.NEGATIVE_INFINITY;
		Vector3f tmp = new Vector3f();
		for (float x : xs) {
			for (float y : ys) {
				for (float z : zs) {
					tmp.set(x, y, z).mulPosition(sceneMat);
					float sx = cxScreen + basePipScale * tmp.x;
					float sy = cyScreen + basePipScale * tmp.y;
					minSx = Math.min(minSx, sx);
					minSy = Math.min(minSy, sy);
					maxSx = Math.max(maxSx, sx);
					maxSy = Math.max(maxSy, sy);
				}
			}
		}

		for (ProjectedSlotHit hit : projectSlotHits(geo, pose, viewportX0, viewportY0, viewportW, viewportH)) {
			minSx = Math.min(minSx, hit.centerX() - hit.radiusPx());
			minSy = Math.min(minSy, hit.centerY() - hit.radiusPx());
			maxSx = Math.max(maxSx, hit.centerX() + hit.radiusPx());
			maxSy = Math.max(maxSy, hit.centerY() + hit.radiusPx());
		}

		if (!Float.isFinite(minSx)) {
			return null;
		}
		float marginPx = 12.0f;
		return new float[] {minSx - marginPx, minSy - marginPx, maxSx + marginPx, maxSy + marginPx};
	}

	// ---- Public Slot Anchor Record & Geometry Helpers ----

	public record SlotAnchor(Vector3f posM, Vector3f normal, float radiusM, float halfW, float halfL) {
	}

	public static SlotAnchor resolveSlotAnchor(String droneId, GeoModel geo, SlotId slot) {
		if (droneId == null || geo == null || slot == null) {
			return null;
		}
		float uPerM = UavAssetRegistry.UAV_UNITS_PER_METER;
		Map<String, Matrix4f> boneMats = EquipmentWorldRenderer.resolveEquipmentBones(geo, uPerM, Map.of());
		return resolveSlotAnchor(droneId, geo, boneMats, uPerM, slot);
	}

	private static SlotAnchor resolveSlotAnchor(
		String droneId,
		GeoModel geo,
		Map<String, Matrix4f> boneMats,
		float uPerM,
		SlotId slot
	) {
		switch (slot) {
			case BATTERY -> {
				if (UavAssetRegistry.ID_MAVIC_3T.equals(droneId)) {
					Vector3f p = new Vector3f(0.0f, 1.38f, 2.95f);
					transformGeoOrBody(boneMats.get("body"), uPerM, p);
					return new SlotAnchor(p, new Vector3f(0.0f, 0.0f, 1.0f), 0.14f, 0.085f, 0.048f);
				}
				GeoBone batBone = geo.findBone("battery").orElse(null);
				Matrix4f batMat = boneMats.get("battery");
				if (batBone != null && batMat != null && !batBone.quads().isEmpty()) {
					Vector3f c = computeBoneCentroidGeo(batBone);
					batMat.transformPosition(c);
					return new SlotAnchor(c, new Vector3f(0.0f, 1.0f, 0.0f), 0.17f, 0.12f, 0.16f);
				}
				if (UavAssetRegistry.ID_RQ20_PUMA.equals(droneId)) {
					Vector3f p = new Vector3f(0.0f, 1.95f, -1.5f);
					transformGeoOrBody(boneMats.get("fuselage"), uPerM, p);
					return new SlotAnchor(p, new Vector3f(0.0f, 1.0f, 0.0f), 0.20f, 0.09f, 0.14f);
				}
				return null;
			}
			case PAYLOAD_MOUNT -> {
				GeoBone bone = geo.findBone("payload_mount").orElse(null);
				Matrix4f mat = boneMats.get("payload_mount");
				if (bone == null || mat == null) {
					return null;
				}
				Vector3f p = new Vector3f(bone.pivot()[0], bone.pivot()[1], bone.pivot()[2]);
				mat.transformPosition(p);
				return new SlotAnchor(p, new Vector3f(0.0f, -1.0f, 0.0f), 0.18f, 0.10f, 0.18f);
			}
			case SPOOL_MOUNT -> {
				GeoBone bone = geo.findBone("spool_mount").orElse(null);
				Matrix4f mat = boneMats.get("spool_mount");
				if (bone == null || mat == null) {
					return null;
				}
				Vector3f p = new Vector3f(bone.pivot()[0], bone.pivot()[1], bone.pivot()[2]);
				mat.transformPosition(p);
				return new SlotAnchor(p, new Vector3f(0.0f, -1.0f, 0.0f), 0.16f, 0.09f, 0.14f);
			}
			case DROP_MOUNT -> {
				GeoBone bone = geo.findBone("drop_mount").orElse(null);
				Matrix4f mat = boneMats.get("drop_mount");
				if (bone == null || mat == null) {
					return null;
				}
				Vector3f p = new Vector3f(bone.pivot()[0], bone.pivot()[1], bone.pivot()[2]);
				mat.transformPosition(p);
				return new SlotAnchor(p, new Vector3f(0.0f, -1.0f, 0.0f), 0.16f, 0.09f, 0.10f);
			}
		}
		return null;
	}

	private static void renderVirtualBayBattery(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Matrix3f lightingNormalMat,
		Identifier whiteTex,
		String droneId,
		GeoModel uavGeo,
		Map<String, Matrix4f> droneBones,
		UavPose pose
	) {
		SlotAnchor bay = resolveSlotAnchor(droneId, uavGeo, droneBones, UavAssetRegistry.UAV_UNITS_PER_METER, SlotId.BATTERY);
		if (bay == null) {
			return;
		}
		float slideGap = computeSnapSlideGapM(pose, SlotId.BATTERY, null);
		float s = 0.82f;
		poseStack.pushPose();
		poseStack.translate(bay.posM().x, bay.posM().y + slideGap, bay.posM().z);
		poseStack.scale(s, s, s);
		renderBatteryPack(poseStack, collector, lightingNormalMat, whiteTex, 0xFFFFFFFF);
		poseStack.popPose();
	}

	private static void renderAttachedOrdnance(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Matrix3f lightingNormalMat,
		UavAssets uavAssets,
		OrdnanceAssets ord,
		int payloadCount,
		float slideGapM
	) {
		if (UavAssetRegistry.ID_FPV_QUAD_10.equals(uavAssets.id())) {
			Matrix4f mountMat = UavWorldRenderer.computeMountMatrixMeters(
				uavAssets.geo(), uavAssets.unitsPerMeter(), "payload_mount", 0.0f
			);
			poseStack.pushPose();
			applyRigidTransform(poseStack, mountMat);
			if (slideGapM > 0.0f) {
				poseStack.translate(0.0f, -slideGapM, 0.0f);
			}
			submitShadedOrdnance(poseStack, collector, lightingNormalMat, ord, 0xFFFFFFFF);
			poseStack.popPose();
		} else if (UavAssetRegistry.ID_MAVIC_3T.equals(uavAssets.id())) {
			Matrix4f mountMat = UavWorldRenderer.computeMountMatrixMeters(
				uavAssets.geo(), uavAssets.unitsPerMeter(), "drop_mount", 0.0f
			);
			float maxY = maxOrdYGeo(ord);
			float ordU = ord.meta().unitsPerMeter();
			float hangShiftY = -((maxY * DROP_ATTACHED_SCALE) / ordU + 0.14f / uavAssets.unitsPerMeter());
			int count = Math.clamp(payloadCount, 1, 2);
			float spacing = count == 2 ? 0.032f : 0.0f;

			poseStack.pushPose();
			applyRigidTransform(poseStack, mountMat);
			for (int i = 0; i < count; i++) {
				float offsetX = count == 2 ? (i == 0 ? -spacing : spacing) : 0.0f;
				poseStack.pushPose();
				poseStack.translate(offsetX, hangShiftY - slideGapM, 0.0f);
				poseStack.scale(DROP_ATTACHED_SCALE, DROP_ATTACHED_SCALE, DROP_ATTACHED_SCALE);
				submitShadedOrdnance(
					poseStack, collector, lightingNormalMat, ord, 0xFFFFFFFF, UavWorldRenderer.GRENADE_LIVE_HIDDEN_BONES
				);
				poseStack.popPose();
			}
			poseStack.popPose();
		}
	}

	private static void renderSlotHighlights(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Identifier whiteTex,
		GeoModel uavGeo,
		Map<String, Matrix4f> droneBones,
		UavPose pose
	) {
		List<SlotId> slots = compatibleSlotsForDrone(pose.droneId());
		if (slots.isEmpty()) {
			return;
		}
		float uPerM = UavAssetRegistry.UAV_UNITS_PER_METER;
		DraggedModulePose dragged = pose.dragged();

		collector.order(1).submitCustomGeometry(poseStack, workbenchRimType(whiteTex), (p, vc) -> {
			Matrix4f baseMat = p.pose();
			Vector3f tmp = new Vector3f();
			for (SlotId slot : slots) {
				if (!isSlotAccessible(pose.droneId(), slot, pose.yawDeg(), pose.pitchDeg())) {
					continue;
				}
				SlotAnchor anchor = resolveSlotAnchor(pose.droneId(), uavGeo, droneBones, uPerM, slot);
				if (anchor == null) {
					continue;
				}
				boolean compatibleDragged = dragged != null
					&& isItemCompatibleWithSlot(pose.droneId(), dragged.itemId(), slot);
				boolean isSnapTarget = slot == pose.snapPreviewSlot();
				boolean isHovered = slot == pose.hoveredSlot();
				boolean occupied = switch (slot) {
					case BATTERY -> pose.batteryInstalled();
					case PAYLOAD_MOUNT, DROP_MOUNT -> pose.payloadId() != null && !pose.payloadId().isEmpty();
					case SPOOL_MOUNT -> pose.fiberSpool();
				};

				int rimArgb;
				int fillArgb;
				if (isSnapTarget) {
					rimArgb = SNAP_RIM_ARGB;
					fillArgb = Pseudo3DUiToolkit.applyAlpha(SNAP_RIM_ARGB, 0.28f);
				} else if (compatibleDragged) {
					rimArgb = HOVER_RIM_ARGB;
					fillArgb = Pseudo3DUiToolkit.applyAlpha(HOVER_RIM_ARGB, 0.16f);
				} else if (isHovered) {
					rimArgb = HOVER_RIM_ARGB;
					fillArgb = Pseudo3DUiToolkit.applyAlpha(HOVER_RIM_ARGB, 0.14f);
				} else if (!occupied) {
					rimArgb = IDLE_SLOT_ARGB;
					fillArgb = Pseudo3DUiToolkit.applyAlpha(IDLE_SLOT_ARGB, 0.06f);
				} else {
					continue;
				}

				if (Math.abs(anchor.normal().z) > 0.5f) {
					float zPlane = anchor.posM().z + anchor.normal().z * 0.024f;
					emitVerticalSlotFrameZ(
						vc, baseMat,
						anchor.posM().x, anchor.posM().y, zPlane,
						anchor.halfW(), anchor.halfL(),
						rimArgb, fillArgb, tmp
					);
				} else {
					float yPlane = anchor.posM().y + anchor.normal().y * 0.012f;
					emitHorizontalSlotFrame(
						vc, baseMat,
						anchor.posM().x, yPlane, anchor.posM().z,
						anchor.halfW(), anchor.halfL(),
						rimArgb, fillArgb, tmp
					);
				}
			}
		});

		// Extra glowing outline around native battery bone when battery is attached & hovered for pull-off.
		if (pose.batteryInstalled()
			&& (UavAssetRegistry.ID_FPV_QUAD_10.equals(pose.droneId()) || UavAssetRegistry.ID_MAVIC_3T.equals(pose.droneId()))
			&& pose.hoveredSlot() == SlotId.BATTERY
			&& isSlotAccessible(pose.droneId(), SlotId.BATTERY, pose.yawDeg(), pose.pitchDeg())) {
			GeoBone batBone = uavGeo.findBone("battery").orElse(null);
			Matrix4f batMat = droneBones.get("battery");
			if (batBone != null && batMat != null && !batBone.quads().isEmpty()) {
				collector.order(1).submitCustomGeometry(poseStack, workbenchRimType(whiteTex), (p, vc) ->
					emitHoverRim(p, vc, batBone, batMat, HOVER_RIM_ARGB)
				);
			}
		}
	}

	private static void renderCenteredModule(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Matrix3f lightingNormalMat,
		Identifier whiteTex,
		String itemId,
		int tintArgb
	) {
		if (EquipmentAssetRegistry.ID_UAV_BATTERY.equals(itemId)) {
			renderBatteryPack(poseStack, collector, lightingNormalMat, whiteTex, tintArgb);
			return;
		}
		OrdnanceAssets ord = OrdnanceAssetRegistry.shared().tryGet(itemId).orElse(null);
		if (ord == null) {
			return;
		}
		float[] bounds = ordnanceBoundsMeters(ord);
		float cx = (bounds[0] + bounds[1]) * 0.5f;
		float cy = (bounds[2] + bounds[3]) * 0.5f;
		float cz = (bounds[4] + bounds[5]) * 0.5f;
		poseStack.pushPose();
		poseStack.translate(-cx, -cy, -cz);
		submitShadedOrdnance(poseStack, collector, lightingNormalMat, ord, tintArgb);
		poseStack.popPose();
	}

	private static void renderStandaloneModule(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Matrix3f lightingNormalMat,
		Identifier whiteTex,
		String itemId,
		int tintArgb
	) {
		renderCenteredModule(poseStack, collector, lightingNormalMat, whiteTex, itemId, tintArgb);
	}

	private static void renderBatteryPack(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Matrix3f lightingNormalMat,
		Identifier whiteTex,
		int tintArgb
	) {
		BatteryPartModel fpvBat = tryExtractFpvBatteryModel();
		if (fpvBat != null) {
			collector.order(0).submitCustomGeometry(poseStack, workbenchSolidType(fpvBat.textureId()), (p, vc) -> {
				Matrix4f worldMat = new Matrix4f(p.pose()).scale(-1.0f / fpvBat.unitsPerMeter(), 1.0f / fpvBat.unitsPerMeter(), 1.0f / fpvBat.unitsPerMeter());
				Matrix3f normMat = new Matrix3f(lightingNormalMat).mul(new Matrix3f().scaling(-1.0f, 1.0f, 1.0f));
				Vector3f pos = new Vector3f();
				Vector3f viewNorm = new Vector3f();
				for (BakedQuad q : fpvBat.centeredQuadsGeo()) {
					normMat.transform(viewNorm.set(q.nx(), q.ny(), q.nz())).normalize();
					emitShadedQuad(vc, worldMat, q, computeStudioShade(tintArgb, viewNorm), pos);
				}
			});
			return;
		}

		// Pixel-art LiPo cuboid fallback (matching EquipmentWorldRenderer.submitBatteryPackMesh proportions).
		collector.order(0).submitCustomGeometry(poseStack, workbenchSolidType(whiteTex), (p, vc) -> {
			Matrix4f mat = p.pose();
			Vector3f vp = new Vector3f();
			Vector3f vn = new Vector3f();
			emitShadedBox(vc, mat, lightingNormalMat, -0.065f, -0.038f, -0.105f, 0.065f, 0.038f, 0.105f, tintArgb, 0xFF3A4246, vp, vn);
			emitShadedBox(vc, mat, lightingNormalMat, -0.068f, -0.040f, -0.024f, 0.068f, 0.041f, 0.024f, tintArgb, 0xFF1F2225, vp, vn);
			emitShadedBox(vc, mat, lightingNormalMat, -0.067f, 0.010f, -0.098f, 0.067f, 0.025f, -0.042f, tintArgb, 0xFFE8B428, vp, vn);
			emitShadedBox(vc, mat, lightingNormalMat, -0.024f, -0.014f, -0.122f, 0.024f, 0.020f, -0.105f, tintArgb, 0xFFE4AE20, vp, vn);
		});
	}

	private static BatteryPartModel tryExtractFpvBatteryModel() {
		BatteryPartModel cached = cachedFpvBatteryModel;
		if (cached != null) {
			return cached;
		}
		UavAssets fpv = Sector0ClientMod.uavAssetRegistry().tryGet(UavAssetRegistry.ID_FPV_QUAD_10).orElse(null);
		if (fpv == null) {
			return null;
		}
		GeoBone bat = fpv.geo().findBone("battery").orElse(null);
		if (bat == null || bat.quads().isEmpty()) {
			return null;
		}
		float minX = Float.POSITIVE_INFINITY, maxX = Float.NEGATIVE_INFINITY;
		float minY = Float.POSITIVE_INFINITY, maxY = Float.NEGATIVE_INFINITY;
		float minZ = Float.POSITIVE_INFINITY, maxZ = Float.NEGATIVE_INFINITY;
		for (BakedQuad q : bat.quads()) {
			for (BakedVertex v : q.vertices()) {
				minX = Math.min(minX, v.x());
				maxX = Math.max(maxX, v.x());
				minY = Math.min(minY, v.y());
				maxY = Math.max(maxY, v.y());
				minZ = Math.min(minZ, v.z());
				maxZ = Math.max(maxZ, v.z());
			}
		}
		float cx = (minX + maxX) * 0.5f;
		float cy = (minY + maxY) * 0.5f;
		float cz = (minZ + maxZ) * 0.5f;
		List<BakedQuad> centered = new ArrayList<>(bat.quads().size());
		for (BakedQuad q : bat.quads()) {
			BakedVertex v0 = new BakedVertex(q.v0().x() - cx, q.v0().y() - cy, q.v0().z() - cz, q.v0().u(), q.v0().v());
			BakedVertex v1 = new BakedVertex(q.v1().x() - cx, q.v1().y() - cy, q.v1().z() - cz, q.v1().u(), q.v1().v());
			BakedVertex v2 = new BakedVertex(q.v2().x() - cx, q.v2().y() - cy, q.v2().z() - cz, q.v2().u(), q.v2().v());
			BakedVertex v3 = new BakedVertex(q.v3().x() - cx, q.v3().y() - cy, q.v3().z() - cz, q.v3().u(), q.v3().v());
			centered.add(new BakedQuad(v0, v1, v2, v3, q.nx(), q.ny(), q.nz(), q.decoBit()));
		}
		float u = fpv.unitsPerMeter();
		float spanM = Math.max(Math.max(maxX - minX, maxY - minY), maxZ - minZ) / u;
		BatteryPartModel built = new BatteryPartModel(fpv.textureId(), List.copyOf(centered), u, Math.max(0.10f, spanM));
		cachedFpvBatteryModel = built;
		return built;
	}

	private static float moduleMaxSpanM(String itemId) {
		if (EquipmentAssetRegistry.ID_UAV_BATTERY.equals(itemId)) {
			BatteryPartModel bat = tryExtractFpvBatteryModel();
			return bat != null ? bat.maxSpanM() : 0.24f;
		}
		OrdnanceAssets ord = OrdnanceAssetRegistry.shared().tryGet(itemId).orElse(null);
		if (ord == null) {
			return 0.25f;
		}
		float[] b = ordnanceBoundsMeters(ord);
		return Math.max(0.10f, Math.max(b[1] - b[0], Math.max(b[3] - b[2], b[5] - b[4])));
	}

	private static float[] ordnanceBoundsMeters(OrdnanceAssets ord) {
		return ORDNANCE_BOUNDS_M.computeIfAbsent(ord.id(), ignored -> {
			float invU = 1.0f / ord.meta().unitsPerMeter();
			float minX = Float.POSITIVE_INFINITY, maxX = Float.NEGATIVE_INFINITY;
			float minY = Float.POSITIVE_INFINITY, maxY = Float.NEGATIVE_INFINITY;
			float minZ = Float.POSITIVE_INFINITY, maxZ = Float.NEGATIVE_INFINITY;
			for (GeoBone bone : ord.geo().bones()) {
				for (BakedQuad q : bone.quads()) {
					for (BakedVertex v : q.vertices()) {
						float x = -v.x() * invU;
						float y = v.y() * invU;
						float z = v.z() * invU;
						minX = Math.min(minX, x);
						maxX = Math.max(maxX, x);
						minY = Math.min(minY, y);
						maxY = Math.max(maxY, y);
						minZ = Math.min(minZ, z);
						maxZ = Math.max(maxZ, z);
					}
				}
			}
			if (!Float.isFinite(minX)) {
				return new float[] {-0.1f, 0.1f, -0.1f, 0.1f, -0.1f, 0.1f};
			}
			return new float[] {minX, maxX, minY, maxY, minZ, maxZ};
		});
	}

	private static float maxOrdYGeo(OrdnanceAssets ord) {
		float maxY = 0.0f;
		for (GeoBone bone : ord.geo().bones()) {
			for (BakedQuad q : bone.quads()) {
				for (BakedVertex v : q.vertices()) {
					maxY = Math.max(maxY, v.y());
				}
			}
		}
		return maxY;
	}

	private static void submitShadedOrdnance(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Matrix3f lightingNormalMat,
		OrdnanceAssets ord,
		int tintArgb
	) {
		submitShadedOrdnance(poseStack, collector, lightingNormalMat, ord, tintArgb, Set.of());
	}

	private static void submitShadedOrdnance(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Matrix3f lightingNormalMat,
		OrdnanceAssets ord,
		int tintArgb,
		Set<String> hiddenBones
	) {
		float uPerM = ord.meta().unitsPerMeter();
		Map<String, Matrix4f> ordBones = EquipmentWorldRenderer.resolveEquipmentBones(ord.geo(), uPerM, Map.of());
		Set<String> hidden = hiddenBones != null ? hiddenBones : Set.of();
		collector.order(0).submitCustomGeometry(poseStack, workbenchSolidType(ord.textureId()), (p, vc) ->
			emitGeoBody(p, vc, ord.geo(), ordBones, hidden, uPerM, lightingNormalMat, tintArgb, null)
		);
	}

	private static void emitGeoBody(
		PoseStack.Pose pose,
		VertexConsumer vc,
		GeoModel geo,
		Map<String, Matrix4f> boneMats,
		Set<String> hiddenBones,
		float unitsPerMeter,
		Matrix3f lightingNormalMat,
		int baseTint,
		String hoveredBone
	) {
		Matrix4f basePose = pose.pose();
		Matrix4f worldMat = new Matrix4f();
		Matrix3f boneRot = new Matrix3f();
		Matrix3f viewNormMat = new Matrix3f();
		Vector3f pos = new Vector3f();
		Vector3f viewNorm = new Vector3f();

		for (GeoBone bone : geo.bones()) {
			String name = bone.name();
			if (hiddenBones.contains(name) || bone.quads().isEmpty()) {
				continue;
			}
			Matrix4f bm = boneMats.get(name);
			if (bm == null) {
				continue;
			}
			int tint = name.equals(hoveredBone) ? Pseudo3DUiToolkit.lerpArgb(baseTint, 0xFFFFF4D8, 0.25f) : baseTint;
			worldMat.set(basePose).mul(bm);
			boneRot.set(bm);
			viewNormMat.set(lightingNormalMat).mul(boneRot).scale(unitsPerMeter);
			for (BakedQuad q : bone.quads()) {
				viewNormMat.transform(viewNorm.set(q.nx(), q.ny(), q.nz())).normalize();
				int shaded = computeStudioShade(tint, viewNorm);
				emitShadedQuad(vc, worldMat, q, shaded, pos);
			}
		}
	}

	private static void emitHorizontalSlotFrame(
		VertexConsumer vc,
		Matrix4f worldMat,
		float cx,
		float y,
		float cz,
		float hw,
		float hl,
		int rimArgb,
		int fillArgb,
		Vector3f pos
	) {
		float thick = 0.012f;
		// Top & bottom border bars + left & right border bars (two-sided so visible from any pitch/yaw)
		emitFlatDoubleQuadY(vc, worldMat, cx - hw, cx + hw, y, cz - hl - thick, cz - hl + thick, rimArgb, pos);
		emitFlatDoubleQuadY(vc, worldMat, cx - hw, cx + hw, y, cz + hl - thick, cz + hl + thick, rimArgb, pos);
		emitFlatDoubleQuadY(vc, worldMat, cx - hw - thick, cx - hw + thick, y, cz - hl, cz + hl, rimArgb, pos);
		emitFlatDoubleQuadY(vc, worldMat, cx + hw - thick, cx + hw + thick, y, cz - hl, cz + hl, rimArgb, pos);
		emitFlatDoubleQuadY(vc, worldMat, cx - hw + thick, cx + hw - thick, y, cz - hl + thick, cz + hl - thick, fillArgb, pos);
	}

	private static void emitFlatDoubleQuadY(
		VertexConsumer vc,
		Matrix4f mat,
		float x0,
		float x1,
		float y,
		float z0,
		float z1,
		int argb,
		Vector3f pos
	) {
		float[] xs = {x0, x0, x1, x1};
		float[] zs = {z0, z1, z1, z0};
		for (int i = 0; i < 4; i++) {
			mat.transformPosition(pos.set(xs[i], y, zs[i]));
			vc.addVertex(pos.x, pos.y, pos.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
		}
		for (int i = 3; i >= 0; i--) {
			mat.transformPosition(pos.set(xs[i], y, zs[i]));
			vc.addVertex(pos.x, pos.y, pos.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, -1.0f, 0.0f);
		}
	}

	private static void emitVerticalSlotFrameZ(
		VertexConsumer vc,
		Matrix4f worldMat,
		float cx,
		float cy,
		float z,
		float hw,
		float hh,
		int rimArgb,
		int fillArgb,
		Vector3f pos
	) {
		float thick = 0.010f;
		emitFlatDoubleQuadZ(vc, worldMat, cx - hw, cx + hw, cy + hh - thick, cy + hh + thick, z, rimArgb, pos);
		emitFlatDoubleQuadZ(vc, worldMat, cx - hw, cx + hw, cy - hh - thick, cy - hh + thick, z, rimArgb, pos);
		emitFlatDoubleQuadZ(vc, worldMat, cx - hw - thick, cx - hw + thick, cy - hh, cy + hh, z, rimArgb, pos);
		emitFlatDoubleQuadZ(vc, worldMat, cx + hw - thick, cx + hw + thick, cy - hh, cy + hh, z, rimArgb, pos);
		emitFlatDoubleQuadZ(vc, worldMat, cx - hw + thick, cx + hw - thick, cy - hh + thick, cy + hh - thick, z, fillArgb, pos);
	}

	private static void emitFlatDoubleQuadZ(
		VertexConsumer vc,
		Matrix4f mat,
		float x0,
		float x1,
		float y0,
		float y1,
		float z,
		int argb,
		Vector3f pos
	) {
		float[] xs = {x0, x0, x1, x1};
		float[] ys = {y0, y1, y1, y0};
		for (int i = 0; i < 4; i++) {
			mat.transformPosition(pos.set(xs[i], ys[i], z));
			vc.addVertex(pos.x, pos.y, pos.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 0.0f, 1.0f);
		}
		for (int i = 3; i >= 0; i--) {
			mat.transformPosition(pos.set(xs[i], ys[i], z));
			vc.addVertex(pos.x, pos.y, pos.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 0.0f, -1.0f);
		}
	}

	private static void emitHoverRim(
		PoseStack.Pose pose,
		VertexConsumer vc,
		GeoBone bone,
		Matrix4f boneMat,
		int rimArgb
	) {
		Matrix4f worldMat = new Matrix4f(pose.pose()).mul(boneMat);
		Vector3f pos = new Vector3f();
		Vector3f c = computeBoneCentroidGeo(bone);
		for (BakedQuad q : bone.quads()) {
			BakedVertex[] verts = {q.v3(), q.v2(), q.v1(), q.v0()};
			for (BakedVertex v : verts) {
				float dx = v.x() - c.x;
				float dy = v.y() - c.y;
				float dz = v.z() - c.z;
				float len = (float) Math.sqrt(dx * dx + dy * dy + dz * dz);
				float inv = len > 1e-5f ? HOVER_RIM_INFLATE_GEO / len : 0.0f;
				worldMat.transformPosition(pos.set(
					v.x() + dx * inv + q.nx() * (HOVER_RIM_INFLATE_GEO * 0.55f),
					v.y() + dy * inv + q.ny() * (HOVER_RIM_INFLATE_GEO * 0.55f),
					v.z() + dz * inv + q.nz() * (HOVER_RIM_INFLATE_GEO * 0.55f)
				));
				vc.addVertex(pos.x, pos.y, pos.z, rimArgb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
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
		for (BakedVertex v : q.vertices()) {
			worldMat.transformPosition(pos.set(v.x(), v.y(), v.z()));
			vc.addVertex(pos.x, pos.y, pos.z, color, v.u(), v.v(), OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
		}
	}

	private static void emitShadedBox(
		VertexConsumer vc,
		Matrix4f mat,
		Matrix3f lightingNormalMat,
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		int mulTint,
		int faceBaseArgb,
		Vector3f vp,
		Vector3f vn
	) {
		int base = Pseudo3DUiToolkit.lerpArgb(faceBaseArgb, mulTint, 0.18f);
		float[][] faces = {
			{x0, y1, z0, x0, y1, z1, x1, y1, z1, x1, y1, z0, 0, 1, 0},
			{x0, y0, z0, x1, y0, z0, x1, y0, z1, x0, y0, z1, 0, -1, 0},
			{x0, y0, z0, x0, y1, z0, x1, y1, z0, x1, y0, z0, 0, 0, -1},
			{x0, y0, z1, x1, y0, z1, x1, y1, z1, x0, y1, z1, 0, 0, 1},
			{x0, y0, z0, x0, y0, z1, x0, y1, z1, x0, y1, z0, -1, 0, 0},
			{x1, y0, z0, x1, y1, z0, x1, y1, z1, x1, y0, z1, 1, 0, 0}
		};
		for (float[] f : faces) {
			lightingNormalMat.transform(vn.set(f[12], f[13], f[14])).normalize();
			int col = computeStudioShade(base, vn);
			for (int i = 0; i < 4; i++) {
				mat.transformPosition(vp.set(f[i * 3], f[i * 3 + 1], f[i * 3 + 2]));
				vc.addVertex(vp.x, vp.y, vp.z, col, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
			}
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
		UavPose pose,
		ModelMetrics metrics,
		float basePipScale,
		int viewportW,
		int viewportH
	) {
		float safeScale = Math.max(1e-3f, basePipScale);
		float dxUnits = (clampFinite(pose.offsetXNorm(), -2.0f, 2.0f, 0.0f) * Math.max(1, viewportW)) / safeScale;
		float dyUnits = (clampFinite(pose.offsetYNorm() + pose.recoilOffsetYNorm(), -2.0f, 2.0f, 0.0f) * Math.max(1, viewportH)) / safeScale;
		float mScale = clampFinite(pose.modelScale(), 0.05f, 4.0f, 1.0f) * clampFinite(pose.zoom(), 0.5f, 2.0f, 1.0f);
		Quaternionf viewRot = buildViewRotation(pose.yawDeg(), pose.pitchDeg(), pose.rollDeg());
		return new Matrix4f()
			.translate(dxUnits, dyUnits, 0.0f)
			.scale(mScale, mScale, mScale)
			.rotate(viewRot)
			.translate(-metrics.centerX(), -metrics.centerY(), -metrics.centerZ());
	}

	private static Quaternionf buildViewRotation(float yawDeg, float pitchDeg, float rollDeg) {
		float pitchRad = (float) Math.toRadians(wrapDeg180(pitchDeg));
		float yawRad = (float) Math.toRadians(wrapDeg180(yawDeg));
		float rollRad = (float) Math.toRadians(wrapDeg180(rollDeg));
		return new Quaternionf()
			.rotationX((float) Math.PI + pitchRad)
			.rotateY((float) Math.PI + yawRad)
			.rotateZ(rollRad);
	}

	private static Matrix3f buildLightingNormalMat(float yawDeg, float pitchDeg, float rollDeg) {
		float pitchRad = (float) Math.toRadians(wrapDeg180(pitchDeg));
		float yawRad = (float) Math.toRadians(wrapDeg180(yawDeg));
		float rollRad = (float) Math.toRadians(wrapDeg180(rollDeg));
		return new Matrix3f().rotation(
			new Quaternionf()
				.rotationX(pitchRad)
				.rotateY((float) Math.PI + yawRad)
				.rotateZ(rollRad)
		);
	}

	private static ModelMetrics computeModelMetrics(String droneId, GeoModel geo, float uPerM) {
		return UAV_METRICS_CACHE.computeIfAbsent(droneId + ":" + uPerM, ignored -> computeModelMetrics(geo, uPerM));
	}

	private static ModelMetrics computeModelMetrics(GeoModel geo, float unitsPerMeter) {
		float invU = 1.0f / Math.max(1.0f, unitsPerMeter);
		float minX = Float.POSITIVE_INFINITY, maxX = Float.NEGATIVE_INFINITY;
		float minY = Float.POSITIVE_INFINITY, maxY = Float.NEGATIVE_INFINITY;
		float minZ = Float.POSITIVE_INFINITY, maxZ = Float.NEGATIVE_INFINITY;
		for (GeoBone bone : geo.bones()) {
			for (BakedQuad q : bone.quads()) {
				for (BakedVertex v : q.vertices()) {
					float x = -v.x() * invU;
					float y = v.y() * invU;
					float z = v.z() * invU;
					minX = Math.min(minX, x);
					maxX = Math.max(maxX, x);
					minY = Math.min(minY, y);
					maxY = Math.max(maxY, y);
					minZ = Math.min(minZ, z);
					maxZ = Math.max(maxZ, z);
				}
			}
		}
		if (!Float.isFinite(minX)) {
			return new ModelMetrics(0.0f, 0.1f, 0.0f, -0.2f, 0.2f, -0.1f, 0.2f, -0.2f, 0.2f, 1.0f);
		}
		Map<String, Matrix4f> boneMats = EquipmentWorldRenderer.resolveEquipmentBones(geo, unitsPerMeter, Map.of());
		float aMinX = Float.POSITIVE_INFINITY, aMaxX = Float.NEGATIVE_INFINITY;
		float aMinY = Float.POSITIVE_INFINITY, aMaxY = Float.NEGATIVE_INFINITY;
		float aMinZ = Float.POSITIVE_INFINITY, aMaxZ = Float.NEGATIVE_INFINITY;
		Vector3f posed = new Vector3f();
		for (GeoBone bone : geo.bones()) {
			Matrix4f bm = boneMats.get(bone.name());
			if (bm == null || bone.quads().isEmpty()) {
				continue;
			}
			for (BakedQuad q : bone.quads()) {
				for (BakedVertex v : q.vertices()) {
					bm.transformPosition(posed.set(v.x(), v.y(), v.z()));
					aMinX = Math.min(aMinX, posed.x);
					aMaxX = Math.max(aMaxX, posed.x);
					aMinY = Math.min(aMinY, posed.y);
					aMaxY = Math.max(aMaxY, posed.y);
					aMinZ = Math.min(aMinZ, posed.z);
					aMaxZ = Math.max(aMaxZ, posed.z);
				}
			}
		}
		if (!Float.isFinite(aMinX)) {
			aMinX = minX;
			aMaxX = maxX;
			aMinY = minY;
			aMaxY = maxY;
			aMinZ = minZ;
			aMaxZ = maxZ;
		}
		float dx = maxX - minX;
		float dy = maxY - minY;
		float dz = maxZ - minZ;
		return new ModelMetrics(
			(minX + maxX) * 0.5f,
			(minY + maxY) * 0.5f,
			(minZ + maxZ) * 0.5f,
			aMinX, aMaxX, aMinY, aMaxY, aMinZ, aMaxZ,
			Math.max(0.25f, (float) Math.sqrt(dx * dx + dy * dy + dz * dz))
		);
	}

	private static float computeSnapSlideGapM(UavPose pose, SlotId matchA, SlotId matchB) {
		SlotId animSlot = pose.snapAnimatingSlot();
		if (animSlot == null || (animSlot != matchA && animSlot != matchB)) {
			return 0.0f;
		}
		float eased = Pseudo3DUiToolkit.easeOutCubic(clamp01(pose.snapSeatProgress01()));
		return (1.0f - eased) * SNAP_SLIDE_GAP_M;
	}

	private static float safeForegroundZ(float desiredFrontM, float basePipScale) {
		Minecraft mc = Minecraft.getInstance();
		int guiScale = (mc != null && mc.getWindow() != null) ? Math.max(1, mc.getWindow().getGuiScale()) : 1;
		float maxSafeM = 780.0f / Math.max(1.0f, basePipScale * guiScale);
		return -Math.min(Math.max(0.15f, desiredFrontM), maxSafeM);
	}

	private static Vector3f computeBoneCentroidGeo(GeoBone bone) {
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
			return new Vector3f(bone.pivot()[0], bone.pivot()[1], bone.pivot()[2]);
		}
		return new Vector3f(cx / count, cy / count, cz / count);
	}

	private static void transformGeoOrBody(Matrix4f bodyMat, float uPerM, Vector3f pt) {
		if (bodyMat != null) {
			bodyMat.transformPosition(pt);
		} else {
			pt.set(-pt.x / uPerM, pt.y / uPerM, pt.z / uPerM);
		}
	}

	private static void applyRigidTransform(PoseStack poseStack, Matrix4f rigidMat) {
		Vector3f trans = rigidMat.getTranslation(new Vector3f());
		Quaternionf rot = rigidMat.getUnnormalizedRotation(new Quaternionf());
		poseStack.translate(trans.x, trans.y, trans.z);
		poseStack.rotate(rot);
	}

	private static RenderPipeline workbenchSolidPipeline() {
		RenderPipeline cached = solidPipeline;
		if (cached != null) {
			return cached;
		}
		RenderPipeline created = RenderPipelines.entity(new RenderPipelines.EntityParameters(WORKBENCH_SOLID_VARIANT, null));
		solidPipeline = created;
		return created;
	}

	private static RenderPipeline workbenchRimPipeline() {
		RenderPipeline cached = rimPipeline;
		if (cached != null) {
			return cached;
		}
		RenderPipeline created = RenderPipelines.entity(new RenderPipelines.EntityParameters(WORKBENCH_RIM_VARIANT, null));
		rimPipeline = created;
		return created;
	}

	private static RenderType workbenchSolidType(Identifier textureId) {
		return SOLID_TYPES.computeIfAbsent(
			Objects.requireNonNull(textureId, "textureId"),
			id -> RenderType.create(
				"sector0_uav_workbench_solid",
				RenderSetup.builder(stage -> workbenchSolidPipeline())
					.withTexture("Sampler0", id)
					.useLightmap()
					.useOverlay()
					.createRenderSetup()
			)
		);
	}

	private static RenderType workbenchRimType(Identifier textureId) {
		return RIM_TYPES.computeIfAbsent(
			Objects.requireNonNull(textureId, "textureId"),
			id -> RenderType.create(
				"sector0_uav_workbench_rim",
				RenderSetup.builder(stage -> workbenchRimPipeline())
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
}
