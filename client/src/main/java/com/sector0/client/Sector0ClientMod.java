package com.sector0.client;

import com.sector0.client.hud.Sector0HudRenderer;
import com.sector0.client.input.OpticsState;
import com.sector0.client.input.Sector0Keybinds;
import com.sector0.client.input.VehicleInputController;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.LevelSolidBlockQuery;
import com.sector0.client.state.ClientWorldState;
import net.fabricmc.api.ClientModInitializer;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

public final class Sector0ClientMod implements ClientModInitializer {
	public static final String MOD_ID = "sector0";
	private static final Logger LOGGER = LoggerFactory.getLogger(MOD_ID);
	private static final ClientWorldState WORLD_STATE = new ClientWorldState();
	private static final VehicleAssetRegistry ASSET_REGISTRY = new VehicleAssetRegistry();
	private static final OpticsState OPTICS_STATE = new OpticsState();
	private static final VehicleInputController INPUT_CONTROLLER = new VehicleInputController(
		WORLD_STATE, ASSET_REGISTRY, OPTICS_STATE, Sector0Network::send
	);

	public static ClientWorldState worldState() {
		return WORLD_STATE;
	}

	public static VehicleAssetRegistry assetRegistry() {
		return ASSET_REGISTRY;
	}

	public static OpticsState opticsState() {
		return OPTICS_STATE;
	}

	public static VehicleInputController inputController() {
		return INPUT_CONTROLLER;
	}

	@Override
	public void onInitializeClient() {
		Sector0Network.register(WORLD_STATE);
		Sector0WorldRenderer.register(WORLD_STATE, ASSET_REGISTRY);
		Sector0WorldRenderer.setFlirActiveSupplier(OPTICS_STATE::isFlirActive);
		Sector0Keybinds.register(WORLD_STATE, ASSET_REGISTRY, INPUT_CONTROLLER);
		Sector0HudRenderer.register(WORLD_STATE, ASSET_REGISTRY, OPTICS_STATE, INPUT_CONTROLLER);
		WORLD_STATE.addClearListener(OPTICS_STATE::resetAll);
		ClientTickEvents.END_CLIENT_TICK.register(client -> {
			if (client.player != null) {
				INPUT_CONTROLLER.setLocalPlayerEntityId(client.player.getId());
			}
			if (client.level != null && !client.isPaused()) {
				WORLD_STATE.tick(0.05f, new LevelSolidBlockQuery(client.level));
			}
		});
		LOGGER.info("Sector-0 Fabric client initialized");
	}
}
