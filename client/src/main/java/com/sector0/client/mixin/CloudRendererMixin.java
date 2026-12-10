package com.sector0.client.mixin;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.renderpearl.api.pipeline.BlendFunction;
import com.mojang.renderpearl.api.pipeline.ColorTargetState;
import com.mojang.renderpearl.api.pipeline.CompareOp;
import com.mojang.renderpearl.api.pipeline.DepthStencilState;
import com.mojang.renderpearl.api.pipeline.PrimitiveTopology;
import com.sector0.client.render.Sector0ShaderBridge;
import net.minecraft.client.renderer.BindGroupLayouts;
import net.minecraft.client.renderer.CloudRenderer;
import net.minecraft.client.renderer.pipeline.RenderPipelines;
import net.minecraft.resources.Identifier;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Redirect;

/**
 * In Classic Transparency ({@code improvedTransparency=false}), clouds draw directly into {@code minecraft:main}.
 * Writing cloud depth (~250..800 m) into {@code MainDepth} causes post-process atmospheric fog to paint
 * bright sky-fog in the exact silhouette of every cloud straight on top of closer {@code depthWrite=false} smoke plumes.
 * Keeping depth-test enabled while disabling depth-write for classic clouds preserves terrain/vehicle occlusion
 * while leaving {@code MainDepth} clean for smoke and atmospheric fog (OIT cloud pass stays untouched).
 */
@Mixin(CloudRenderer.class)
public abstract class CloudRendererMixin {
	@Unique
	private static volatile RenderPipeline sector0$classicCloudsFancy;
	@Unique
	private static volatile RenderPipeline sector0$classicCloudsFlat;

	@Redirect(
		method = "render(Lnet/minecraft/client/CloudStatus;Lcom/mojang/renderpearl/api/commands/RenderPass;)V",
		at = @At(
			value = "INVOKE",
			target = "Lnet/minecraft/client/renderer/pipeline/RenderPipelines;clouds(Lnet/minecraft/client/renderer/pipeline/RenderPipelines$CloudParameters;)Lcom/mojang/blaze3d/pipeline/RenderPipeline;"
		)
	)
	private RenderPipeline sector0$useNoDepthWriteClassicClouds(RenderPipelines.CloudParameters params) {
		if (!Sector0ShaderBridge.renderingClassicClouds) {
			return RenderPipelines.clouds(params);
		}
		boolean cull = params.hasBackFaceCulling();
		RenderPipeline cached = cull ? sector0$classicCloudsFancy : sector0$classicCloudsFlat;
		if (cached != null) {
			return cached;
		}
		RenderPipeline built = RenderPipeline.builder(RenderPipelines.GLOBALS_SNIPPET)
			.withVertexShader("core/clouds")
			.withFragmentShader("core/clouds")
			.withColorTargetState(new ColorTargetState(BlendFunction.TRANSLUCENT))
			.withPrimitiveTopology(PrimitiveTopology.QUADS)
			.withBindGroupLayout(BindGroupLayouts.PROJECTION)
			.withBindGroupLayout(BindGroupLayouts.DYNAMIC_TRANSFORMS)
			.withBindGroupLayout(BindGroupLayouts.FOG)
			.withBindGroupLayout(BindGroupLayouts.CLOUD_INFO)
			.withDepthStencilState(new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, false))
			.withCull(cull)
			.withLocation(Identifier.fromNamespaceAndPath(
				"sector0",
				cull ? "pipeline/clouds_no_depth_write" : "pipeline/clouds_flat_no_depth_write"
			))
			.build();
		if (cull) {
			sector0$classicCloudsFancy = built;
		} else {
			sector0$classicCloudsFlat = built;
		}
		return built;
	}
}
