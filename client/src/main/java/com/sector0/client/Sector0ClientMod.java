package com.sector0.client;

import com.sector0.client.net.Sector0Network;
import com.sector0.client.state.ClientWorldState;
import net.fabricmc.api.ClientModInitializer;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

public final class Sector0ClientMod implements ClientModInitializer {
	public static final String MOD_ID = "sector0";
	private static final Logger LOGGER = LoggerFactory.getLogger(MOD_ID);
	private static final ClientWorldState WORLD_STATE = new ClientWorldState();

	public static ClientWorldState worldState() {
		return WORLD_STATE;
	}

	@Override
	public void onInitializeClient() {
		Sector0Network.register(WORLD_STATE);
		LOGGER.info("Sector-0 Fabric client initialized");
	}
}
