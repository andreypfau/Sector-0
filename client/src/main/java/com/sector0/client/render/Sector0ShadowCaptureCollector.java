package com.sector0.client.render;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.renderpearl.api.pipeline.PrimitiveTopology;
import java.util.List;
import net.minecraft.client.gui.Font;
import net.minecraft.client.model.Model;
import net.minecraft.client.renderer.OrderedSubmitNodeCollector;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.block.MovingBlockRenderState;
import net.minecraft.client.renderer.block.dispatch.BlockStateModelPart;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.client.renderer.feature.ModelFeatureRenderer;
import net.minecraft.client.renderer.gizmos.DrawableGizmoPrimitives;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.state.level.QuadParticleRenderState;
import net.minecraft.client.renderer.texture.UvMapping;
import net.minecraft.network.chat.Component;
import net.minecraft.util.FormattedCharSequence;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.phys.Vec3;
import net.minecraft.world.phys.shapes.VoxelShape;
import org.joml.Quaternionf;

/**
 * Lightweight zero-GC {@link SubmitNodeCollector} adapter that captures opaque custom geometry
 * ({@code !renderType.hasBlending()}, {@code QUADS} or {@code TRIANGLES}) straight into
 * {@link Sector0ShadowCollector} with a caller-supplied {@code casterId}.
 *
 * <p>Operates either in capture-only mode ({@code delegate == null}, used for 1P/3P player shadow passes)
 * or tee mode ({@code delegate != null}, forwarding every submit to the live scene collector while
 * mirroring opaque meshes like UAVs, ordnance drops, launchers, and world EWS into the shadow atlas).
 */
public final class Sector0ShadowCaptureCollector implements SubmitNodeCollector {
	private static final Sector0ShadowCaptureCollector CAPTURE_ONLY_INSTANCE = new Sector0ShadowCaptureCollector();
	private static final Sector0ShadowCaptureCollector TEE_INSTANCE = new Sector0ShadowCaptureCollector();
	private static final OrderedSubmitNodeCollector NOOP_ORDERED = new NoopOrderedCollector();

	private SubmitNodeCollector delegate;
	private Sector0ShadowCollector target;
	private int casterId;
	private final PrimitiveConsumer quadConsumer = new PrimitiveConsumer(4);
	private final PrimitiveConsumer triConsumer = new PrimitiveConsumer(3);

	private Sector0ShadowCaptureCollector() {
	}

	public static Sector0ShadowCaptureCollector captureOnly(Sector0ShadowCollector target, int casterId) {
		CAPTURE_ONLY_INSTANCE.delegate = null;
		CAPTURE_ONLY_INSTANCE.target = target;
		CAPTURE_ONLY_INSTANCE.casterId = casterId;
		return CAPTURE_ONLY_INSTANCE;
	}

	public static SubmitNodeCollector tee(SubmitNodeCollector delegate, Sector0ShadowCollector target, int casterId) {
		if (target == null || !Sector0ShadowRenderer.isCollecting()) {
			return delegate;
		}
		TEE_INSTANCE.delegate = delegate;
		TEE_INSTANCE.target = target;
		TEE_INSTANCE.casterId = casterId;
		return TEE_INSTANCE;
	}

	@Override
	public OrderedSubmitNodeCollector order(int order) {
		if (order == 0) {
			return this;
		}
		return delegate != null ? delegate.order(order) : NOOP_ORDERED;
	}

	@Override
	public void submitCustomGeometry(PoseStack poseStack, RenderType renderType, CustomGeometryRenderer renderer) {
		if (delegate != null) {
			delegate.submitCustomGeometry(poseStack, renderType, renderer);
		}
		if (target == null || poseStack == null || renderType == null || renderer == null) {
			return;
		}
		// Skip translucent/additive glass, lasers, muzzle flashes, glow LEDs, and reticles.
		if (renderType.hasBlending()) {
			return;
		}
		PrimitiveTopology topo = renderType.primitiveTopology();
		if (topo == PrimitiveTopology.QUADS) {
			quadConsumer.reset(target, casterId);
			renderer.render(poseStack.last(), quadConsumer);
		} else if (topo == PrimitiveTopology.TRIANGLES) {
			triConsumer.reset(target, casterId);
			renderer.render(poseStack.last(), triConsumer);
		}
	}

	@Override
	public void submitShadow(PoseStack poseStack, float radius, List<EntityRenderState.ShadowPiece> pieces) {
		if (delegate != null) delegate.submitShadow(poseStack, radius, pieces);
	}

	@Override
	public void submitNameTag(PoseStack poseStack, Vec3 offset, int yOff, Component name, boolean seeThrough, int bgCol, CameraRenderState cam) {
		if (delegate != null) delegate.submitNameTag(poseStack, offset, yOff, name, seeThrough, bgCol, cam);
	}

	@Override
	public void submitText(PoseStack poseStack, float x, float y, FormattedCharSequence text, boolean dropShadow, Font.DisplayMode mode, int light, int color, int bgColor, int outlineColor) {
		if (delegate != null) delegate.submitText(poseStack, x, y, text, dropShadow, mode, light, color, bgColor, outlineColor);
	}

	@Override
	public void submitTextBackground(PoseStack poseStack, float minX, float minY, float maxX, float maxY, int bgColor, Font.DisplayMode mode, int light) {
		if (delegate != null) delegate.submitTextBackground(poseStack, minX, minY, maxX, maxY, bgColor, mode, light);
	}

	@Override
	public void submitFlame(PoseStack poseStack, EntityRenderState state, Quaternionf cameraRot) {
		if (delegate != null) delegate.submitFlame(poseStack, state, cameraRot);
	}

	@Override
	public void submitLeash(PoseStack poseStack, EntityRenderState.LeashState leash) {
		if (delegate != null) delegate.submitLeash(poseStack, leash);
	}

	@Override
	public <S> void submitModel(Model<? super S> model, S state, PoseStack poseStack, RenderType renderType, int light, int overlay, int tint, UvMapping uvMapping, int outlineColor) {
		if (delegate != null) delegate.submitModel(model, state, poseStack, renderType, light, overlay, tint, uvMapping, outlineColor);
	}

	@Override
	public <S> void submitCrumblingOverlay(Model<? super S> model, S state, PoseStack poseStack, RenderType renderType, int light, int overlay, int tint, ModelFeatureRenderer.CrumblingOverlay crumbling) {
		if (delegate != null) delegate.submitCrumblingOverlay(model, state, poseStack, renderType, light, overlay, tint, crumbling);
	}

	@Override
	public void submitMovingBlock(PoseStack poseStack, MovingBlockRenderState state, int light) {
		if (delegate != null) delegate.submitMovingBlock(poseStack, state, light);
	}

	@Override
	public void submitBlockModel(PoseStack poseStack, RenderType renderType, List<BlockStateModelPart> parts, int[] tintColors, int light, int overlay, int outlineColor) {
		if (delegate != null) delegate.submitBlockModel(poseStack, renderType, parts, tintColors, light, overlay, outlineColor);
	}

	@Override
	public void submitBreakingBlockModel(PoseStack poseStack, List<BlockStateModelPart> parts, int stage, boolean fabulous) {
		if (delegate != null) delegate.submitBreakingBlockModel(poseStack, parts, stage, fabulous);
	}

	@Override
	public void submitShapeOutline(PoseStack poseStack, VoxelShape shape, RenderType renderType, int color, float lineWidth, boolean depthTest) {
		if (delegate != null) delegate.submitShapeOutline(poseStack, shape, renderType, color, lineWidth, depthTest);
	}

	@Override
	public void submitItem(PoseStack poseStack, ItemDisplayContext ctx, int light, int overlay, int outlineColor, int[] tints, net.minecraft.client.resources.model.geometry.ItemQuads quads, ItemStackRenderState.FoilType foil) {
		if (delegate != null) delegate.submitItem(poseStack, ctx, light, overlay, outlineColor, tints, quads, foil);
	}

	@Override
	public void submitQuadParticleGroup(QuadParticleRenderState state) {
		if (delegate != null) delegate.submitQuadParticleGroup(state);
	}

	@Override
	public void submitGizmoPrimitives(DrawableGizmoPrimitives.Group group, CameraRenderState cam, boolean depthTest) {
		if (delegate != null) delegate.submitGizmoPrimitives(group, cam, depthTest);
	}

	private static final class PrimitiveConsumer implements VertexConsumer {
		private final int vertsPerPrim;
		private final float[] vx = new float[4];
		private final float[] vy = new float[4];
		private final float[] vz = new float[4];
		private Sector0ShadowCollector target;
		private int casterId;
		private int count;

		PrimitiveConsumer(int vertsPerPrim) {
			this.vertsPerPrim = vertsPerPrim;
		}

		void reset(Sector0ShadowCollector target, int casterId) {
			this.target = target;
			this.casterId = casterId;
			this.count = 0;
		}

		@Override
		public VertexConsumer addVertex(float x, float y, float z) {
			vx[count] = x;
			vy[count] = y;
			vz[count] = z;
			count++;
			if (count == vertsPerPrim) {
				if (vertsPerPrim == 4) {
					target.emitQuad(
						vx[0], vy[0], vz[0],
						vx[1], vy[1], vz[1],
						vx[2], vy[2], vz[2],
						vx[3], vy[3], vz[3],
						casterId
					);
				} else {
					target.emitTriangle(
						vx[0], vy[0], vz[0],
						vx[1], vy[1], vz[1],
						vx[2], vy[2], vz[2],
						casterId
					);
				}
				count = 0;
			}
			return this;
		}

		@Override public VertexConsumer setColor(int r, int g, int b, int a) { return this; }
		@Override public VertexConsumer setColor(int color) { return this; }
		@Override public VertexConsumer setUv(float u, float v) { return this; }
		@Override public VertexConsumer setUv1(int u, int v) { return this; }
		@Override public VertexConsumer setUv2(int u, int v) { return this; }
		@Override public VertexConsumer setUv3(float u, float v) { return this; }
		@Override public VertexConsumer setNormal(float x, float y, float z) { return this; }
		@Override public VertexConsumer setLineWidth(float width) { return this; }
	}

	private static final class NoopOrderedCollector implements OrderedSubmitNodeCollector {
		@Override public void submitShadow(PoseStack ps, float r, List<EntityRenderState.ShadowPiece> p) {}
		@Override public void submitNameTag(PoseStack ps, Vec3 o, int y, Component n, boolean s, int b, CameraRenderState c) {}
		@Override public void submitText(PoseStack ps, float x, float y, FormattedCharSequence t, boolean d, Font.DisplayMode m, int l, int col, int bg, int out) {}
		@Override public void submitTextBackground(PoseStack ps, float x0, float y0, float x1, float y1, int bg, Font.DisplayMode m, int l) {}
		@Override public void submitFlame(PoseStack ps, EntityRenderState s, Quaternionf q) {}
		@Override public void submitLeash(PoseStack ps, EntityRenderState.LeashState l) {}
		@Override public <S> void submitModel(Model<? super S> m, S s, PoseStack ps, RenderType rt, int l, int o, int t, UvMapping u, int out) {}
		@Override public <S> void submitCrumblingOverlay(Model<? super S> m, S s, PoseStack ps, RenderType rt, int l, int o, int t, ModelFeatureRenderer.CrumblingOverlay c) {}
		@Override public void submitMovingBlock(PoseStack ps, MovingBlockRenderState s, int l) {}
		@Override public void submitBlockModel(PoseStack ps, RenderType rt, List<BlockStateModelPart> p, int[] t, int l, int o, int out) {}
		@Override public void submitBreakingBlockModel(PoseStack ps, List<BlockStateModelPart> p, int s, boolean f) {}
		@Override public void submitShapeOutline(PoseStack ps, VoxelShape sh, RenderType rt, int c, float lw, boolean dt) {}
		@Override public void submitItem(PoseStack ps, ItemDisplayContext ctx, int l, int o, int out, int[] t, net.minecraft.client.resources.model.geometry.ItemQuads q, ItemStackRenderState.FoilType f) {}
		@Override public void submitCustomGeometry(PoseStack ps, RenderType rt, CustomGeometryRenderer r) {}
		@Override public void submitQuadParticleGroup(QuadParticleRenderState s) {}
		@Override public void submitGizmoPrimitives(DrawableGizmoPrimitives.Group g, CameraRenderState c, boolean dt) {}
	}
}
