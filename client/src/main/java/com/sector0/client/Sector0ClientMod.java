package com.sector0.client;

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

	public static ClientWorldState worldState() {
		return WORLD_STATE;
	}

	public static VehicleAssetRegistry assetRegistry() {
		return ASSET_REGISTRY;
	}

	@Override
	public void onInitializeClient() {
		Sector0Network.register(WORLD_STATE);
		Sector0WorldRenderer.register(WORLD_STATE, ASSET_REGISTRY);
		ClientTickEvents.END_CLIENT_TICK.register(client -> {
			if (client.level != null && !client.isPaused()) {
				WORLD_STATE.tick(0.05f, new LevelSolidBlockQuery(client.level));
			}
		});
		LOGGER.info("Sector-0 Fabric client initialized");
	}
}
