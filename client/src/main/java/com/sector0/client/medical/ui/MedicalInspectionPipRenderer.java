package com.sector0.client.medical.ui;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.renderpearl.api.pipeline.BlendFunction;
import com.mojang.renderpearl.api.pipeline.ColorTargetState;
import com.mojang.renderpearl.api.pipeline.CompareOp;
import com.mojang.renderpearl.api.pipeline.DepthStencilState;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalAssetRegistry.MedicalModelAssets;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.DetailedZoneEntry;
import com.sector0.client.protocol.Sector0Messages.WoundWireEntry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.EnumMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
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
import net.minecraft.client.resources.DefaultPlayerSkin;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import org.joml.Matrix3f;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Hardware-accelerated RenderPearl 3D Picture-in-Picture renderer for the armor-less medical
 * body/limb inspection view (plus standalone 3D blister/syringe screens). Renders the player's
 * 64x64 Minecraft skin (wide/slim, zero armor), procedural Tarkov limp/pain/downed posture,
 * drawn pixel-art wound effects at exact {@code (side, u, v)} points, 6 persistent 3D dressings,
 * active 3D tool model, and Z-ordered {@code >= 16x16 px} hitbox projection.
 */
public final class MedicalInspectionPipRenderer
	extends PictureInPictureRenderer<MedicalInspectionPipRenderer.MedicalPipState> {

	public static final float MIN_WOUND_HITBOX_PX = 16.0f;
	private static final float BODY_HEIGHT_M = 1.88f;
	private static final float BODY_CENTER_Y_M = 0.94f;
	private static final float TARGET_BODY_HEIGHT_FRAC = 0.72f;

	private static final Vector3f KEY_LIGHT = new Vector3f(-0.40f, 0.65f, 0.64f).normalize();
	private static final Vector3f FILL_LIGHT = new Vector3f(0.60f, 0.25f, 0.76f).normalize();

	private static final EntityRenderPipelineVariant MED_SOLID_VARIANT = new EntityRenderPipelineVariant(
		"sector0_medical_pip_solid",
		new ColorTargetState(BlendFunction.TRANSLUCENT),
		new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, true),
		EntityRenderPipelineVariant.Lighting.NONE,
		false, true, false, true, false, true, false, false, false
	);
	private static final EntityRenderPipelineVariant MED_OVERLAY_VARIANT = new EntityRenderPipelineVariant(
		"sector0_medical_pip_overlay",
		new ColorTargetState(BlendFunction.TRANSLUCENT),
		new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, false),
		EntityRenderPipelineVariant.Lighting.NONE,
		false, true, false, true, false, true, false, false, false
	);

	private static volatile RenderPipeline solidPipeline;
	private static volatile RenderPipeline overlayPipeline;
	private static final ConcurrentHashMap<Identifier, RenderType> SOLID_TYPES = new ConcurrentHashMap<>();
	private static final ConcurrentHashMap<Identifier, RenderType> OVERLAY_TYPES = new ConcurrentHashMap<>();

	public record BodyViewPose(
		float yawDeg,
		float pitchDeg,
		BodyZone focusedZone,
		float zoomProgress01,
		boolean slimArms,
		int limpMode,
		boolean downed
	) {
	}

	public record MedicalPipState(
		BodyViewPose bodyPose,
		Identifier skinTextureId,
		List<DetailedZoneEntry> zones,
		BodyZone hoveredZone,
		int hoveredWoundId,
		String activeToolItemId,
		float toolProgress01,
		String standaloneItemId,
		Map<String, BoneMotion> standaloneMotions,
		float animTimeS,
		int x0,
		int y0,
		int x1,
		int y1,
		float scale,
		ScreenRectangle scissorArea,
		ScreenRectangle bounds
	) implements PictureInPictureRenderState {
		public MedicalPipState(
			BodyViewPose bodyPose,
			Identifier skinTextureId,
			List<DetailedZoneEntry> zones,
			BodyZone hoveredZone,
			int hoveredWoundId,
			String activeToolItemId,
			float toolProgress01,
			String standaloneItemId,
			Map<String, BoneMotion> standaloneMotions,
			float animTimeS,
			int x0,
			int y0,
			int x1,
			int y1,
			float scale,
			ScreenRectangle scissorArea
		) {
			this(
				bodyPose, skinTextureId, zones == null ? List.of() : List.copyOf(zones),
				hoveredZone, hoveredWoundId, activeToolItemId, toolProgress01,
				standaloneItemId, standaloneMotions == null ? Map.of() : Map.copyOf(standaloneMotions),
				animTimeS, x0, y0, x1, y1, scale, scissorArea,
				PictureInPictureRenderState.getBounds(x0, y0, x1, y1, scissorArea)
			);
		}
	}

	public record ProjectedZoneHit(
		BodyZone zone,
		float minX,
		float minY,
		float maxX,
		float maxY,
		float centerX,
		float centerY,
		float depthZ
	) {
		public boolean contains(double mx, double my) {
			return mx >= minX && mx <= maxX && my >= minY && my <= maxY;
		}
	}

	public record ProjectedWoundHit(
		BodyZone zone,
		WoundWireEntry wound,
		float minX,
		float minY,
		float maxX,
		float maxY,
		float centerX,
		float centerY,
		float depthZ
	) {
		public boolean contains(double mx, double my) {
			return mx >= minX && mx <= maxX && my >= minY && my <= maxY;
		}
	}

	private record ZoneBoxSpec(
		BodyZone zone,
		float cx,
		float cy,
		float cz,
		float sx,
		float sy,
		float sz,
		int texU,
		int texV,
		int pxW,
		int pxH,
		int pxD
	) {
	}

	@Override
	public Class<MedicalPipState> getRenderStateClass() {
		return MedicalPipState.class;
	}

	@Override
	protected float getTranslateY(int height, int guiScale) {
		return height * 0.5f;
	}

	@Override
	protected String getTextureLabel() {
		return "sector0_medical_inspection_pip";
	}

	public static float computeBodyPipScale(int viewportH) {
		return (TARGET_BODY_HEIGHT_FRAC * Math.max(1, viewportH)) / BODY_HEIGHT_M;
	}

	public static float computeStandaloneItemScale(GeoModel geo, int viewportH) {
		float minY = Float.POSITIVE_INFINITY;
		float maxY = Float.NEGATIVE_INFINITY;
		for (GeoBone bone : geo.bones()) {
			for (BakedQuad q : bone.quads()) {
				for (BakedVertex v : q.vertices()) {
					float y = v.y() / 16.0f;
					minY = Math.min(minY, y);
					maxY = Math.max(maxY, y);
				}
			}
		}
		float h = (Float.isFinite(minY) && Float.isFinite(maxY) && maxY > minY) ? (maxY - minY) : 0.30f;
		return (0.56f * Math.max(1, viewportH)) / Math.max(0.08f, h);
	}

	@Override
	protected void renderToTexture(
		MedicalPipState state,
		PoseStack poseStack,
		SubmitNodeCollector collector
	) {
		if (state == null || state.bodyPose() == null) {
			return;
		}
		Sector0ClientMod.decalAtlas().ensureUploaded();
		Identifier whiteTex = Sector0ClientMod.decalAtlas().solidWhiteTextureId();

		if (state.standaloneItemId() != null && !state.standaloneItemId().isEmpty()) {
			renderStandaloneItem(state, poseStack, collector);
			return;
		}

		BodyViewPose pose = state.bodyPose();
		Identifier skinTex = state.skinTextureId() != null ? state.skinTextureId() : DefaultPlayerSkin.getDefaultTexture();
		Map<BodyZone, ZoneBoxSpec> specs = buildZoneSpecs(pose.slimArms());
		Map<BodyZone, Matrix4f> zoneMats = buildZoneLocalTransforms(pose, specs);
		Matrix4f sceneMat = buildBodySceneMatrix(pose, specs);
		Matrix3f lightNorm = buildLightingNormalMat(pose.yawDeg(), pose.pitchDeg());

		poseStack.pushPose();
		poseStack.mulPose(sceneMat);

		// Order 0: Armor-less 64x64 player skin geometry
		collector.order(0).submitCustomGeometry(poseStack, solidType(skinTex), (p, vc) -> {
			Matrix4f worldMat = new Matrix4f();
			Vector3f pos = new Vector3f();
			Vector3f norm = new Vector3f();
			for (BodyZone z : BodyZone.values()) {
				ZoneBoxSpec spec = specs.get(z);
				Matrix4f zm = zoneMats.get(z);
				DetailedZoneEntry entry = MedicalClientState.findZone(state.zones(), z);
				int zoneTint = computeZoneSkinTint(entry, z == state.hoveredZone(), state.animTimeS());
				worldMat.set(p.pose()).mul(zm);
				emitSkinCuboid(vc, worldMat, lightNorm, spec, zoneTint, pos, norm);
			}
		});

		// Order 1: Drawn pixel-art wound effects directly on body surface at (side, u, v)
		collector.order(1).submitCustomGeometry(poseStack, overlayType(whiteTex), (p, vc) -> {
			Matrix4f worldMat = new Matrix4f();
			Vector3f pos = new Vector3f();
			for (DetailedZoneEntry entry : state.zones()) {
				ZoneBoxSpec spec = specs.get(entry.zone());
				Matrix4f zm = zoneMats.get(entry.zone());
				if (spec == null || zm == null) {
					continue;
				}
				worldMat.set(p.pose()).mul(zm);
				for (WoundWireEntry w : entry.wounds()) {
					boolean hovered = w.woundId() == state.hoveredWoundId();
					emitDrawnWoundEffect(vc, worldMat, spec, w, hovered, state.animTimeS(), pos);
				}
			}
		});

		// Order 2: Persistent 3D dressings (plaster, bandage, tourniquet, splint, staples, tamponade)
		MedicalAssetRegistry medReg = Sector0ClientMod.medicalAssetRegistry();
		for (DetailedZoneEntry entry : state.zones()) {
			int mask = entry.dressingsMask();
			boolean hasShrapnel = entry.wounds().stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_LODGED_SHRAPNEL);
			if (mask == 0 && !hasShrapnel) {
				continue;
			}
			ZoneBoxSpec spec = specs.get(entry.zone());
			Matrix4f zm = zoneMats.get(entry.zone());
			if (spec == null || zm == null) {
				continue;
			}
			submitDressingOverlayIfSet(collector, poseStack, medReg, mask, MedicalClientState.DRESS_PLASTER, MedicalAssetRegistry.OVERLAY_PLASTER, spec, zm, lightNorm);
			submitDressingOverlayIfSet(collector, poseStack, medReg, mask, MedicalClientState.DRESS_BANDAGE, MedicalAssetRegistry.OVERLAY_BANDAGE, spec, zm, lightNorm);
			submitDressingOverlayIfSet(collector, poseStack, medReg, mask, MedicalClientState.DRESS_TOURNIQUET, MedicalAssetRegistry.OVERLAY_TOURNIQUET, spec, zm, lightNorm);
			submitDressingOverlayIfSet(collector, poseStack, medReg, mask, MedicalClientState.DRESS_SPLINT, MedicalAssetRegistry.OVERLAY_SPLINT, spec, zm, lightNorm);
			submitDressingOverlayIfSet(collector, poseStack, medReg, mask, MedicalClientState.DRESS_TAMPONADE, MedicalAssetRegistry.OVERLAY_TAMPONADE, spec, zm, lightNorm);
			if (hasShrapnel) {
				submitOverlayModel(collector, poseStack, medReg, MedicalAssetRegistry.OVERLAY_SHRAPNEL, spec, zm, lightNorm);
			}
		}

		// Order 3: Active 3D minigame tool hovering next to focused limb
		if (state.activeToolItemId() != null && pose.focusedZone() != null) {
			MedicalModelAssets toolAssets = medReg.tryGetByItemId(state.activeToolItemId()).orElse(null);
			ZoneBoxSpec spec = specs.get(pose.focusedZone());
			Matrix4f zm = zoneMats.get(pose.focusedZone());
			if (toolAssets != null && spec != null && zm != null) {
				float prog = Math.clamp(state.toolProgress01(), 0.0f, 1.0f);
				float swayX = (float) Math.sin(prog * Math.PI * 4.0) * 0.14f;
				float hoverY = 0.05f + (float) Math.cos(state.animTimeS() * 2.5f) * 0.015f;
				Matrix4f toolMat = new Matrix4f(zm)
					.translate(spec.sx * 0.72f + swayX, hoverY, spec.sz * 0.72f + 0.08f)
					.rotateY((float) Math.toRadians(-35.0f + prog * 25.0f))
					.scale(0.55f);
				Map<String, Matrix4f> toolBones = EquipmentWorldRenderer.resolveEquipmentBones(
					toolAssets.geo(), toolAssets.unitsPerMeter(), Map.of()
				);
				collector.order(3).submitCustomGeometry(poseStack, solidType(toolAssets.textureId()), (p, vc) ->
					emitGeoModel(p, vc, toolAssets.geo(), toolBones, toolMat, lightNorm)
				);
			}
		}

		poseStack.popPose();
	}

	private void renderStandaloneItem(
		MedicalPipState state,
		PoseStack poseStack,
		SubmitNodeCollector collector
	) {
		MedicalModelAssets assets = Sector0ClientMod.medicalAssetRegistry().tryGetByItemId(state.standaloneItemId()).orElse(null);
		if (assets == null) {
			return;
		}
		BodyViewPose bp = state.bodyPose();
		Quaternionf rot = buildViewRotation(bp.yawDeg(), bp.pitchDeg());
		Matrix3f lightNorm = buildLightingNormalMat(bp.yawDeg(), bp.pitchDeg());
		Map<String, Matrix4f> boneMats = EquipmentWorldRenderer.resolveEquipmentBones(
			assets.geo(), assets.unitsPerMeter(), state.standaloneMotions()
		);
		float minY = Float.POSITIVE_INFINITY;
		float maxY = Float.NEGATIVE_INFINITY;
		for (GeoBone bone : assets.geo().bones()) {
			for (BakedQuad q : bone.quads()) {
				for (BakedVertex v : q.vertices()) {
					float y = v.y() / Math.max(1.0f, assets.unitsPerMeter());
					minY = Math.min(minY, y);
					maxY = Math.max(maxY, y);
				}
			}
		}
		float cy = (Float.isFinite(minY) && Float.isFinite(maxY)) ? (minY + maxY) * 0.5f : 0.12f;

		poseStack.pushPose();
		poseStack.rotate(rot);
		poseStack.translate(0.0f, -cy, 0.0f);
		collector.order(0).submitCustomGeometry(poseStack, solidType(assets.textureId()), (p, vc) ->
			emitGeoModel(p, vc, assets.geo(), boneMats, new Matrix4f(), lightNorm)
		);
		poseStack.popPose();
	}

	private static void submitDressingOverlayIfSet(
		SubmitNodeCollector collector,
		PoseStack poseStack,
		MedicalAssetRegistry reg,
		int mask,
		int bit,
		String overlayId,
		ZoneBoxSpec spec,
		Matrix4f zoneMat,
		Matrix3f lightNorm
	) {
		if ((mask & bit) == 0) {
			return;
		}
		submitOverlayModel(collector, poseStack, reg, overlayId, spec, zoneMat, lightNorm);
	}

	private static void submitOverlayModel(
		SubmitNodeCollector collector,
		PoseStack poseStack,
		MedicalAssetRegistry reg,
		String overlayId,
		ZoneBoxSpec spec,
		Matrix4f zoneMat,
		Matrix3f lightNorm
	) {
		MedicalModelAssets ov;
		try {
			ov = reg.getOverlay(overlayId);
		} catch (RuntimeException ex) {
			return;
		}
		Map<String, Matrix4f> bones = EquipmentWorldRenderer.resolveEquipmentBones(ov.geo(), ov.unitsPerMeter(), Map.of());
		Matrix4f mat = new Matrix4f(zoneMat).scale(
			Math.max(0.7f, spec.sx / 0.25f),
			Math.max(0.7f, spec.sy / 0.72f),
			Math.max(0.7f, spec.sz / 0.25f)
		);
		collector.order(2).submitCustomGeometry(poseStack, solidType(ov.textureId()), (p, vc) ->
			emitGeoModel(p, vc, ov.geo(), bones, mat, lightNorm)
		);
	}

	public static List<ProjectedZoneHit> projectZoneHitboxes(
		BodyViewPose pose,
		int viewportX0,
		int viewportY0,
		int viewportW,
		int viewportH
	) {
		Objects.requireNonNull(pose, "pose");
		Map<BodyZone, ZoneBoxSpec> specs = buildZoneSpecs(pose.slimArms());
		Map<BodyZone, Matrix4f> zoneMats = buildZoneLocalTransforms(pose, specs);
		Matrix4f sceneMat = buildBodySceneMatrix(pose, specs);
		float pipScale = computeBodyPipScale(viewportH);
		float cxScreen = viewportX0 + viewportW * 0.5f;
		float cyScreen = viewportY0 + viewportH * 0.5f;

		List<ProjectedZoneHit> out = new ArrayList<>(7);
		Vector3f tmp = new Vector3f();
		for (BodyZone z : BodyZone.values()) {
			ZoneBoxSpec spec = specs.get(z);
			Matrix4f m = new Matrix4f(sceneMat).mul(zoneMats.get(z));
			float hx = spec.sx * 0.5f;
			float hy = spec.sy * 0.5f;
			float hz = spec.sz * 0.5f;
			float minX = Float.POSITIVE_INFINITY;
			float minY = Float.POSITIVE_INFINITY;
			float maxX = Float.NEGATIVE_INFINITY;
			float maxY = Float.NEGATIVE_INFINITY;
			float maxZ = Float.NEGATIVE_INFINITY;
			for (int dx = -1; dx <= 1; dx += 2) {
				for (int dy = -1; dy <= 1; dy += 2) {
					for (int dz = -1; dz <= 1; dz += 2) {
						m.transformPosition(tmp.set(dx * hx, dy * hy, dz * hz));
						float sx = cxScreen + pipScale * tmp.x;
						float sy = cyScreen + pipScale * tmp.y;
						float sz = -pipScale * tmp.z;
						minX = Math.min(minX, sx);
						minY = Math.min(minY, sy);
						maxX = Math.max(maxX, sx);
						maxY = Math.max(maxY, sy);
						maxZ = Math.max(maxZ, sz);
					}
				}
			}
			float cx = (minX + maxX) * 0.5f;
			float cy = (minY + maxY) * 0.5f;
			float halfW = Math.max(MIN_WOUND_HITBOX_PX * 0.5f, (maxX - minX) * 0.5f);
			float halfH = Math.max(MIN_WOUND_HITBOX_PX * 0.5f, (maxY - minY) * 0.5f);
			out.add(new ProjectedZoneHit(z, cx - halfW, cy - halfH, cx + halfW, cy + halfH, cx, cy, maxZ));
		}
		out.sort(Comparator.comparingDouble(ProjectedZoneHit::depthZ).reversed());
		return out;
	}

	/**
	 * Projects all wounds across zones into screen space, guaranteeing {@code >= 16x16 px} click
	 * targets and sorting front-to-back so front-face wounds always beat back-face wounds.
	 */
	public static List<ProjectedWoundHit> projectWoundHitboxes(
		List<DetailedZoneEntry> zones,
		BodyViewPose pose,
		int viewportX0,
		int viewportY0,
		int viewportW,
		int viewportH
	) {
		Objects.requireNonNull(pose, "pose");
		if (zones == null || zones.isEmpty()) {
			return List.of();
		}
		Map<BodyZone, ZoneBoxSpec> specs = buildZoneSpecs(pose.slimArms());
		Map<BodyZone, Matrix4f> zoneMats = buildZoneLocalTransforms(pose, specs);
		Matrix4f sceneMat = buildBodySceneMatrix(pose, specs);
		float pipScale = computeBodyPipScale(viewportH);
		float cxScreen = viewportX0 + viewportW * 0.5f;
		float cyScreen = viewportY0 + viewportH * 0.5f;

		List<ProjectedWoundHit> out = new ArrayList<>();
		Vector3f localPt = new Vector3f();
		Vector3f worldPt = new Vector3f();
		for (DetailedZoneEntry ze : zones) {
			ZoneBoxSpec spec = specs.get(ze.zone());
			Matrix4f zm = zoneMats.get(ze.zone());
			if (spec == null || zm == null) {
				continue;
			}
			Matrix4f m = new Matrix4f(sceneMat).mul(zm);
			for (WoundWireEntry w : ze.wounds()) {
				woundLocalSurfacePos(spec, w, localPt);
				m.transformPosition(worldPt.set(localPt));
				float sx = cxScreen + pipScale * worldPt.x;
				float sy = cyScreen + pipScale * worldPt.y;
				float sz = -pipScale * worldPt.z;
				float half = Math.max(MIN_WOUND_HITBOX_PX * 0.5f, (0.045f + 0.025f * Math.clamp(w.severity01(), 0.0f, 1.0f)) * pipScale * (1.0f + pose.zoomProgress01() * 1.4f));
				out.add(new ProjectedWoundHit(ze.zone(), w, sx - half, sy - half, sx + half, sy + half, sx, sy, sz));
			}
		}
		out.sort(Comparator.comparingDouble(ProjectedWoundHit::depthZ).reversed());
		return out;
	}

	public static Optional<ProjectedWoundHit> pickWoundAt(List<ProjectedWoundHit> hits, double mx, double my) {
		ProjectedWoundHit best = null;
		for (ProjectedWoundHit h : hits) {
			if (h.contains(mx, my)) {
				if (best == null || h.depthZ() > best.depthZ()) {
					best = h;
				}
			}
		}
		return Optional.ofNullable(best);
	}

	public static Optional<ProjectedZoneHit> pickZoneAt(List<ProjectedZoneHit> hits, double mx, double my) {
		ProjectedZoneHit best = null;
		for (ProjectedZoneHit h : hits) {
			if (h.contains(mx, my)) {
				if (best == null || h.depthZ() > best.depthZ()) {
					best = h;
				}
			}
		}
		return Optional.ofNullable(best);
	}

	private static Map<BodyZone, ZoneBoxSpec> buildZoneSpecs(boolean slimArms) {
		float armW = slimArms ? 0.1875f : 0.25f;
		int armPxW = slimArms ? 3 : 4;
		Map<BodyZone, ZoneBoxSpec> map = new EnumMap<>(BodyZone.class);
		map.put(BodyZone.HEAD, new ZoneBoxSpec(BodyZone.HEAD, 0.0f, 1.69f, 0.0f, 0.48f, 0.48f, 0.48f, 0, 0, 8, 8, 8));
		map.put(BodyZone.THORAX, new ZoneBoxSpec(BodyZone.THORAX, 0.0f, 1.24f, 0.0f, 0.50f, 0.42f, 0.25f, 16, 16, 8, 7, 4));
		map.put(BodyZone.STOMACH, new ZoneBoxSpec(BodyZone.STOMACH, 0.0f, 0.88f, 0.0f, 0.48f, 0.30f, 0.24f, 16, 23, 8, 5, 4));
		map.put(BodyZone.LEFT_ARM, new ZoneBoxSpec(BodyZone.LEFT_ARM, -(0.25f + armW * 0.5f + 0.01f), 1.09f, 0.0f, armW, 0.72f, 0.24f, 32, 48, armPxW, 12, 4));
		map.put(BodyZone.RIGHT_ARM, new ZoneBoxSpec(BodyZone.RIGHT_ARM, 0.25f + armW * 0.5f + 0.01f, 1.09f, 0.0f, armW, 0.72f, 0.24f, 40, 16, armPxW, 12, 4));
		map.put(BodyZone.LEFT_LEG, new ZoneBoxSpec(BodyZone.LEFT_LEG, -0.13f, 0.36f, 0.0f, 0.24f, 0.72f, 0.24f, 16, 48, 4, 12, 4));
		map.put(BodyZone.RIGHT_LEG, new ZoneBoxSpec(BodyZone.RIGHT_LEG, 0.13f, 0.36f, 0.0f, 0.24f, 0.72f, 0.24f, 0, 16, 4, 12, 4));
		return map;
	}

	private static Map<BodyZone, Matrix4f> buildZoneLocalTransforms(BodyViewPose pose, Map<BodyZone, ZoneBoxSpec> specs) {
		Map<BodyZone, Matrix4f> out = new EnumMap<>(BodyZone.class);
		for (BodyZone z : BodyZone.values()) {
			ZoneBoxSpec s = specs.get(z);
			Matrix4f m = new Matrix4f().translation(s.cx, s.cy, s.cz);
			if (pose.downed()) {
				if (z == BodyZone.HEAD) {
					m.rotateX((float) Math.toRadians(16.0f));
				} else if (z == BodyZone.LEFT_ARM || z == BodyZone.RIGHT_ARM) {
					m.rotateZ((float) Math.toRadians(z == BodyZone.LEFT_ARM ? 14.0f : -14.0f));
				}
			} else if (pose.limpMode() == 1 && z == BodyZone.LEFT_LEG) {
				m.rotateX((float) Math.toRadians(-14.0f)).translate(0.0f, 0.03f, -0.04f);
			} else if (pose.limpMode() == 2 && z == BodyZone.RIGHT_LEG) {
				m.rotateX((float) Math.toRadians(-14.0f)).translate(0.0f, 0.03f, -0.04f);
			} else if (pose.limpMode() == 3 && (z == BodyZone.LEFT_LEG || z == BodyZone.RIGHT_LEG)) {
				m.rotateX((float) Math.toRadians(-10.0f));
			}
			out.put(z, m);
		}
		return out;
	}

	private static Matrix4f buildBodySceneMatrix(BodyViewPose pose, Map<BodyZone, ZoneBoxSpec> specs) {
		float zoomT = Math.clamp(Float.isFinite(pose.zoomProgress01()) ? pose.zoomProgress01() : 0.0f, 0.0f, 1.0f);
		float scale = 1.0f + zoomT * 1.45f;
		float focusX = 0.0f;
		float focusY = BODY_CENTER_Y_M;
		float focusZ = 0.0f;
		if (pose.focusedZone() != null && zoomT > 1e-4f) {
			ZoneBoxSpec s = specs.get(pose.focusedZone());
			if (s != null) {
				focusX = s.cx * zoomT;
				focusY = BODY_CENTER_Y_M + (s.cy - BODY_CENTER_Y_M) * zoomT;
				focusZ = s.cz * zoomT;
			}
		}
		Quaternionf rot = buildViewRotation(pose.yawDeg(), pose.pitchDeg());
		return new Matrix4f()
			.scale(scale, scale, scale)
			.rotate(rot)
			.translate(-focusX, -focusY, -focusZ);
	}

	private static Quaternionf buildViewRotation(float yawDeg, float pitchDeg) {
		return new Quaternionf()
			.rotationX((float) Math.PI + (float) Math.toRadians(Math.clamp(Float.isFinite(pitchDeg) ? pitchDeg : 0.0f, -65.0f, 65.0f)))
			.rotateY((float) Math.PI + (float) Math.toRadians(Float.isFinite(yawDeg) ? yawDeg : 0.0f));
	}

	private static Matrix3f buildLightingNormalMat(float yawDeg, float pitchDeg) {
		return new Matrix3f().rotation(
			new Quaternionf()
				.rotationX((float) Math.toRadians(Math.clamp(Float.isFinite(pitchDeg) ? pitchDeg : 0.0f, -65.0f, 65.0f)))
				.rotateY((float) Math.PI + (float) Math.toRadians(Float.isFinite(yawDeg) ? yawDeg : 0.0f))
		);
	}

	private static void woundLocalSurfacePos(ZoneBoxSpec spec, WoundWireEntry w, Vector3f out) {
		float u = Math.clamp(Float.isFinite(w.surfaceU()) ? w.surfaceU() : 0.5f, 0.1f, 0.9f) - 0.5f;
		float v = Math.clamp(Float.isFinite(w.surfaceV()) ? w.surfaceV() : 0.5f, 0.1f, 0.9f) - 0.5f;
		float eps = 0.006f;
		// Side 0 = Front (-Z in body space -> +Z toward camera when yaw=0), 1 = Back (+Z), 2 = Left (+X), 3 = Right (-X)
		switch (w.surfaceSide() & 3) {
			case 0 -> out.set(u * spec.sx, v * spec.sy, -(spec.sz * 0.5f + eps));
			case 1 -> out.set(-u * spec.sx, v * spec.sy, spec.sz * 0.5f + eps);
			case 2 -> out.set(spec.sx * 0.5f + eps, v * spec.sy, u * spec.sz);
			default -> out.set(-(spec.sx * 0.5f + eps), v * spec.sy, -u * spec.sz);
		}
	}

	private static int computeZoneSkinTint(DetailedZoneEntry entry, boolean hovered, float timeS) {
		int base = 0xFFFFFFFF;
		if (entry != null) {
			if (entry.hp() <= 0.01f) {
				float pulse = 0.5f + 0.5f * (float) Math.sin(timeS * 4.5f);
				base = Pseudo3DUiToolkit.lerpArgb(0xFF423A3E, 0xFF6B282E, pulse);
			} else if (entry.baseMaxHp() > 0.0f) {
				float frac = Math.clamp(entry.hp() / entry.baseMaxHp(), 0.0f, 1.0f);
				if (frac < 0.75f) {
					base = Pseudo3DUiToolkit.lerpArgb(0xFFE07A74, 0xFFFFFFFF, frac / 0.75f);
				}
			}
		}
		if (hovered) {
			base = Pseudo3DUiToolkit.lerpArgb(base, 0xFFFFE4A8, 0.25f);
		}
		return base;
	}

	/**
	 * Draws stylized pixel-art wound effects directly on the body skin (crimson bleeds + drips,
	 * yellow fracture zig-zag, metallic shrapnel shard, charred burn mark) — zero generic icons.
	 */
	private static void emitDrawnWoundEffect(
		VertexConsumer vc,
		Matrix4f worldMat,
		ZoneBoxSpec spec,
		WoundWireEntry w,
		boolean hovered,
		float timeS,
		Vector3f tmp
	) {
		Vector3f center = new Vector3f();
		woundLocalSurfacePos(spec, w, center);
		Vector3f axisU = new Vector3f();
		Vector3f axisV = new Vector3f(0.0f, 1.0f, 0.0f);
		switch (w.surfaceSide() & 3) {
			case 0 -> axisU.set(1.0f, 0.0f, 0.0f);
			case 1 -> axisU.set(-1.0f, 0.0f, 0.0f);
			case 2 -> axisU.set(0.0f, 0.0f, 1.0f);
			default -> axisU.set(0.0f, 0.0f, -1.0f);
		}
		float sz = 0.036f + 0.022f * Math.clamp(w.severity01(), 0.0f, 1.0f);
		int baseCol = MedicalClientState.woundColorArgb(w.kind());
		if (hovered) {
			emitSurfacePatch(vc, worldMat, center, axisU, axisV, 0.0f, 0.0f, sz * 1.45f, sz * 1.45f, 0xBBFFE082, tmp);
		}
		switch (w.kind()) {
			case MedicalClientState.WOUND_LIGHT_BLEED -> {
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, 0.0f, 0.0f, sz * 0.9f, sz * 0.45f, 0xFFD92B36, tmp);
				float drip = ((timeS * 0.7f + w.woundId() * 0.3f) % 1.0f) * sz * 1.6f;
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, 0.0f, -drip, sz * 0.24f, sz * 0.55f, 0xCC9E121B, tmp);
			}
			case MedicalClientState.WOUND_HEAVY_BLEED -> {
				float pulse = 0.85f + 0.28f * (float) Math.sin(timeS * 7.0f + w.woundId());
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, 0.0f, 0.0f, sz * 1.25f * pulse, sz * 0.95f * pulse, 0xEEB80D18, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, -sz * 0.35f, -sz * 0.9f, sz * 0.26f, sz * 1.15f, 0xDD8C0810, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, sz * 0.30f, -sz * 1.1f, sz * 0.22f, sz * 1.35f, 0xCC70060C, tmp);
			}
			case MedicalClientState.WOUND_FRACTURE -> {
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, -sz * 0.35f, sz * 0.25f, sz * 0.55f, sz * 0.18f, 0xFFF5D050, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, sz * 0.30f, -sz * 0.20f, sz * 0.55f, sz * 0.18f, 0xFFF5D050, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, 0.0f, 0.0f, sz * 0.24f, sz * 0.55f, 0xFFD49228, tmp);
			}
			case MedicalClientState.WOUND_LODGED_SHRAPNEL -> {
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, 0.0f, 0.0f, sz * 0.95f, sz * 0.95f, 0xCC6B1218, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, 0.0f, 0.0f, sz * 0.55f, sz * 0.38f, 0xFFCCD6E0, tmp);
			}
			case MedicalClientState.WOUND_BURN -> {
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, 0.0f, 0.0f, sz * 1.2f, sz * 1.0f, 0xCC3B1E14, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, 0.0f, 0.0f, sz * 0.7f, sz * 0.6f, baseCol, tmp);
			}
			default -> emitSurfacePatch(vc, worldMat, center, axisU, axisV, 0.0f, 0.0f, sz, sz, baseCol, tmp);
		}
	}

	private static void emitSurfacePatch(
		VertexConsumer vc,
		Matrix4f worldMat,
		Vector3f c,
		Vector3f uAxis,
		Vector3f vAxis,
		float du,
		float dv,
		float halfW,
		float halfH,
		int argb,
		Vector3f pos
	) {
		float[][] corners = {{-halfW, -halfH}, {halfW, -halfH}, {halfW, halfH}, {-halfW, halfH}};
		for (float[] k : corners) {
			float cu = du + k[0];
			float cv = dv + k[1];
			pos.set(
				c.x + uAxis.x * cu + vAxis.x * cv,
				c.y + uAxis.y * cu + vAxis.y * cv,
				c.z + uAxis.z * cu + vAxis.z * cv
			);
			worldMat.transformPosition(pos);
			vc.addVertex(pos.x, pos.y, pos.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
		}
	}

	private static void emitSkinCuboid(
		VertexConsumer vc,
		Matrix4f worldMat,
		Matrix3f lightNorm,
		ZoneBoxSpec s,
		int tintArgb,
		Vector3f pos,
		Vector3f norm
	) {
		float hx = s.sx * 0.5f;
		float hy = s.sy * 0.5f;
		float hz = s.sz * 0.5f;
		float inv = 1.0f / 64.0f;
		int u = s.texU;
		int v = s.texV;
		int w = s.pxW;
		int h = s.pxH;
		int d = s.pxD;

		// Front (-Z)
		emitTexturedFace(vc, worldMat, lightNorm,
			-hx, -hy, -hz, hx, -hy, -hz, hx, hy, -hz, -hx, hy, -hz,
			0.0f, 0.0f, -1.0f, (u + d) * inv, (v + d + h) * inv, (u + d + w) * inv, (v + d) * inv, tintArgb, pos, norm);
		// Back (+Z)
		emitTexturedFace(vc, worldMat, lightNorm,
			hx, -hy, hz, -hx, -hy, hz, -hx, hy, hz, hx, hy, hz,
			0.0f, 0.0f, 1.0f, (u + d + w + d) * inv, (v + d + h) * inv, (u + d + w + d + w) * inv, (v + d) * inv, tintArgb, pos, norm);
		// Left (+X)
		emitTexturedFace(vc, worldMat, lightNorm,
			hx, -hy, -hz, hx, -hy, hz, hx, hy, hz, hx, hy, -hz,
			1.0f, 0.0f, 0.0f, (u + d + w) * inv, (v + d + h) * inv, (u + d + w + d) * inv, (v + d) * inv, tintArgb, pos, norm);
		// Right (-X)
		emitTexturedFace(vc, worldMat, lightNorm,
			-hx, -hy, hz, -hx, -hy, -hz, -hx, hy, -hz, -hx, hy, hz,
			-1.0f, 0.0f, 0.0f, u * inv, (v + d + h) * inv, (u + d) * inv, (v + d) * inv, tintArgb, pos, norm);
		// Top (+Y)
		emitTexturedFace(vc, worldMat, lightNorm,
			-hx, hy, -hz, hx, hy, -hz, hx, hy, hz, -hx, hy, hz,
			0.0f, 1.0f, 0.0f, (u + d) * inv, (v + d) * inv, (u + d + w) * inv, v * inv, tintArgb, pos, norm);
		// Bottom (-Y)
		emitTexturedFace(vc, worldMat, lightNorm,
			-hx, -hy, hz, hx, -hy, hz, hx, -hy, -hz, -hx, -hy, -hz,
			0.0f, -1.0f, 0.0f, (u + d + w) * inv, (v + d) * inv, (u + d + w + w) * inv, v * inv, tintArgb, pos, norm);
	}

	private static void emitTexturedFace(
		VertexConsumer vc,
		Matrix4f worldMat,
		Matrix3f lightNorm,
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		float x2, float y2, float z2,
		float x3, float y3, float z3,
		float nx, float ny, float nz,
		float u0, float v0, float u1, float v1,
		int tintArgb,
		Vector3f pos,
		Vector3f norm
	) {
		lightNorm.transform(norm.set(nx, ny, nz)).normalize();
		int shaded = computeStudioShade(tintArgb, norm);
		worldMat.transformPosition(pos.set(x0, y0, z0));
		vc.addVertex(pos.x, pos.y, pos.z, shaded, u0, v0, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
		worldMat.transformPosition(pos.set(x1, y1, z1));
		vc.addVertex(pos.x, pos.y, pos.z, shaded, u1, v0, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
		worldMat.transformPosition(pos.set(x2, y2, z2));
		vc.addVertex(pos.x, pos.y, pos.z, shaded, u1, v1, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
		worldMat.transformPosition(pos.set(x3, y3, z3));
		vc.addVertex(pos.x, pos.y, pos.z, shaded, u0, v1, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
	}

	private static void emitGeoModel(
		PoseStack.Pose pose,
		VertexConsumer vc,
		GeoModel geo,
		Map<String, Matrix4f> boneMats,
		Matrix4f localTransform,
		Matrix3f lightNorm
	) {
		Matrix4f worldMat = new Matrix4f();
		Vector3f pos = new Vector3f();
		Vector3f norm = new Vector3f();
		for (GeoBone bone : geo.bones()) {
			Matrix4f bm = boneMats.get(bone.name());
			if (bm == null || bone.quads().isEmpty()) {
				continue;
			}
			worldMat.set(pose.pose()).mul(localTransform).mul(bm);
			for (BakedQuad q : bone.quads()) {
				lightNorm.transform(norm.set(q.nx(), q.ny(), q.nz())).normalize();
				int shaded = computeStudioShade(0xFFFFFFFF, norm);
				for (BakedVertex v : q.vertices()) {
					worldMat.transformPosition(pos.set(v.x(), v.y(), v.z()));
					vc.addVertex(pos.x, pos.y, pos.z, shaded, v.u(), v.v(), OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
				}
			}
		}
	}

	private static int computeStudioShade(int baseTintArgb, Vector3f viewNorm) {
		float key = Math.max(0.0f, viewNorm.dot(KEY_LIGHT)) * 0.42f;
		float fill = Math.max(0.0f, viewNorm.dot(FILL_LIGHT)) * 0.22f;
		float rim = (float) Math.pow(Math.max(0.0f, 1.0f - Math.abs(viewNorm.z)), 2.0) * 0.12f;
		float intensity = Math.clamp(0.56f + key + fill + rim, 0.46f, 1.15f);
		return Pseudo3DUiToolkit.scaleRgb(baseTintArgb, intensity);
	}

	private static RenderType solidType(Identifier tex) {
		return SOLID_TYPES.computeIfAbsent(tex, id -> RenderType.create(
			"sector0_medical_pip_solid",
			RenderSetup.builder(stage -> {
				if (solidPipeline == null) {
					solidPipeline = RenderPipelines.entity(new RenderPipelines.EntityParameters(MED_SOLID_VARIANT, null));
				}
				return solidPipeline;
			}).withTexture("Sampler0", id).useLightmap().useOverlay().createRenderSetup()
		));
	}

	private static RenderType overlayType(Identifier tex) {
		return OVERLAY_TYPES.computeIfAbsent(tex, id -> RenderType.create(
			"sector0_medical_pip_overlay",
			RenderSetup.builder(stage -> {
				if (overlayPipeline == null) {
					overlayPipeline = RenderPipelines.entity(new RenderPipelines.EntityParameters(MED_OVERLAY_VARIANT, null));
				}
				return overlayPipeline;
			}).withTexture("Sampler0", id).useLightmap().useOverlay().createRenderSetup()
		));
	}
}
