package com.sector0.client.mixin;

import net.minecraft.client.Options;
import org.objectweb.asm.Opcodes;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.ModifyArg;
import org.spongepowered.asm.mixin.injection.Slice;

/**
 * Expands the client render distance slider ceiling from 32/16 chunks to 64/32 chunks
 * so high-altitude reconnaissance and long-range FPV flights can load distant terrain cleanly.
 */
@Mixin(Options.class)
public abstract class OptionsMixin {
	private static final int SECTOR0_MAX_RENDER_DISTANCE_HIGH_MEM = 64;
	private static final int SECTOR0_MAX_RENDER_DISTANCE_LOW_MEM = 32;

	@ModifyArg(
		method = "<init>",
		at = @At(
			value = "INVOKE",
			target = "Lnet/minecraft/client/OptionInstance$IntRange;<init>(IIZ)V"
		),
		slice = @Slice(
			from = @At(value = "CONSTANT", args = "stringValue=options.renderDistance"),
			to = @At(
				value = "FIELD",
				target = "Lnet/minecraft/client/Options;renderDistance:Lnet/minecraft/client/OptionInstance;",
				opcode = Opcodes.PUTFIELD
			)
		),
		index = 1
	)
	private int sector0$expandMaxRenderDistance(int vanillaMax) {
		return vanillaMax >= 32
			? SECTOR0_MAX_RENDER_DISTANCE_HIGH_MEM
			: SECTOR0_MAX_RENDER_DISTANCE_LOW_MEM;
	}
}
