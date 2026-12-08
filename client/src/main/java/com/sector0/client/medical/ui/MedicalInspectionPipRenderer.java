package com.sector0.client.medical.ui;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.renderpearl.api.pipeline.BlendFunction;
import com.mojang.renderpearl.api.pipeline.ColorTargetState;
import com.mojang.renderpearl.api.pipeline.CompareOp;
import com.mojang.renderpearl.api.pipeline.DepthStencilState;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.hud.XRayProjection;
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
import net.minecraft.client.resources.DefaultPlayerSkin;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.entity.player.PlayerModelType;
import net.minecraft.world.entity.player.PlayerSkin;
import org.joml.Matrix3f;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Hardware-accelerated RenderPearl 3D Picture-in-Picture renderer for:
 * <ol>
 *   <li>Armor-less front-facing 64x64 player skin inspection &amp; smooth isolated single-limb mode.</li>
 *   <li>Live 3D wound-anchored treatment visuals (progressive 3D bandage coils &amp; orbiting roll,
 *       peeling plaster, CAT tourniquet windlass, splint straps, CMS shrapnel extraction).</li>
 *   <li>Foreground 3D cursor-dragged medical items with 2-axis damped pendulum sway.</li>
 *   <li>Tank-XRay-style translucent 3D Fresnel body hologram for the top-left injured HUD.</li>
 *   <li>Standalone 3D blister pack &amp; syringe dosage views.</li>
 * </ol>
 */
public final class MedicalInspectionPipRenderer
	extends PictureInPictureRenderer<MedicalInspectionPipRenderer.MedicalPipState> {

	public static final float MIN_WOUND_HITBOX_PX = 16.0f;
	public static final Identifier RAGDOLL_NPC_SKIN_TEXTURE = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID, "textures/entity/ragdoll_soldier_skin.png"
	);
	private static final float BODY_HEIGHT_M = 1.88f;
	private static final float BODY_CENTER_Y_M = 0.94f;
	private static final float TARGET_BODY_HEIGHT_FRAC = 0.78f;

	private static final Vector3f KEY_LIGHT = new Vector3f(-0.40f, 0.65f, 0.64f).normalize();
	private static final Vector3f FILL_LIGHT = new Vector3f(0.60f, 0.25f, 0.76f).normalize();

	// Outward CCW unit-cube corners & normals matching VehicleXRayPipRenderer (visible under backface culling).
	private static final float[][] UNIT_FACE_NORMALS = {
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
	private static final ConcurrentHashMap<String, float[]> ITEM_METRICS_CACHE = new ConcurrentHashMap<>();
	private final Map<BodyZone, WoundWireEntry> lastZoneWoundAnchor = new EnumMap<>(BodyZone.class);
	private Identifier lastAnchorSkinTex;

	/** Atomic skin texture + arm-width binding so slim skins can never render with wide-arm UVs. */
	public record ResolvedSkin(Identifier texture, boolean slim) {
		public ResolvedSkin {
			Objects.requireNonNull(texture, "texture");
		}
	}

	public static ResolvedSkin defaultPlayerSkin() {
		return fromPlayerSkin(DefaultPlayerSkin.getDefaultSkin());
	}

	public static ResolvedSkin fromPlayerSkin(PlayerSkin skin) {
		PlayerSkin effective = skin != null ? skin : DefaultPlayerSkin.getDefaultSkin();
		Identifier tex = (effective.body() != null && effective.body().texturePath() != null)
			? effective.body().texturePath()
			: DefaultPlayerSkin.getDefaultTexture();
		return new ResolvedSkin(tex, effective.model() == PlayerModelType.SLIM);
	}

	public static ResolvedSkin resolveSkinForTarget(int targetKind, PlayerSkin playerSkinOrNull) {
		if (targetKind == MedicalClientState.TARGET_RAGDOLL_NPC) {
			return new ResolvedSkin(RAGDOLL_NPC_SKIN_TEXTURE, false);
		}
		return fromPlayerSkin(playerSkinOrNull);
	}

	public record BodyViewPose(
		float yawDeg,
		float pitchDeg,
		BodyZone focusedZone,
		float zoomProgress01,
		boolean slimArms,
		int limpMode,
		boolean downed,
		boolean xrayHudMode
	) {
		public BodyViewPose(
			float yawDeg,
			float pitchDeg,
			BodyZone focusedZone,
			float zoomProgress01,
			boolean slimArms,
			int limpMode,
			boolean downed
		) {
			this(yawDeg, pitchDeg, focusedZone, zoomProgress01, slimArms, limpMode, downed, false);
		}
	}

	public record DraggedMedicalPose(
		String itemId,
		float screenX,
		float screenY,
		float scale,
		float pendulumRollDeg,
		float pendulumPitchDeg,
		int blisterMask
	) {
		public DraggedMedicalPose(
			String itemId,
			float screenX,
			float screenY,
			float scale,
			float pendulumRollDeg,
			float pendulumPitchDeg
		) {
			this(itemId, screenX, screenY, scale, pendulumRollDeg, pendulumPitchDeg, -1);
		}
	}

	public record MedicalPipState(
		BodyViewPose bodyPose,
		Identifier skinTextureId,
		List<DetailedZoneEntry> zones,
		BodyZone hoveredZone,
		int hoveredWoundId,
		String activeToolItemId,
		float toolProgress01,
		int activeWoundId,
		float toolAngleRad,
		DraggedMedicalPose draggedItem,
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
				bodyPose, skinTextureId, zones, hoveredZone, hoveredWoundId,
				activeToolItemId, toolProgress01, 0, 0.0f, null,
				standaloneItemId, standaloneMotions, animTimeS,
				x0, y0, x1, y1, scale, scissorArea
			);
		}

		public MedicalPipState(
			BodyViewPose bodyPose,
			Identifier skinTextureId,
			List<DetailedZoneEntry> zones,
			BodyZone hoveredZone,
			int hoveredWoundId,
			String activeToolItemId,
			float toolProgress01,
			int activeWoundId,
			float toolAngleRad,
			DraggedMedicalPose draggedItem,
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
				activeWoundId, toolAngleRad, draggedItem,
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
		int sideVOffset,
		int pxW,
		int pxH,
		int pxD,
		boolean emitTop,
		boolean emitBottom
	) {
		ZoneBoxSpec(
			BodyZone zone,
			float cx,
			float cy,
			float cz,
			float sx,
			float sy,
			float sz,
			int texU,
			int texV,
			int sideVOffset,
			int pxW,
			int pxH,
			int pxD
		) {
			this(zone, cx, cy, cz, sx, sy, sz, texU, texV, sideVOffset, pxW, pxH, pxD, true, true);
		}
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

	public static float computeXRayHudPipScale(int viewportH) {
		return (0.86f * Math.max(1, viewportH)) / BODY_HEIGHT_M;
	}

	public static float computeStandaloneItemScale(GeoModel geo, int viewportH) {
		return computeStandaloneItemScale(geo, MedicalAssetRegistry.MEDICAL_UNITS_PER_METER, 0.0f, 0.0f, viewportH, viewportH);
	}

	public static float computeStandaloneItemScale(
		GeoModel geo,
		float unitsPerMeter,
		float yawDeg,
		float pitchDeg,
		int viewportW,
		int viewportH
	) {
		if (geo == null) {
			return Math.max(1, viewportH) * 2.0f;
		}
		Quaternionf rot = buildViewRotation(yawDeg, pitchDeg);
		Map<String, Matrix4f> restBones = EquipmentWorldRenderer.resolveEquipmentBones(geo, unitsPerMeter, Map.of());
		Matrix4f rotMat = new Matrix4f().rotate(rot);
		Matrix4f m = new Matrix4f();
		Vector3f tmp = new Vector3f();
		float minX = Float.POSITIVE_INFINITY;
		float maxX = Float.NEGATIVE_INFINITY;
		float minY = Float.POSITIVE_INFINITY;
		float maxY = Float.NEGATIVE_INFINITY;
		for (GeoBone bone : geo.bones()) {
			Matrix4f bm = restBones.get(bone.name());
			if (bm == null || bone.quads().isEmpty()) {
				continue;
			}
			m.set(rotMat).mul(bm);
			for (BakedQuad q : bone.quads()) {
				for (BakedVertex v : q.vertices()) {
					m.transformPosition(tmp.set(v.x(), v.y(), v.z()));
					minX = Math.min(minX, tmp.x);
					maxX = Math.max(maxX, tmp.x);
					minY = Math.min(minY, tmp.y);
					maxY = Math.max(maxY, tmp.y);
				}
			}
		}
		float spanX = (Float.isFinite(minX) && maxX > minX) ? (maxX - minX) : 0.24f;
		float spanY = (Float.isFinite(minY) && maxY > minY) ? (maxY - minY) : 0.24f;
		float scaleX = (0.80f * Math.max(1, viewportW)) / Math.max(0.06f, spanX);
		float scaleY = (0.78f * Math.max(1, viewportH)) / Math.max(0.06f, spanY);
		return Math.min(scaleX, scaleY);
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
		if (pose.xrayHudMode()) {
			renderXRayHudHologram(state, pose, whiteTex, poseStack, collector);
			return;
		}

		Identifier skinTex;
		boolean effectiveSlim;
		if (state.skinTextureId() != null) {
			skinTex = state.skinTextureId();
			effectiveSlim = pose.slimArms();
		} else {
			ResolvedSkin fallback = defaultPlayerSkin();
			skinTex = fallback.texture();
			effectiveSlim = fallback.slim();
		}
		Map<BodyZone, ZoneBoxSpec> specs = buildZoneSpecs(effectiveSlim);
		float isoT = isolatedEase(pose);
		Map<BodyZone, Matrix4f> zoneMats = buildZoneLocalTransforms(pose, specs, isoT);
		Matrix4f sceneMat = buildBodySceneMatrix(pose, specs);
		Matrix3f lightNorm = buildLightingNormalMat(pose.yawDeg(), pose.pitchDeg());
		boolean isolateHideOthers = pose.focusedZone() != null && isoT >= 0.88f;

		if (!Objects.equals(lastAnchorSkinTex, skinTex)) {
			lastZoneWoundAnchor.clear();
			lastAnchorSkinTex = skinTex;
		}
		for (DetailedZoneEntry entry : state.zones()) {
			if (!entry.wounds().isEmpty()) {
				lastZoneWoundAnchor.put(entry.zone(), entry.wounds().getFirst());
			} else if (entry.dressingsMask() == 0) {
				lastZoneWoundAnchor.remove(entry.zone());
			}
		}

		poseStack.pushPose();
		poseStack.mulPose(sceneMat);

		// Order 0: Solid 100% opaque armor-less 64x64 player skin geometry (outward CCW winding!).
		collector.order(0).submitCustomGeometry(poseStack, solidType(skinTex), (p, vc) -> {
			Matrix4f worldMat = new Matrix4f();
			Vector3f pos = new Vector3f();
			Vector3f norm = new Vector3f();
			for (BodyZone z : BodyZone.values()) {
				if (isolateHideOthers && z != pose.focusedZone()) {
					continue;
				}
				ZoneBoxSpec spec = specs.get(z);
				Matrix4f zm = zoneMats.get(z);
				DetailedZoneEntry entry = MedicalClientState.findZone(state.zones(), z);
				int zoneTint = computeZoneSkinTint(entry, z == state.hoveredZone(), state.animTimeS());
				if (pose.focusedZone() != null && z != pose.focusedZone() && isoT > 0.01f) {
					float fade = Math.clamp(1.0f - isoT / 0.88f, 0.0f, 1.0f);
					zoneTint = Pseudo3DUiToolkit.applyAlpha(zoneTint, fade);
				}
				worldMat.set(p.pose()).mul(zm);
				emitSkinCuboid(vc, worldMat, lightNorm, spec, zoneTint, pos, norm);
			}
		});

		// Order 1: Full 2nd-layer skin overlays (hat, jacket, sleeves, pants) + drawn pixel-art wound effects.
		final boolean overlaySlim = effectiveSlim;
		collector.order(1).submitCustomGeometry(poseStack, overlayType(skinTex), (p, vc) -> {
			Matrix4f worldMat = new Matrix4f();
			Vector3f pos = new Vector3f();
			Vector3f norm = new Vector3f();
			for (BodyZone z : BodyZone.values()) {
				if (isolateHideOthers && z != pose.focusedZone()) {
					continue;
				}
				ZoneBoxSpec base = specs.get(z);
				Matrix4f zm = zoneMats.get(z);
				if (base == null || zm == null) {
					continue;
				}
				ZoneBoxSpec layerSpec = buildOverlayZoneSpec(base, overlaySlim);
				DetailedZoneEntry entry = MedicalClientState.findZone(state.zones(), z);
				int tint = computeZoneSkinTint(entry, z == state.hoveredZone(), state.animTimeS());
				if (pose.focusedZone() != null && z != pose.focusedZone() && isoT > 0.01f) {
					float fade = Math.clamp(1.0f - isoT / 0.88f, 0.0f, 1.0f);
					tint = Pseudo3DUiToolkit.applyAlpha(tint, fade);
				}
				worldMat.set(p.pose()).mul(zm);
				float yShift = layerSpec.cy - base.cy;
				if (Math.abs(yShift) > 1e-5f) {
					worldMat.translate(0.0f, yShift, 0.0f);
				}
				emitSkinCuboid(vc, worldMat, lightNorm, layerSpec, tint, pos, norm);
			}
		});

		collector.order(1).submitCustomGeometry(poseStack, overlayType(whiteTex), (p, vc) -> {
			Matrix4f worldMat = new Matrix4f();
			Vector3f pos = new Vector3f();
			for (DetailedZoneEntry entry : state.zones()) {
				if (isolateHideOthers && entry.zone() != pose.focusedZone()) {
					continue;
				}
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

		// Order 2: Persistent 3D dressings (plaster, bandage, tourniquet, splint, tamponade, shrapnel).
		MedicalAssetRegistry medReg = Sector0ClientMod.medicalAssetRegistry();
		for (DetailedZoneEntry entry : state.zones()) {
			if (isolateHideOthers && entry.zone() != pose.focusedZone()) {
				continue;
			}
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
			WoundWireEntry dressingAnchor = !entry.wounds().isEmpty()
				? entry.wounds().getFirst()
				: lastZoneWoundAnchor.get(entry.zone());
			submitDressingOverlayIfSet(collector, poseStack, medReg, mask, MedicalClientState.DRESS_PLASTER, MedicalAssetRegistry.OVERLAY_PLASTER, spec, zm, lightNorm, dressingAnchor);
			submitDressingOverlayIfSet(collector, poseStack, medReg, mask, MedicalClientState.DRESS_BANDAGE, MedicalAssetRegistry.OVERLAY_BANDAGE, spec, zm, lightNorm, dressingAnchor);
			submitDressingOverlayIfSet(collector, poseStack, medReg, mask, MedicalClientState.DRESS_TOURNIQUET, MedicalAssetRegistry.OVERLAY_TOURNIQUET, spec, zm, lightNorm, dressingAnchor);
			submitDressingOverlayIfSet(collector, poseStack, medReg, mask, MedicalClientState.DRESS_SPLINT, MedicalAssetRegistry.OVERLAY_SPLINT, spec, zm, lightNorm, dressingAnchor);
			submitDressingOverlayIfSet(collector, poseStack, medReg, mask, MedicalClientState.DRESS_TAMPONADE, MedicalAssetRegistry.OVERLAY_TAMPONADE, spec, zm, lightNorm, dressingAnchor);
			if (hasShrapnel) {
				boolean extractingThis = MedicalAssetRegistry.ID_CMS_KIT.equals(state.activeToolItemId())
					&& entry.zone() == pose.focusedZone();
				float pullOut = extractingThis ? Math.clamp(state.toolProgress01(), 0.0f, 1.0f) * 0.14f : 0.0f;
				Matrix4f shrapMat = new Matrix4f(zm).translate(0.0f, 0.0f, -pullOut);
				submitOverlayModel(collector, poseStack, medReg, MedicalAssetRegistry.OVERLAY_SHRAPNEL, spec, shrapMat, lightNorm, dressingAnchor);
			}
		}

		// Order 3: Real-time wound-anchored 3D treatment visuals on the isolated limb!
		if (state.activeToolItemId() != null && pose.focusedZone() != null) {
			renderActiveWoundTreatment3D(state, pose, specs, zoneMats, medReg, whiteTex, lightNorm, poseStack, collector);
		}

		poseStack.popPose();

		// Order 4: Foreground 3D cursor-dragged medical item with 2-axis damped pendulum sway!
		if (state.draggedItem() != null) {
			renderDraggedMedicalItem3D(state, medReg, poseStack, collector);
		}
	}

	/**
	 * Renders a War Thunder / Sector-0 Tank-XRay-style translucent 3D Fresnel humanoid hologram:
	 * glowing solid internal cores + rim outlines on injured zones inside a translucent slate-cyan body shell.
	 */
	private void renderXRayHudHologram(
		MedicalPipState state,
		BodyViewPose pose,
		Identifier whiteTex,
		PoseStack poseStack,
		SubmitNodeCollector collector
	) {
		Map<BodyZone, ZoneBoxSpec> specs = buildZoneSpecs(pose.slimArms());
		Map<BodyZone, Matrix4f> zoneMats = buildZoneLocalTransforms(pose, specs, 0.0f);
		Quaternionf rot = buildViewRotation(pose.yawDeg(), pose.pitchDeg());
		Matrix3f lightNorm = buildLightingNormalMat(pose.yawDeg(), pose.pitchDeg());
		Matrix4f sceneMat = new Matrix4f().rotate(rot).translate(0.0f, -BODY_CENTER_Y_M, 0.0f);

		poseStack.pushPose();
		poseStack.mulPose(sceneMat);

		// Order 0: Solid glowing internal damage cores inside injured/damaged/wounded zones (depth-writing).
		collector.order(0).submitCustomGeometry(poseStack, solidType(whiteTex), (p, vc) -> {
			Matrix4f mat = new Matrix4f();
			Vector3f pos = new Vector3f();
			Vector3f norm = new Vector3f();
			for (BodyZone z : BodyZone.values()) {
				DetailedZoneEntry entry = MedicalClientState.findZone(state.zones(), z);
				if (!isZoneInjured(entry)) {
					continue;
				}
				ZoneBoxSpec s = specs.get(z);
				Matrix4f zm = zoneMats.get(z);
				int coreCol = computeXRayCoreColor(entry, state.animTimeS());
				mat.set(p.pose()).mul(zm).scale(s.sx * 0.78f, s.sy * 0.84f, s.sz * 0.78f);
				emitUnitBoxShaded(vc, mat, lightNorm, coreCol, false, pos, norm);
			}
		});

		// Order 1: Inverted-hull silhouette rim (crisp dark-cyan frame on healthy parts + bright glowing rim on wounded!).
		collector.order(1).submitCustomGeometry(poseStack, overlayType(whiteTex), (p, vc) -> {
			Matrix4f mat = new Matrix4f();
			Vector3f pos = new Vector3f();
			Vector3f norm = new Vector3f();
			for (BodyZone z : BodyZone.values()) {
				DetailedZoneEntry entry = MedicalClientState.findZone(state.zones(), z);
				int rimCol = entry != null ? computeXRayOutlineColor(entry) : 0;
				boolean healthyRim = rimCol == 0;
				int finalRim = healthyRim ? 0x99345A6E : rimCol;
				float pad = healthyRim ? 0.024f : 0.042f;
				ZoneBoxSpec s = specs.get(z);
				Matrix4f zm = zoneMats.get(z);
				mat.set(p.pose()).mul(zm).scale(s.sx + pad, s.sy + pad, s.sz + pad);
				emitUnitBoxShaded(vc, mat, lightNorm, finalRim, true, pos, norm);
			}
		});

		// Order 2: Translucent Fresnel exterior hologram shell for all 7 zones (tank X-Ray glass feel).
		collector.order(2).submitCustomGeometry(poseStack, overlayType(whiteTex), (p, vc) -> {
			Matrix4f mat = new Matrix4f();
			Vector3f pos = new Vector3f();
			Vector3f norm = new Vector3f();
			for (BodyZone z : BodyZone.values()) {
				DetailedZoneEntry entry = MedicalClientState.findZone(state.zones(), z);
				ZoneBoxSpec s = specs.get(z);
				Matrix4f zm = zoneMats.get(z);
				boolean injured = isZoneInjured(entry);
				int shellTint = injured
					? Pseudo3DUiToolkit.lerpArgb(0xFF8CC4DC, computeXRayCoreColor(entry, state.animTimeS()), 0.40f)
					: 0xFF7CB4CC;
				float baseAlpha = injured ? 0.42f : 0.34f;
				mat.set(p.pose()).mul(zm).scale(s.sx, s.sy, s.sz);
				emitUnitBoxFresnel(vc, mat, lightNorm, shellTint, baseAlpha, pos, norm);
			}
		});

		poseStack.popPose();
	}

	private void renderActiveWoundTreatment3D(
		MedicalPipState state,
		BodyViewPose pose,
		Map<BodyZone, ZoneBoxSpec> specs,
		Map<BodyZone, Matrix4f> zoneMats,
		MedicalAssetRegistry medReg,
		Identifier whiteTex,
		Matrix3f lightNorm,
		PoseStack poseStack,
		SubmitNodeCollector collector
	) {
		ZoneBoxSpec spec = specs.get(pose.focusedZone());
		Matrix4f zm = zoneMats.get(pose.focusedZone());
		if (spec == null || zm == null) {
			return;
		}
		DetailedZoneEntry zoneEntry = MedicalClientState.findZone(state.zones(), pose.focusedZone());
		WoundWireEntry targetWound = resolveActiveWound(zoneEntry, state.activeWoundId());
		Vector3f woundLocal = new Vector3f(0.0f, 0.0f, -(spec.sz * 0.5f + 0.008f));
		Vector3f woundNorm = new Vector3f(0.0f, 0.0f, -1.0f);
		if (targetWound != null) {
			woundLocalSurfacePos(spec, targetWound, woundLocal);
			woundLocalNormal(spec.zone, targetWound, woundNorm);
		}
		float woundY = Math.clamp(woundLocal.y, -spec.sy * 0.38f, spec.sy * 0.38f);
		float prog = Math.clamp(Float.isFinite(state.toolProgress01()) ? state.toolProgress01() : 0.0f, 0.0f, 1.0f);
		String toolId = state.activeToolItemId();
		MedicalModelAssets toolAssets = medReg.tryGetByItemId(toolId).orElse(null);

		// Progressive 3D physical wrap / strap / peel layers directly anchored around the wound!
		if (MedicalAssetRegistry.ID_ASEPTIC_BANDAGE.equals(toolId)) {
			float angle = Float.isFinite(state.toolAngleRad()) ? state.toolAngleRad() : (prog * (float) (Math.PI * 6.0));
			float radX = spec.sx * 0.5f + 0.011f;
			float radZ = spec.sz * 0.5f + 0.011f;
			float rollX = (float) Math.cos(angle) * (radX + 0.095f);
			float rollZ = (float) Math.sin(angle) * (radZ + 0.095f);
			float rollY = woundY + (float) Math.sin(angle * 0.5f) * 0.025f;

			// Emit progressive 3D gauze wrap coils around the limb at exact wound height + taut gauze ribbon to the roll!
			collector.order(2).submitCustomGeometry(poseStack, solidType(whiteTex), (p, vc) -> {
				Matrix4f limbBase = new Matrix4f(p.pose()).mul(zm);
				Vector3f tmpPos = new Vector3f();
				Vector3f tmpNorm = new Vector3f();
				int totalCoils = 7;
				float visibleCoils = Math.max(0.35f, prog * totalCoils);
				int fullCoils = (int) Math.ceil(visibleCoils);
				for (int c = 0; c < fullCoils; c++) {
					float coilFrac = Math.clamp(visibleCoils - c, 0.0f, 1.0f);
					float offsetY = (c - (totalCoils - 1) * 0.5f) * 0.022f;
					float bandY = Math.clamp(woundY + offsetY, -spec.sy * 0.44f, spec.sy * 0.44f);
					float inflate = 0.008f + (c % 2) * 0.003f;
					float bandH = 0.024f * (0.55f + 0.45f * coilFrac);
					int gauzeCol = (c % 2 == 0) ? 0xFFEAE5D8 : 0xFFDDD6C6;
					Matrix4f coilMat = new Matrix4f(limbBase)
						.translate(0.0f, bandY, 0.0f)
						.scale(spec.sx + inflate * 2.0f, bandH, spec.sz + inflate * 2.0f);
					emitUnitBoxShaded(vc, coilMat, lightNorm, gauzeCol, false, tmpPos, tmpNorm);
				}

				// Taut gauze tail ribbon stretching from the limb tangent right into the orbiting 3D bandage roll!
				float tangX = Math.clamp((float) Math.cos(angle) * radX, -radX, radX);
				float tangZ = Math.clamp((float) Math.sin(angle) * radZ, -radZ, radZ);
				float midX = (tangX + rollX) * 0.5f;
				float midY = (woundY + rollY) * 0.5f;
				float midZ = (tangZ + rollZ) * 0.5f;
				float dx = rollX - tangX;
				float dz = rollZ - tangZ;
				float len = Math.max(0.02f, (float) Math.hypot(dx, dz));
				float yawRibbon = (float) Math.atan2(dx, dz);
				Matrix4f ribbonMat = new Matrix4f(limbBase)
					.translate(midX, midY, midZ)
					.rotateY(yawRibbon)
					.scale(0.008f, 0.028f, len);
				emitUnitBoxShaded(vc, ribbonMat, lightNorm, 0xFFF2EDE0, false, tmpPos, tmpNorm);
			});

			// Orbiting 3D aseptic_bandage roll following cursor angle around the limb!
			if (toolAssets != null) {
				Matrix4f rollMat = new Matrix4f(zm)
					.translate(rollX, rollY, rollZ)
					.rotateY((float) (-angle + Math.PI * 0.5))
					.rotateZ((float) Math.toRadians(12.0f))
					.scale(0.48f);
				Map<String, Matrix4f> toolBones = EquipmentWorldRenderer.resolveEquipmentBones(
					toolAssets.geo(), toolAssets.unitsPerMeter(), Map.of()
				);
				collector.order(3).submitCustomGeometry(poseStack, solidType(toolAssets.textureId()), (p, vc) ->
					emitGeoModel(p, vc, toolAssets.geo(), toolBones, rollMat, lightNorm)
				);
			}
			return;
		}

		if (MedicalAssetRegistry.ID_FIELD_PLASTER.equals(toolId)) {
			// Real 3D rigged field_plaster peel-and-stick choreography oriented to exact wound surface normal!
			// Stage 1 (0.00..0.50): hover off wound while peel_wing_l & peel_wing_r visibly curl outward & pull off.
			// Stage 2 (0.50..0.86): backing wings gone; sterile pad_body straightens and glides flush onto the cut.
			// Stage 3 (0.86..1.00): gentle thumb-smoothing press flush onto the skin before committing stick.
			float peelPhase = Math.clamp(prog / 0.50f, 0.0f, 1.0f);
			float peelEase = Pseudo3DUiToolkit.easeOutCubic(peelPhase);
			float pressPhase = Math.clamp((prog - 0.50f) / 0.36f, 0.0f, 1.0f);
			float pressEase = pressPhase * pressPhase * (3.0f - 2.0f * pressPhase);
			float smoothPhase = Math.clamp((prog - 0.86f) / 0.14f, 0.0f, 1.0f);

			float distOut = 0.074f * (1.0f - pressEase) + 0.004f * (1.0f - smoothPhase);
			float approachTiltDeg = (22.0f - 6.0f * peelEase) * (1.0f - pressEase);
			float settleRockDeg = (float) Math.sin(smoothPhase * Math.PI * 2.0) * 3.8f * (1.0f - smoothPhase * 0.4f);

			Matrix4f baseMat = new Matrix4f(zm).translate(
				woundLocal.x + woundNorm.x * distOut,
				woundLocal.y + woundNorm.y * distOut,
				woundLocal.z + woundNorm.z * distOut
			);
			// Orient model's +Y (red-cross top face) along outward wound normal so adhesive -Y faces the skin!
			if (woundNorm.z < -0.5f) {
				baseMat.rotateX((float) (-Math.PI * 0.5));
			} else if (woundNorm.z > 0.5f) {
				baseMat.rotateX((float) (Math.PI * 0.5));
			} else if (woundNorm.x > 0.5f) {
				baseMat.rotateZ((float) (-Math.PI * 0.5));
			} else {
				baseMat.rotateZ((float) (Math.PI * 0.5));
			}
			// Natural slight diagonal orientation across the cut + approach tilt & smooth-down settle
			baseMat
				.rotateY((float) Math.toRadians(Math.abs(woundNorm.z) > 0.5f ? -14.0f : 14.0f))
				.rotateX((float) Math.toRadians(approachTiltDeg + settleRockDeg))
				.rotateZ((float) Math.toRadians(settleRockDeg * 0.65f));

			if (toolAssets != null) {
				float wingAngleRad = (float) Math.toRadians(145.0f * peelEase);
				float wingPullX = 1.55f * peelEase;
				float wingPullY = -1.05f * peelEase;
				float wingPullZ = 0.25f * peelEase;
				Map<String, BoneMotion> plasterMotions = Map.of(
					"pad_body", new BoneMotion(0.0f, 0.14f * peelEase * (1.0f - pressEase), 0.0f, (float) Math.toRadians(-3.5f * peelEase * (1.0f - pressEase)), 0.0f, 0.0f),
					"peel_wing_l", new BoneMotion(wingPullX, wingPullY, wingPullZ, 0.0f, 0.0f, wingAngleRad),
					"peel_wing_r", new BoneMotion(-wingPullX, wingPullY, wingPullZ, 0.0f, 0.0f, -wingAngleRad)
				);
				Map<String, Matrix4f> toolBones = EquipmentWorldRenderer.resolveEquipmentBones(
					toolAssets.geo(), toolAssets.unitsPerMeter(), plasterMotions
				);
				boolean hidePeeledWings = prog >= 0.52f;
				float plasterScale = (spec.sx >= 0.40f) ? 0.62f : 0.48f;
				Matrix4f geoMat = new Matrix4f(baseMat).scale(plasterScale);
				collector.order(3).submitCustomGeometry(poseStack, solidType(toolAssets.textureId()), (p, vc) ->
					emitGeoModelFiltered(p, vc, toolAssets.geo(), toolBones, geoMat, lightNorm, hidePeeledWings)
				);
			} else {
				collector.order(2).submitCustomGeometry(poseStack, solidType(whiteTex), (p, vc) -> {
					Matrix4f mat = new Matrix4f(p.pose()).mul(baseMat).scale(0.085f, 0.008f, 0.12f);
					emitUnitBoxShaded(vc, mat, lightNorm, 0xFFD9B68C, false, new Vector3f(), new Vector3f());
				});
			}
			return;
		}

		if (MedicalAssetRegistry.ID_TOURNIQUET_CAT.equals(toolId)) {
			float bandY = Math.clamp(woundY + 0.075f, -spec.sy * 0.42f, spec.sy * 0.42f);
			collector.order(2).submitCustomGeometry(poseStack, solidType(whiteTex), (p, vc) -> {
				Matrix4f limbBase = new Matrix4f(p.pose()).mul(zm);
				Vector3f tmpP = new Vector3f();
				Vector3f tmpN = new Vector3f();
				// Black CAT tactical strap encircling limb above wound
				Matrix4f strap = new Matrix4f(limbBase)
					.translate(0.0f, bandY, 0.0f)
					.scale(spec.sx + 0.022f, 0.044f, spec.sz + 0.022f);
				emitUnitBoxShaded(vc, strap, lightNorm, 0xFF202428, false, tmpP, tmpN);
				// Rotating red-tip windlass rod on front of strap
				Matrix4f windlass = new Matrix4f(limbBase)
					.translate(0.0f, bandY, -(spec.sz * 0.5f + 0.026f))
					.rotateZ(prog * (float) (Math.PI * 3.0))
					.scale(0.11f, 0.014f, 0.014f);
				emitUnitBoxShaded(vc, windlass, lightNorm, 0xFF8B9AA4, false, tmpP, tmpN);
			});
			return;
		}

		if (MedicalAssetRegistry.ID_ALU_SPLINT.equals(toolId)) {
			collector.order(2).submitCustomGeometry(poseStack, solidType(whiteTex), (p, vc) -> {
				Matrix4f limbBase = new Matrix4f(p.pose()).mul(zm);
				Vector3f tmpP = new Vector3f();
				Vector3f tmpN = new Vector3f();
				// Aluminum splint rail hugging outer side of limb
				Matrix4f rail = new Matrix4f(limbBase)
					.translate(spec.sx * 0.5f + 0.018f, 0.0f, 0.0f)
					.scale(0.022f, spec.sy * 0.78f, spec.sz * 0.76f);
				emitUnitBoxShaded(vc, rail, lightNorm, 0xFFB8C4CE, false, tmpP, tmpN);
				// 3 olive velcro straps tightening progressively with progress
				float[] strapYs = {-spec.sy * 0.24f, 0.0f, spec.sy * 0.24f};
				for (int i = 0; i < 3; i++) {
					float sProg = Math.clamp(prog * 3.0f - i, 0.0f, 1.0f);
					if (sProg <= 0.02f) {
						continue;
					}
					float tight = 0.022f + (1.0f - sProg) * 0.035f;
					Matrix4f strap = new Matrix4f(limbBase)
						.translate(0.008f, strapYs[i], 0.0f)
						.scale(spec.sx + 0.038f + tight, 0.032f, spec.sz + tight);
					emitUnitBoxShaded(vc, strap, lightNorm, 0xFF47573C, false, tmpP, tmpN);
				}
			});
			return;
		}

		// Default active tool (IFAK / CMS): clean animated 3D model hovering right beside the wound,
		// plus hemostatic gauze tamponade packing pad directly over heavy non-limb bleeds!
		if (MedicalAssetRegistry.ID_IFAK_MEDKIT.equals(toolId) && targetWound != null
			&& targetWound.kind() == MedicalClientState.WOUND_HEAVY_BLEED) {
			float pressOsc = 0.008f + 0.014f * (float) Math.abs(Math.sin(state.animTimeS() * 6.0f));
			collector.order(2).submitCustomGeometry(poseStack, solidType(whiteTex), (p, vc) -> {
				Matrix4f padMat = new Matrix4f(p.pose()).mul(zm).translate(
					woundLocal.x + woundNorm.x * (0.008f + pressOsc * (1.0f - prog * 0.65f)),
					woundLocal.y + woundNorm.y * (0.008f + pressOsc * (1.0f - prog * 0.65f)),
					woundLocal.z + woundNorm.z * (0.008f + pressOsc * (1.0f - prog * 0.65f))
				);
				int padCol = Pseudo3DUiToolkit.lerpArgb(0xFFF2ECE0, 0xFFB8242C, 0.25f + prog * 0.35f);
				padMat.scale(0.11f, 0.095f, 0.022f + prog * 0.012f);
				emitUnitBoxShaded(vc, padMat, lightNorm, padCol, false, new Vector3f(), new Vector3f());
			});
		}
		if (toolAssets != null) {
			float hoverY = woundY + (float) Math.cos(state.animTimeS() * 2.5f) * 0.012f;
			float pullOff = MedicalAssetRegistry.ID_CMS_KIT.equals(toolId) ? prog * 0.12f : 0.0f;
			Matrix4f toolMat = new Matrix4f(zm)
				.translate(spec.sx * 0.62f, hoverY, -(spec.sz * 0.65f + 0.09f + pullOff))
				.rotateY((float) Math.toRadians(28.0f - prog * 22.0f))
				.scale(0.52f);
			Map<String, Matrix4f> toolBones = EquipmentWorldRenderer.resolveEquipmentBones(
				toolAssets.geo(), toolAssets.unitsPerMeter(), Map.of()
			);
			collector.order(3).submitCustomGeometry(poseStack, solidType(toolAssets.textureId()), (p, vc) ->
				emitGeoModel(p, vc, toolAssets.geo(), toolBones, toolMat, lightNorm)
			);
		}
	}

	private void renderDraggedMedicalItem3D(
		MedicalPipState state,
		MedicalAssetRegistry medReg,
		PoseStack poseStack,
		SubmitNodeCollector collector
	) {
		DraggedMedicalPose dragged = state.draggedItem();
		if (dragged == null || dragged.itemId() == null) {
			return;
		}
		MedicalModelAssets assets = medReg.tryGetByItemId(dragged.itemId()).orElse(null);
		if (assets == null) {
			return;
		}
		int vpW = Math.max(1, state.x1() - state.x0());
		int vpH = Math.max(1, state.y1() - state.y0());
		float pipScale = Math.max(1.0f, state.scale());
		float cxScreen = state.x0() + vpW * 0.5f;
		float cyScreen = state.y0() + vpH * 0.5f;
		float xUnits = (dragged.screenX() - cxScreen) / pipScale;
		float yUnits = (dragged.screenY() - cyScreen) / pipScale;
		float zUnits = safeForegroundZ(1.15f, pipScale);

		float[] metrics = computeItemMetricsM(dragged.itemId(), assets);
		float maxSpan = Math.max(0.08f, metrics[3]);
		float desiredPx = Math.clamp(vpH * 0.17f, 44.0f, 84.0f) * Math.clamp(dragged.scale(), 0.20f, 1.45f);
		float itemScale = (desiredPx / pipScale) / maxSpan;

		float rollDeg = Math.clamp(Float.isFinite(dragged.pendulumRollDeg()) ? dragged.pendulumRollDeg() : 0.0f, -42.0f, 42.0f);
		float pitchDeg = Math.clamp(Float.isFinite(dragged.pendulumPitchDeg()) ? dragged.pendulumPitchDeg() : 0.0f, -42.0f, 42.0f);
		Quaternionf dragRot = new Quaternionf()
			.rotationX((float) Math.PI + (float) Math.toRadians(16.0f + pitchDeg))
			.rotateY((float) Math.PI + (float) Math.toRadians(-24.0f + rollDeg * 0.35f))
			.rotateZ((float) Math.toRadians(rollDeg));
		Matrix3f dragLight = new Matrix3f()
			.rotationX((float) (-Math.PI))
			.mul(new Matrix3f().rotation(dragRot));

		Map<String, BoneMotion> motions = (dragged.blisterMask() >= 0 && MedicalAssetRegistry.isBlisterItem(dragged.itemId()))
			? BlisterPackScreen.buildConsumedBlisterBoneMotions(dragged.itemId(), dragged.blisterMask())
			: Map.of();
		Map<String, Matrix4f> boneMats = EquipmentWorldRenderer.resolveEquipmentBones(
			assets.geo(), assets.unitsPerMeter(), motions
		);
		Matrix4f centerOffset = new Matrix4f().translation(-metrics[0], -metrics[1], -metrics[2]);

		poseStack.pushPose();
		poseStack.translate(xUnits, yUnits, zUnits);
		poseStack.scale(itemScale, itemScale, itemScale);
		poseStack.rotate(dragRot);
		collector.order(4).submitCustomGeometry(poseStack, solidType(assets.textureId()), (p, vc) ->
			emitGeoModelPass(p, vc, assets.geo(), boneMats, centerOffset, dragLight, false, PASS_OPAQUE)
		);
		if (hasTranslucentBones(assets.geo(), boneMats)) {
			collector.order(5).submitCustomGeometry(poseStack, overlayType(assets.textureId()), (p, vc) ->
				emitGeoModelPass(p, vc, assets.geo(), boneMats, centerOffset, dragLight, false, PASS_TRANSLUCENT)
			);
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
		float[] metrics = computeItemMetricsM(state.standaloneItemId(), assets);

		poseStack.pushPose();
		poseStack.rotate(rot);
		poseStack.translate(-metrics[0], -metrics[1], -metrics[2]);
		collector.order(0).submitCustomGeometry(poseStack, solidType(assets.textureId()), (p, vc) ->
			emitGeoModelPass(p, vc, assets.geo(), boneMats, new Matrix4f(), lightNorm, false, PASS_OPAQUE)
		);
		if (hasTranslucentBones(assets.geo(), boneMats)) {
			collector.order(1).submitCustomGeometry(poseStack, overlayType(assets.textureId()), (p, vc) ->
				emitGeoModelPass(p, vc, assets.geo(), boneMats, new Matrix4f(), lightNorm, false, PASS_TRANSLUCENT)
			);
		}
		poseStack.popPose();
	}

	private static boolean hasTranslucentBones(GeoModel geo, Map<String, Matrix4f> boneMats) {
		for (GeoBone bone : geo.bones()) {
			if (MedicalAssetRegistry.isTranslucentMedicalBone(bone.name())
				&& boneMats.containsKey(bone.name())
				&& !bone.quads().isEmpty()) {
				return true;
			}
		}
		return false;
	}

	private static float[] computeItemMetricsM(String itemId, MedicalModelAssets assets) {
		return ITEM_METRICS_CACHE.computeIfAbsent(itemId, k -> {
			Map<String, Matrix4f> restBones = EquipmentWorldRenderer.resolveEquipmentBones(
				assets.geo(), assets.unitsPerMeter(), Map.of()
			);
			Vector3f tmp = new Vector3f();
			float minX = Float.POSITIVE_INFINITY, maxX = Float.NEGATIVE_INFINITY;
			float minY = Float.POSITIVE_INFINITY, maxY = Float.NEGATIVE_INFINITY;
			float minZ = Float.POSITIVE_INFINITY, maxZ = Float.NEGATIVE_INFINITY;
			for (GeoBone bone : assets.geo().bones()) {
				Matrix4f bm = restBones.get(bone.name());
				if (bm == null) {
					continue;
				}
				for (BakedQuad q : bone.quads()) {
					for (BakedVertex v : q.vertices()) {
						bm.transformPosition(tmp.set(v.x(), v.y(), v.z()));
						minX = Math.min(minX, tmp.x);
						maxX = Math.max(maxX, tmp.x);
						minY = Math.min(minY, tmp.y);
						maxY = Math.max(maxY, tmp.y);
						minZ = Math.min(minZ, tmp.z);
						maxZ = Math.max(maxZ, tmp.z);
					}
				}
			}
			if (!Float.isFinite(minX)) {
				return new float[] {0.0f, 0.12f, 0.0f, 0.24f};
			}
			float span = Math.max(maxX - minX, Math.max(maxY - minY, maxZ - minZ));
			return new float[] {
				(minX + maxX) * 0.5f,
				(minY + maxY) * 0.5f,
				(minZ + maxZ) * 0.5f,
				Math.max(0.08f, span)
			};
		});
	}

	private static float safeForegroundZ(float desiredFrontM, float basePipScale) {
		Minecraft mc = Minecraft.getInstance();
		int guiScale = (mc != null && mc.getWindow() != null) ? Math.max(1, mc.getWindow().getGuiScale()) : 1;
		float maxSafeM = 760.0f / Math.max(1.0f, basePipScale * guiScale);
		return -Math.min(Math.max(0.15f, desiredFrontM), maxSafeM);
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
		Matrix3f lightNorm,
		WoundWireEntry anchorWound
	) {
		if ((mask & bit) == 0) {
			return;
		}
		submitOverlayModel(collector, poseStack, reg, overlayId, spec, zoneMat, lightNorm, anchorWound);
	}

	private static void submitOverlayModel(
		SubmitNodeCollector collector,
		PoseStack poseStack,
		MedicalAssetRegistry reg,
		String overlayId,
		ZoneBoxSpec spec,
		Matrix4f zoneMat,
		Matrix3f lightNorm,
		WoundWireEntry anchorWound
	) {
		MedicalModelAssets ov;
		try {
			ov = reg.getOverlay(overlayId);
		} catch (RuntimeException ex) {
			return;
		}
		Map<String, Matrix4f> bones = EquipmentWorldRenderer.resolveEquipmentBones(ov.geo(), ov.unitsPerMeter(), Map.of());
		Matrix4f mat;
		if (MedicalAssetRegistry.OVERLAY_PLASTER.equals(overlayId)) {
			// applied_plaster lies flat in XZ (+Y top): mount flush on the wound's skin face!
			float sc = (spec.sx >= 0.40f) ? 0.85f : 0.65f;
			Vector3f pos = new Vector3f(0.0f, 0.0f, -(spec.sz * 0.5f + 0.009f));
			Vector3f norm = new Vector3f(0.0f, 0.0f, -1.0f);
			if (anchorWound != null) {
				woundLocalSurfacePos(spec, anchorWound, pos);
				woundLocalNormal(spec.zone, anchorWound, norm);
				pos.y = Math.clamp(pos.y, -spec.sy * 0.35f, spec.sy * 0.35f);
			}
			mat = new Matrix4f(zoneMat).translate(pos.x, pos.y, pos.z);
			if (norm.z < -0.5f) {
				mat.rotateX((float) (-Math.PI * 0.5));
			} else if (norm.z > 0.5f) {
				mat.rotateX((float) (Math.PI * 0.5));
			} else if (norm.x > 0.5f) {
				mat.rotateZ((float) (-Math.PI * 0.5));
			} else {
				mat.rotateZ((float) (Math.PI * 0.5));
			}
			mat.rotateY((float) Math.toRadians(Math.abs(norm.z) > 0.5f ? -14.0f : 14.0f)).scale(sc);
		} else if (MedicalAssetRegistry.OVERLAY_TAMPONADE.equals(overlayId)) {
			// applied_tamponade_pad spans y=0..4.2 (center 2.1/16 = 0.131 m) facing -Z: orient to wound face!
			float sc = (spec.sx >= 0.40f) ? 0.82f : 0.62f;
			Vector3f pos = new Vector3f(0.0f, 0.0f, -(spec.sz * 0.5f + 0.012f));
			Vector3f norm = new Vector3f(0.0f, 0.0f, -1.0f);
			if (anchorWound != null) {
				woundLocalSurfacePos(spec, anchorWound, pos);
				woundLocalNormal(spec.zone, anchorWound, norm);
				pos.y = Math.clamp(pos.y, -spec.sy * 0.25f, spec.sy * 0.25f);
			}
			mat = new Matrix4f(zoneMat).translate(pos.x, pos.y - 0.131f * sc, pos.z);
			if (norm.z > 0.5f) {
				mat.rotateY((float) Math.PI);
			} else if (norm.x > 0.5f) {
				mat.rotateY((float) (-Math.PI * 0.5));
			} else if (norm.x < -0.5f) {
				mat.rotateY((float) (Math.PI * 0.5));
			}
			mat.scale(sc);
		} else {
			mat = new Matrix4f(zoneMat).scale(
				Math.max(0.7f, spec.sx / 0.25f),
				Math.max(0.7f, spec.sy / 0.72f),
				Math.max(0.7f, spec.sz / 0.25f)
			);
		}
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
		float isoT = isolatedEase(pose);
		Map<BodyZone, Matrix4f> zoneMats = buildZoneLocalTransforms(pose, specs, isoT);
		Matrix4f sceneMat = buildBodySceneMatrix(pose, specs);
		float pipScale = computeBodyPipScale(viewportH);
		float cxScreen = viewportX0 + viewportW * 0.5f;
		float cyScreen = viewportY0 + viewportH * 0.5f;
		boolean isolateHideOthers = pose.focusedZone() != null && isoT >= 0.88f;

		List<ProjectedZoneHit> out = new ArrayList<>(7);
		Vector3f tmp = new Vector3f();
		for (BodyZone z : BodyZone.values()) {
			if (isolateHideOthers && z != pose.focusedZone()) {
				continue;
			}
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
		float isoT = isolatedEase(pose);
		Map<BodyZone, Matrix4f> zoneMats = buildZoneLocalTransforms(pose, specs, isoT);
		Matrix4f sceneMat = buildBodySceneMatrix(pose, specs);
		float pipScale = computeBodyPipScale(viewportH);
		float cxScreen = viewportX0 + viewportW * 0.5f;
		float cyScreen = viewportY0 + viewportH * 0.5f;
		boolean isolateHideOthers = pose.focusedZone() != null && isoT >= 0.88f;

		List<ProjectedWoundHit> out = new ArrayList<>();
		Vector3f localPt = new Vector3f();
		Vector3f localNorm = new Vector3f();
		Vector3f worldPt = new Vector3f();
		Vector3f viewNorm = new Vector3f();
		for (DetailedZoneEntry ze : zones) {
			if (isolateHideOthers && ze.zone() != pose.focusedZone()) {
				continue;
			}
			ZoneBoxSpec spec = specs.get(ze.zone());
			Matrix4f zm = zoneMats.get(ze.zone());
			if (spec == null || zm == null) {
				continue;
			}
			Matrix4f m = new Matrix4f(sceneMat).mul(zm);
			for (WoundWireEntry w : ze.wounds()) {
				// Backface cull: in screen-projected scene space, camera looks along +Z so facing camera has viewNorm.z < 0.
				woundLocalNormal(ze.zone(), w, localNorm);
				m.transformDirection(viewNorm.set(localNorm));
				if (viewNorm.z >= 0.0f) {
					continue;
				}
				woundLocalSurfacePos(spec, w, localPt);
				m.transformPosition(worldPt.set(localPt));
				float sx = cxScreen + pipScale * worldPt.x;
				float sy = cyScreen + pipScale * worldPt.y;
				float sz = -pipScale * worldPt.z;
				float scaleGain = 1.0f + isoT * 1.4f;
				float half = Math.max(MIN_WOUND_HITBOX_PX * 0.5f, (0.048f + 0.025f * Math.clamp(w.severity01(), 0.0f, 1.0f)) * pipScale * scaleGain);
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

	/**
	 * Projects selected 3D bones of a standalone medical item (blister cells/pills, syringe plunger)
	 * into exact 2D GUI bounding rectangles matching {@link #renderStandaloneItem}.
	 */
	public static List<ProjectedBoneHit> projectStandaloneBoneHitboxes(
		MedicalModelAssets assets,
		float yawDeg,
		float pitchDeg,
		Map<String, BoneMotion> motions,
		int pipX,
		int pipY,
		int pipW,
		int pipH,
		Set<String> boneNames
	) {
		if (assets == null || boneNames == null || boneNames.isEmpty() || pipW <= 0 || pipH <= 0) {
			return List.of();
		}
		float pipScale = computeStandaloneItemScale(assets.geo(), assets.unitsPerMeter(), yawDeg, pitchDeg, pipW, pipH);
		Quaternionf rot = buildViewRotation(yawDeg, pitchDeg);
		float[] metrics = computeItemMetricsM(assets.id(), assets);
		Matrix4f sceneMat = new Matrix4f().rotate(rot).translate(-metrics[0], -metrics[1], -metrics[2]);
		Map<String, Matrix4f> boneMats = EquipmentWorldRenderer.resolveEquipmentBones(
			assets.geo(), assets.unitsPerMeter(), motions == null ? Map.of() : motions
		);
		float cxScreen = pipX + pipW * 0.5f;
		float cyScreen = pipY + pipH * 0.5f;

		List<ProjectedBoneHit> out = new ArrayList<>(boneNames.size());
		Matrix4f m = new Matrix4f();
		Vector3f tmp = new Vector3f();
		for (GeoBone bone : assets.geo().bones()) {
			if (!boneNames.contains(bone.name())) {
				continue;
			}
			Matrix4f bm = boneMats.get(bone.name());
			if (bm == null || bone.quads().isEmpty()) {
				continue;
			}
			m.set(sceneMat).mul(bm);
			float minX = Float.POSITIVE_INFINITY;
			float minY = Float.POSITIVE_INFINITY;
			float maxX = Float.NEGATIVE_INFINITY;
			float maxY = Float.NEGATIVE_INFINITY;
			float maxZ = Float.NEGATIVE_INFINITY;
			for (BakedQuad q : bone.quads()) {
				for (BakedVertex v : q.vertices()) {
					m.transformPosition(tmp.set(v.x(), v.y(), v.z()));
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
			if (Float.isFinite(minX)) {
				out.add(new ProjectedBoneHit(
					bone.name(), minX, minY, maxX, maxY,
					(minX + maxX) * 0.5f, (minY + maxY) * 0.5f, maxZ
				));
			}
		}
		out.sort(Comparator.comparingDouble(ProjectedBoneHit::depthZ).reversed());
		return out;
	}

	public static Optional<ProjectedBoneHit> pickBoneAt(List<ProjectedBoneHit> hits, double mx, double my) {
		ProjectedBoneHit best = null;
		for (ProjectedBoneHit h : hits) {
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
		map.put(BodyZone.HEAD, new ZoneBoxSpec(BodyZone.HEAD, 0.0f, 1.69f, 0.0f, 0.48f, 0.48f, 0.48f, 0, 0, 0, 8, 8, 8));
		map.put(BodyZone.THORAX, new ZoneBoxSpec(BodyZone.THORAX, 0.0f, 1.24f, 0.0f, 0.50f, 0.42f, 0.25f, 16, 16, 0, 8, 7, 4));
		map.put(BodyZone.STOMACH, new ZoneBoxSpec(BodyZone.STOMACH, 0.0f, 0.88f, 0.0f, 0.50f, 0.30f, 0.25f, 16, 16, 7, 8, 5, 4));
		map.put(BodyZone.LEFT_ARM, new ZoneBoxSpec(BodyZone.LEFT_ARM, -(0.25f + armW * 0.5f + 0.01f), 1.09f, 0.0f, armW, 0.72f, 0.24f, 32, 48, 0, armPxW, 12, 4));
		map.put(BodyZone.RIGHT_ARM, new ZoneBoxSpec(BodyZone.RIGHT_ARM, 0.25f + armW * 0.5f + 0.01f, 1.09f, 0.0f, armW, 0.72f, 0.24f, 40, 16, 0, armPxW, 12, 4));
		map.put(BodyZone.LEFT_LEG, new ZoneBoxSpec(BodyZone.LEFT_LEG, -0.13f, 0.36f, 0.0f, 0.24f, 0.72f, 0.24f, 16, 48, 0, 4, 12, 4));
		map.put(BodyZone.RIGHT_LEG, new ZoneBoxSpec(BodyZone.RIGHT_LEG, 0.13f, 0.36f, 0.0f, 0.24f, 0.72f, 0.24f, 0, 16, 0, 4, 12, 4));
		return map;
	}

	private static ZoneBoxSpec buildOverlayZoneSpec(ZoneBoxSpec base, boolean slimArms) {
		int armPxW = slimArms ? 3 : 4;
		float pad = base.zone == BodyZone.HEAD ? 0.032f : 0.024f;
		return switch (base.zone) {
			case HEAD -> new ZoneBoxSpec(
				BodyZone.HEAD, base.cx, base.cy, base.cz,
				base.sx + pad, base.sy + pad, base.sz + pad,
				32, 0, 0, 8, 8, 8, true, true
			);
			case THORAX -> new ZoneBoxSpec(
				BodyZone.THORAX, base.cx, base.cy + pad * 0.25f, base.cz,
				base.sx + pad, base.sy + pad * 0.5f, base.sz + pad,
				16, 32, 0, 8, 7, 4, true, false
			);
			case STOMACH -> new ZoneBoxSpec(
				BodyZone.STOMACH, base.cx, base.cy - pad * 0.25f, base.cz,
				base.sx + pad, base.sy + pad * 0.5f, base.sz + pad,
				16, 32, 7, 8, 5, 4, false, true
			);
			case RIGHT_ARM -> new ZoneBoxSpec(
				BodyZone.RIGHT_ARM, base.cx, base.cy, base.cz,
				base.sx + pad, base.sy + pad, base.sz + pad,
				40, 32, 0, armPxW, 12, 4, true, true
			);
			case LEFT_ARM -> new ZoneBoxSpec(
				BodyZone.LEFT_ARM, base.cx, base.cy, base.cz,
				base.sx + pad, base.sy + pad, base.sz + pad,
				48, 48, 0, armPxW, 12, 4, true, true
			);
			case RIGHT_LEG -> new ZoneBoxSpec(
				BodyZone.RIGHT_LEG, base.cx, base.cy, base.cz,
				base.sx + pad, base.sy + pad, base.sz + pad,
				0, 32, 0, 4, 12, 4, true, true
			);
			case LEFT_LEG -> new ZoneBoxSpec(
				BodyZone.LEFT_LEG, base.cx, base.cy, base.cz,
				base.sx + pad, base.sy + pad, base.sz + pad,
				0, 48, 0, 4, 12, 4, true, true
			);
		};
	}

	private static float isolatedEase(BodyViewPose pose) {
		if (pose.focusedZone() == null) {
			return 0.0f;
		}
		float raw = Math.clamp(Float.isFinite(pose.zoomProgress01()) ? pose.zoomProgress01() : 0.0f, 0.0f, 1.0f);
		return Pseudo3DUiToolkit.easeOutCubic(raw);
	}

	private static Map<BodyZone, Matrix4f> buildZoneLocalTransforms(
		BodyViewPose pose,
		Map<BodyZone, ZoneBoxSpec> specs,
		float isoT
	) {
		ZoneBoxSpec focusSpec = pose.focusedZone() != null ? specs.get(pose.focusedZone()) : null;
		Map<BodyZone, Matrix4f> out = new EnumMap<>(BodyZone.class);
		for (BodyZone z : BodyZone.values()) {
			ZoneBoxSpec s = specs.get(z);
			float tx = s.cx;
			float ty = s.cy;
			float tz = s.cz;
			float localScale = 1.0f;

			// When isolating a chosen limb, smoothly slide & shrink all other body parts away off-center!
			if (focusSpec != null && z != pose.focusedZone() && isoT > 1e-4f) {
				float dx = s.cx - focusSpec.cx;
				float dy = s.cy - focusSpec.cy;
				float len = (float) Math.hypot(dx, dy);
				float dirX = len > 1e-4f ? dx / len : 0.0f;
				float dirY = len > 1e-4f ? dy / len : 1.0f;
				tx += dirX * isoT * 1.15f;
				ty += dirY * isoT * 1.15f;
				tz += isoT * 0.45f;
				localScale = Math.max(0.05f, 1.0f - isoT * 0.85f);
			}

			Matrix4f m = new Matrix4f().translation(tx, ty, tz);
			if (localScale < 0.999f) {
				m.scale(localScale);
			}
			// Keep procedural limp/downed posture in full-body view, straighten smoothly when isolated!
			float postBlend = 1.0f - isoT;
			if (postBlend > 0.01f) {
				if (pose.downed()) {
					if (z == BodyZone.HEAD) {
						m.rotateX((float) Math.toRadians(16.0f * postBlend));
					} else if (z == BodyZone.LEFT_ARM || z == BodyZone.RIGHT_ARM) {
						m.rotateZ((float) Math.toRadians((z == BodyZone.LEFT_ARM ? 14.0f : -14.0f) * postBlend));
					}
				} else if (pose.limpMode() == 1 && z == BodyZone.LEFT_LEG) {
					m.rotateX((float) Math.toRadians(-14.0f * postBlend)).translate(0.0f, 0.03f * postBlend, -0.04f * postBlend);
				} else if (pose.limpMode() == 2 && z == BodyZone.RIGHT_LEG) {
					m.rotateX((float) Math.toRadians(-14.0f * postBlend)).translate(0.0f, 0.03f * postBlend, -0.04f * postBlend);
				} else if (pose.limpMode() == 3 && (z == BodyZone.LEFT_LEG || z == BodyZone.RIGHT_LEG)) {
					m.rotateX((float) Math.toRadians(-10.0f * postBlend));
				}
			}
			out.put(z, m);
		}
		return out;
	}

	private static Matrix4f buildBodySceneMatrix(BodyViewPose pose, Map<BodyZone, ZoneBoxSpec> specs) {
		float isoT = isolatedEase(pose);
		float targetIsoScale = 1.0f;
		float focusX = 0.0f;
		float focusY = BODY_CENTER_Y_M;
		float focusZ = 0.0f;
		if (pose.focusedZone() != null && isoT > 1e-4f) {
			ZoneBoxSpec s = specs.get(pose.focusedZone());
			if (s != null) {
				focusX = s.cx * isoT;
				focusY = BODY_CENTER_Y_M + (s.cy - BODY_CENTER_Y_M) * isoT;
				focusZ = s.cz * isoT;
				float span = Math.max(s.sy, s.sx * 1.15f);
				targetIsoScale = Math.clamp((0.66f * BODY_HEIGHT_M) / Math.max(0.28f, span), 1.65f, 3.10f);
			}
		}
		float scale = 1.0f + (targetIsoScale - 1.0f) * isoT;
		Quaternionf rot = buildViewRotation(pose.yawDeg(), pose.pitchDeg());
		return new Matrix4f()
			.scale(scale, scale, scale)
			.rotate(rot)
			.translate(-focusX, -focusY, -focusZ);
	}

	private static Quaternionf buildViewRotation(float yawDeg, float pitchDeg) {
		return new Quaternionf()
			.rotationX((float) Math.PI + (float) Math.toRadians(Math.clamp(Float.isFinite(pitchDeg) ? pitchDeg : 0.0f, -80.0f, 80.0f)))
			.rotateY((float) Math.PI + (float) Math.toRadians(Float.isFinite(yawDeg) ? yawDeg : 0.0f));
	}

	private static Matrix3f buildLightingNormalMat(float yawDeg, float pitchDeg) {
		return new Matrix3f().rotation(
			new Quaternionf()
				.rotationX((float) Math.toRadians(Math.clamp(Float.isFinite(pitchDeg) ? pitchDeg : 0.0f, -80.0f, 80.0f)))
				.rotateY((float) Math.PI + (float) Math.toRadians(Float.isFinite(yawDeg) ? yawDeg : 0.0f))
		);
	}

	private static WoundWireEntry resolveActiveWound(DetailedZoneEntry zoneEntry, int activeWoundId) {
		if (zoneEntry == null || zoneEntry.wounds().isEmpty()) {
			return null;
		}
		if (activeWoundId > 0) {
			for (WoundWireEntry w : zoneEntry.wounds()) {
				if (w.woundId() == activeWoundId) {
					return w;
				}
			}
		}
		return zoneEntry.wounds().getFirst();
	}

	private static boolean isLeftSideZone(BodyZone zone) {
		return zone == BodyZone.LEFT_ARM || zone == BodyZone.LEFT_LEG;
	}

	private static void woundLocalSurfacePos(ZoneBoxSpec spec, WoundWireEntry w, Vector3f out) {
		float u = Math.clamp(Float.isFinite(w.surfaceU()) ? w.surfaceU() : 0.5f, 0.1f, 0.9f) - 0.5f;
		float v = Math.clamp(Float.isFinite(w.surfaceV()) ? w.surfaceV() : 0.5f, 0.1f, 0.9f) - 0.5f;
		float eps = 0.012f;
		boolean leftLimb = isLeftSideZone(spec.zone);
		// Side 0 = Front (-Z), 1 = Back (+Z), 2 = Outer (+X on right/torso, -X on left limbs), 3 = Inner.
		switch (w.surfaceSide() & 3) {
			case 0 -> out.set(u * spec.sx, v * spec.sy, -(spec.sz * 0.5f + eps));
			case 1 -> out.set(u * spec.sx, v * spec.sy, spec.sz * 0.5f + eps);
			case 2 -> out.set((leftLimb ? -1.0f : 1.0f) * (spec.sx * 0.5f + eps), v * spec.sy, -u * spec.sz);
			default -> out.set((leftLimb ? 1.0f : -1.0f) * (spec.sx * 0.5f + eps), v * spec.sy, -u * spec.sz);
		}
	}

	private static void woundLocalNormal(BodyZone zone, WoundWireEntry w, Vector3f out) {
		boolean leftLimb = isLeftSideZone(zone);
		switch (w.surfaceSide() & 3) {
			case 0 -> out.set(0.0f, 0.0f, -1.0f);
			case 1 -> out.set(0.0f, 0.0f, 1.0f);
			case 2 -> out.set(leftLimb ? -1.0f : 1.0f, 0.0f, 0.0f);
			default -> out.set(leftLimb ? 1.0f : -1.0f, 0.0f, 0.0f);
		}
	}

	private static boolean isZoneInjured(DetailedZoneEntry entry) {
		if (entry == null) {
			return false;
		}
		return !entry.wounds().isEmpty()
			|| entry.dressingsMask() != 0
			|| entry.hp() < entry.baseMaxHp() - 0.5f;
	}

	private static int computeXRayCoreColor(DetailedZoneEntry entry, float timeS) {
		if (entry == null) {
			return 0xFF60889C;
		}
		if (entry.hp() <= 0.01f) {
			float pulse = 0.5f + 0.5f * (float) Math.sin(timeS * 5.0f);
			return Pseudo3DUiToolkit.lerpArgb(0xFF3E1218, 0xFFAA1E28, pulse);
		}
		boolean hasHeavy = entry.wounds().stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_HEAVY_BLEED);
		if (hasHeavy) {
			float pulse = 0.5f + 0.5f * (float) Math.sin(timeS * 6.5f);
			return Pseudo3DUiToolkit.lerpArgb(0xFFD9262E, 0xFFFF5252, pulse);
		}
		boolean hasLight = entry.wounds().stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_LIGHT_BLEED);
		if (hasLight) {
			float pulse = 0.5f + 0.5f * (float) Math.sin(timeS * 4.5f);
			return Pseudo3DUiToolkit.lerpArgb(0xFFD63232, 0xFFFF684A, pulse);
		}
		boolean hasFrac = entry.wounds().stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_FRACTURE);
		if (hasFrac) {
			return 0xFFF2BE38;
		}
		if (!entry.wounds().isEmpty()) {
			return 0xFFE86832;
		}
		float base = Math.max(1.0f, entry.baseMaxHp());
		float ratio = Math.clamp(entry.hp() / base, 0.0f, 1.0f);
		if (ratio < 0.99f) {
			return XRayProjection.moduleColorArgb(ratio, false);
		}
		return 0xFF56C88A; // Dressed / recovering
	}

	private static int computeXRayOutlineColor(DetailedZoneEntry entry) {
		if (entry.hp() <= 0.01f) {
			return 0xE6E8363E;
		}
		for (WoundWireEntry w : entry.wounds()) {
			if (w.kind() == MedicalClientState.WOUND_HEAVY_BLEED || w.kind() == MedicalClientState.WOUND_LIGHT_BLEED) {
				return 0xE0F03A42;
			}
			if (w.kind() == MedicalClientState.WOUND_FRACTURE) {
				return 0xDCF4C642;
			}
			if (w.kind() == MedicalClientState.WOUND_LODGED_SHRAPNEL) {
				return 0xDCE88A38;
			}
		}
		return 0;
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
			base = Pseudo3DUiToolkit.lerpArgb(base, 0xFFFFE4A8, 0.22f);
		}
		return base;
	}

	/**
	 * Draws stylized pixel-art wound effects directly on the body skin (outward CCW winding on all 4 sides!).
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
		Vector3f woundNorm = new Vector3f();
		woundLocalNormal(spec.zone, w, woundNorm);
		Vector3f axisV = new Vector3f(0.0f, 1.0f, 0.0f);
		// axisU = woundNorm x axisV guarantees outward CCW (axisV x axisU == woundNorm) on all 4 sides.
		Vector3f axisU = new Vector3f(woundNorm).cross(axisV);
		boolean frontOrBack = (w.surfaceSide() & 3) <= 1;
		float faceHalfU = (frontOrBack ? spec.sx : spec.sz) * 0.5f - 0.004f;
		float faceHalfV = spec.sy * 0.5f - 0.004f;
		float centerU = center.dot(axisU);
		float centerV = center.y;
		float zoneScale = (spec.sx >= 0.40f) ? 1.45f : 1.15f;
		float sz = (0.042f + 0.024f * Math.clamp(w.severity01(), 0.0f, 1.0f)) * zoneScale;
		int baseCol = MedicalClientState.woundColorArgb(w.kind());
		if (hovered) {
			emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, 0.0f, 0.0f, sz * 1.38f, sz * 1.38f, 0x48FFE082, tmp);
		}
		switch (w.kind()) {
			case MedicalClientState.WOUND_LIGHT_BLEED -> {
				float pulse = 0.90f + 0.14f * (float) Math.sin(timeS * 5.0f + w.woundId());
				// Soaked blood halo + crisp scarlet laceration + dark deep cut core + specular droplet highlight
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, 0.0f, 0.0f, sz * 1.18f * pulse, sz * 0.72f * pulse, 0xDD6C0810, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, 0.0f, 0.0f, sz * 0.96f, sz * 0.44f, 0xFFFF2432, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, 0.0f, 0.0f, sz * 0.68f, sz * 0.16f, 0xFF75040A, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, -sz * 0.25f, sz * 0.12f, sz * 0.22f, sz * 0.08f, 0xCCFFA4A8, tmp);
				// Two animated trickling blood droplets running down skin (clamped strictly inside the zone face)
				float maxDrip = Math.min(sz * 1.45f, Math.max(0.02f, centerV + faceHalfV));
				float drip1 = ((timeS * 0.65f + w.woundId() * 0.31f) % 1.0f) * maxDrip;
				float drip2 = ((timeS * 0.48f + w.woundId() * 0.73f + 0.45f) % 1.0f) * maxDrip;
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, -sz * 0.22f, -drip1, sz * 0.24f, sz * 0.48f, 0xEEB8101C, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, sz * 0.28f, -drip2, sz * 0.18f, sz * 0.38f, 0xDD960C16, tmp);
			}
			case MedicalClientState.WOUND_HEAVY_BLEED -> {
				float pulse = 0.88f + 0.26f * (float) Math.sin(timeS * 7.2f + w.woundId());
				float maxStream = Math.min(sz * 1.55f, Math.max(0.02f, centerV + faceHalfV));
				// Wide pulsing arterial blood soak + bright scarlet pulsing gash + three heavy blood rivulets
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, 0.0f, 0.0f, sz * 1.48f * pulse, sz * 1.05f * pulse, 0xEE5C040A, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, 0.0f, 0.0f, sz * 1.15f * pulse, sz * 0.72f * pulse, 0xFFFF1A26, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, 0.0f, 0.0f, sz * 0.76f, sz * 0.28f, 0xFF6B0308, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, -sz * 0.32f, sz * 0.18f, sz * 0.28f, sz * 0.12f, 0xDDFF9EA4, tmp);
				float flow1 = ((timeS * 1.05f + w.woundId() * 0.2f) % 1.0f) * maxStream * 0.45f;
				float flow2 = ((timeS * 0.85f + w.woundId() * 0.6f + 0.5f) % 1.0f) * maxStream * 0.45f;
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, -sz * 0.42f, -(maxStream * 0.45f + flow1), sz * 0.26f, maxStream * 0.52f, 0xEE9E0A14, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, 0.02f, -(maxStream * 0.50f + flow2), sz * 0.30f, maxStream * 0.58f, 0xFFCC101C, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, sz * 0.44f, -(maxStream * 0.40f + flow1 * 0.8f), sz * 0.22f, maxStream * 0.46f, 0xDD84060E, tmp);
			}
			case MedicalClientState.WOUND_FRACTURE -> {
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, -sz * 0.35f, sz * 0.25f, sz * 0.55f, sz * 0.18f, 0xFFF5D050, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, sz * 0.30f, -sz * 0.20f, sz * 0.55f, sz * 0.18f, 0xFFF5D050, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, 0.0f, 0.0f, sz * 0.24f, sz * 0.55f, 0xFFD49228, tmp);
			}
			case MedicalClientState.WOUND_LODGED_SHRAPNEL -> {
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, 0.0f, 0.0f, sz * 0.95f, sz * 0.95f, 0xCC6B1218, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, 0.0f, 0.0f, sz * 0.55f, sz * 0.38f, 0xFFCCD6E0, tmp);
			}
			case MedicalClientState.WOUND_BURN -> {
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, 0.0f, 0.0f, sz * 1.2f, sz * 1.0f, 0xCC3B1E14, tmp);
				emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, 0.0f, 0.0f, sz * 0.7f, sz * 0.6f, baseCol, tmp);
			}
			default -> emitSurfacePatch(vc, worldMat, center, axisU, axisV, centerU, centerV, faceHalfU, faceHalfV, 0.0f, 0.0f, sz, sz, baseCol, tmp);
		}
	}

	private static void emitSurfacePatch(
		VertexConsumer vc,
		Matrix4f worldMat,
		Vector3f c,
		Vector3f uAxis,
		Vector3f vAxis,
		float centerU,
		float centerV,
		float faceHalfU,
		float faceHalfV,
		float du,
		float dv,
		float halfW,
		float halfH,
		int argb,
		Vector3f pos
	) {
		float uMin = Math.max(-faceHalfU - centerU, du - halfW);
		float uMax = Math.min(faceHalfU - centerU, du + halfW);
		float vMin = Math.max(-faceHalfV - centerV, dv - halfH);
		float vMax = Math.min(faceHalfV - centerV, dv + halfH);
		if (uMax - uMin < 0.002f || vMax - vMin < 0.002f) {
			return;
		}
		// Outward CCW winding (vAxis x uAxis == outward face normal on all 4 sides).
		float[][] corners = {{uMin, vMin}, {uMin, vMax}, {uMax, vMax}, {uMax, vMin}};
		for (float[] k : corners) {
			float cu = k[0];
			float cv = k[1];
			pos.set(
				c.x + uAxis.x * cu + vAxis.x * cv,
				c.y + uAxis.y * cu + vAxis.y * cv,
				c.z + uAxis.z * cu + vAxis.z * cv
			);
			worldMat.transformPosition(pos);
			vc.addVertex(pos.x, pos.y, pos.z, argb, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
		}
	}

	/**
	 * Emits a 64x64 Minecraft player skin cuboid with verified outward CCW winding on all 6 faces
	 * so RenderPearl backface culling renders the exterior 100% solid and front-facing from all 360 deg.
	 */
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
		int sv = v + s.pxD + s.sideVOffset;
		int w = s.pxW;
		int h = s.pxH;
		int d = s.pxD;

		// Front (-Z, outward normal (0, 0, -1))
		emitTexturedFace(vc, worldMat, lightNorm,
			hx, -hy, -hz, -hx, -hy, -hz, -hx, hy, -hz, hx, hy, -hz,
			0.0f, 0.0f, -1.0f, (u + d) * inv, (sv + h) * inv, (u + d + w) * inv, sv * inv, tintArgb, pos, norm);
		// Back (+Z, outward normal (0, 0, +1))
		emitTexturedFace(vc, worldMat, lightNorm,
			-hx, -hy, hz, hx, -hy, hz, hx, hy, hz, -hx, hy, hz,
			0.0f, 0.0f, 1.0f, (u + d + w + d) * inv, (sv + h) * inv, (u + d + w + d + w) * inv, sv * inv, tintArgb, pos, norm);
		// Right side of body (+X, outward normal (+1, 0, 0))
		emitTexturedFace(vc, worldMat, lightNorm,
			hx, -hy, hz, hx, -hy, -hz, hx, hy, -hz, hx, hy, hz,
			1.0f, 0.0f, 0.0f, u * inv, (sv + h) * inv, (u + d) * inv, sv * inv, tintArgb, pos, norm);
		// Left side of body (-X, outward normal (-1, 0, 0))
		emitTexturedFace(vc, worldMat, lightNorm,
			-hx, -hy, -hz, -hx, -hy, hz, -hx, hy, hz, -hx, hy, -hz,
			-1.0f, 0.0f, 0.0f, (u + d + w) * inv, (sv + h) * inv, (u + d + w + d) * inv, sv * inv, tintArgb, pos, norm);
		// Top (+Y, outward normal (0, +1, 0))
		if (s.emitTop) {
			emitTexturedFace(vc, worldMat, lightNorm,
				hx, hy, -hz, -hx, hy, -hz, -hx, hy, hz, hx, hy, hz,
				0.0f, 1.0f, 0.0f, (u + d) * inv, (v + d) * inv, (u + d + w) * inv, v * inv, tintArgb, pos, norm);
		}
		// Bottom (-Y, outward normal (0, -1, 0)) matching vanilla ModelPart$Cube Z-UV orientation
		if (s.emitBottom) {
			emitTexturedFace(vc, worldMat, lightNorm,
				hx, -hy, hz, -hx, -hy, hz, -hx, -hy, -hz, hx, -hy, -hz,
				0.0f, -1.0f, 0.0f, (u + d + w) * inv, v * inv, (u + d + w + w) * inv, (v + d) * inv, tintArgb, pos, norm);
		}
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

	private static void emitUnitBoxShaded(
		VertexConsumer vc,
		Matrix4f mat,
		Matrix3f lightNorm,
		int baseArgb,
		boolean invertWinding,
		Vector3f pos,
		Vector3f norm
	) {
		for (int f = 0; f < 6; f++) {
			float[] fn = UNIT_FACE_NORMALS[f];
			int color = baseArgb;
			if (!invertWinding) {
				lightNorm.transform(norm.set(fn[0], fn[1], fn[2])).normalize();
				color = computeStudioShade(baseArgb, norm);
			}
			float[][] corners = UNIT_FACE_CORNERS[f];
			if (invertWinding) {
				for (int i = 3; i >= 0; i--) {
					float[] c = corners[i];
					mat.transformPosition(pos.set(c[0], c[1], c[2]));
					vc.addVertex(pos.x, pos.y, pos.z, color, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
				}
			} else {
				for (int i = 0; i < 4; i++) {
					float[] c = corners[i];
					mat.transformPosition(pos.set(c[0], c[1], c[2]));
					vc.addVertex(pos.x, pos.y, pos.z, color, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
				}
			}
		}
	}

	private static void emitUnitBoxFresnel(
		VertexConsumer vc,
		Matrix4f mat,
		Matrix3f lightNorm,
		int tintRgb,
		float baseAlpha,
		Vector3f pos,
		Vector3f norm
	) {
		for (int f = 0; f < 6; f++) {
			float[] fn = UNIT_FACE_NORMALS[f];
			lightNorm.transform(norm.set(fn[0], fn[1], fn[2])).normalize();
			float ndotv = Math.abs(norm.z);
			float fresnel = (float) Math.pow(Math.clamp(1.0f - ndotv, 0.0f, 1.0f), 1.45);
			float alpha = Math.clamp(baseAlpha * (0.55f + 1.35f * fresnel), 0.12f, 0.72f);
			int lit = computeStudioShade(tintRgb, norm);
			int col = Pseudo3DUiToolkit.applyAlpha(lit, alpha);
			float[][] corners = UNIT_FACE_CORNERS[f];
			for (int i = 0; i < 4; i++) {
				float[] c = corners[i];
				mat.transformPosition(pos.set(c[0], c[1], c[2]));
				vc.addVertex(pos.x, pos.y, pos.z, col, 0.5f, 0.5f, OverlayTexture.NO_OVERLAY, LightCoordsUtil.FULL_BRIGHT, 0.0f, 1.0f, 0.0f);
			}
		}
	}

	private static final int PASS_ALL = 0;
	private static final int PASS_OPAQUE = 1;
	private static final int PASS_TRANSLUCENT = 2;

	private static void emitGeoModel(
		PoseStack.Pose pose,
		VertexConsumer vc,
		GeoModel geo,
		Map<String, Matrix4f> boneMats,
		Matrix4f localTransform,
		Matrix3f lightNorm
	) {
		emitGeoModelPass(pose, vc, geo, boneMats, localTransform, lightNorm, false, PASS_ALL);
	}

	private static void emitGeoModelFiltered(
		PoseStack.Pose pose,
		VertexConsumer vc,
		GeoModel geo,
		Map<String, Matrix4f> boneMats,
		Matrix4f localTransform,
		Matrix3f lightNorm,
		boolean hidePlasterPeelWings
	) {
		emitGeoModelPass(pose, vc, geo, boneMats, localTransform, lightNorm, hidePlasterPeelWings, PASS_ALL);
	}

	private static void emitGeoModelPass(
		PoseStack.Pose pose,
		VertexConsumer vc,
		GeoModel geo,
		Map<String, Matrix4f> boneMats,
		Matrix4f localTransform,
		Matrix3f lightNorm,
		boolean hidePlasterPeelWings,
		int passMode
	) {
		Matrix4f worldMat = new Matrix4f();
		Vector3f pos = new Vector3f();
		Vector3f norm = new Vector3f();
		for (GeoBone bone : geo.bones()) {
			if (hidePlasterPeelWings
				&& ("peel_wing_l".equals(bone.name()) || "peel_wing_r".equals(bone.name()))) {
				continue;
			}
			if (passMode != PASS_ALL) {
				boolean translucent = MedicalAssetRegistry.isTranslucentMedicalBone(bone.name());
				if ((passMode == PASS_OPAQUE && translucent) || (passMode == PASS_TRANSLUCENT && !translucent)) {
					continue;
				}
			}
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
