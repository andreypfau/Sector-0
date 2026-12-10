package com.sector0.client.medical.ui;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.MedicalRespawnRequest;
import java.util.Locale;
import java.util.Objects;
import java.util.function.Consumer;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.screens.PauseScreen;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.network.chat.Component;

/**
 * Battlefield KIA overlay shown while the player watches their live PBD ragdoll,
 * exposing an immediately clickable {@code [Возродиться]} button sending {@link MedicalRespawnRequest}.
 */
public final class MedicalDeathOverlay extends Screen {
	public static final float RESPAWN_DELAY_S = 0.0f;
	private static final long RESPAWN_RETRY_TIMEOUT_MS = 1000L;

	private Button respawnButton;
	private long respawnSentAtMs;

	public MedicalDeathOverlay() {
		super(Component.literal("Убит в бою"));
	}

	public static boolean isRespawnEnabled(float deathElapsedS) {
		return Float.isFinite(deathElapsedS) && deathElapsedS >= RESPAWN_DELAY_S;
	}

	public static float remainingCountdownS(float deathElapsedS) {
		if (!Float.isFinite(deathElapsedS) || deathElapsedS <= 0.0f) {
			return RESPAWN_DELAY_S;
		}
		return Math.max(0.0f, RESPAWN_DELAY_S - deathElapsedS);
	}

	public static boolean tryTriggerRespawn(float deathElapsedS, Consumer<ClientMessage> sender) {
		Objects.requireNonNull(sender, "sender");
		if (!isRespawnEnabled(deathElapsedS)) {
			return false;
		}
		sender.accept(new MedicalRespawnRequest());
		return true;
	}

	@Override
	public boolean isPauseScreen() {
		return false;
	}

	@Override
	public boolean shouldCloseOnEsc() {
		return false;
	}

	@Override
	public boolean keyPressed(KeyEvent event) {
		if (event != null && event.isEscape() && this.minecraft != null) {
			this.minecraft.gui.setScreen(new PauseScreen(true));
			return true;
		}
		return super.keyPressed(event);
	}

	@Override
	protected void init() {
		int cx = this.width / 2;
		int btnW = 160;
		int btnH = 22;
		int btnY = this.height - 62;
		this.respawnButton = this.addRenderableWidget(
			Button.builder(Component.literal("Возродиться"), btn -> {
				long nowMs = System.currentTimeMillis();
				if (respawnSentAtMs > 0L && (nowMs - respawnSentAtMs) < RESPAWN_RETRY_TIMEOUT_MS) {
					return;
				}
				float elapsed = currentDeathElapsedS();
				if (tryTriggerRespawn(elapsed, Sector0Network::send)) {
					respawnSentAtMs = nowMs;
					btn.active = false;
					btn.setMessage(Component.literal("Возрождение..."));
				}
			}).bounds(cx - btnW / 2, btnY, btnW, btnH).build()
		);
		this.respawnButton.active = isRespawnEnabled(currentDeathElapsedS());
	}

	@Override
	public void tick() {
		super.tick();
		MedicalDetailedState det = Sector0ClientMod.worldState().localDetailedMedical().orElse(null);
		if (det != null && det.lifeState() != LifeStateKind.DEAD) {
			if (this.minecraft != null) {
				this.minecraft.gui.setScreen(null);
			}
			return;
		}
		float elapsed = currentDeathElapsedS();
		long nowMs = System.currentTimeMillis();
		if (respawnSentAtMs > 0L && (nowMs - respawnSentAtMs) >= RESPAWN_RETRY_TIMEOUT_MS) {
			respawnSentAtMs = 0L;
		}
		if (this.respawnButton != null) {
			boolean awaitingAck = respawnSentAtMs > 0L;
			boolean ready = !awaitingAck && isRespawnEnabled(elapsed);
			this.respawnButton.active = ready;
			if (awaitingAck) {
				this.respawnButton.setMessage(Component.literal("Возрождение..."));
			} else if (ready) {
				this.respawnButton.setMessage(Component.literal("Возродиться"));
			} else {
				this.respawnButton.setMessage(Component.literal(String.format(Locale.ROOT, "Возрождение (%.1f с)", remainingCountdownS(elapsed))));
			}
		}
	}

	@Override
	public void extractBackground(GuiGraphicsExtractor gfx) {
		// Translucent letterbox bars in extractRenderState frame the live battlefield ragdoll.
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		// Translucent dark crimson top/bottom letterbox framing the battlefield ragdoll without hiding it.
		gfx.fill(0, 0, this.width, 44, 0xA8160608);
		gfx.fill(0, this.height - 82, this.width, this.height, 0xB80A0D12);
		gfx.horizontalLine(0, this.width - 1, 44, 0xCCA8322E);
		gfx.horizontalLine(0, this.width - 1, this.height - 82, 0x88A8322E);

		gfx.centeredText(this.font, "ВЫ ПОГИБЛИ", this.width / 2, 12, 0xFFE84848);
		float rem = remainingCountdownS(currentDeathElapsedS());
		String sub = rem > 0.05f
			? String.format(Locale.ROOT, "Возрождение доступно через %.1f с", rem)
			: "Нажмите кнопку ниже для возврата на базу";
		gfx.centeredText(this.font, sub, this.width / 2, 26, 0xFFC8CDD2);
		super.extractRenderState(gfx);
	}

	private static float currentDeathElapsedS() {
		return Sector0ClientMod.worldState()
			.localDetailedMedical()
			.map(MedicalDetailedState::deathElapsedS)
			.orElse(0.0f);
	}
}
