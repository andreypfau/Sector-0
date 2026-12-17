package com.sector0.client.protocol;

/**
 * Exact frame and collection bounds matching {@code crates/sector0_protocol/src/{lib.rs,limits.rs}}.
 */
public final class Sector0Limits {
	public static final String CHANNEL = "sector0:v1";
	public static final int PROTOCOL_VERSION = 2;

	public static final int MAX_SERVERBOUND_FRAME = 32_767;
	public static final int MAX_CLIENTBOUND_FRAME = 262_144;
	public static final String ENVIRONMENT_CHANNEL = "sector0:environment_v1";
	public static final int MAX_ENVIRONMENT_CLOUDS = 48;
	public static final int MAX_FOOTPRINTS = 512;
	public static final int MAX_TRAIL_BYTES = 18 + (41 + 4) * MAX_FOOTPRINTS;
	public static final int DENSITY_CELLS = 8 * 8 * 8;
	public static final int MAX_ENVIRONMENT_BYTES = 14 + (56 + DENSITY_CELLS) * MAX_ENVIRONMENT_CLOUDS;

	public static final int MAX_STR_LEN = 128;
	public static final int MAX_WHEELS_PER_SIDE = 16;
	public static final int MAX_BARREL_HEATS = 8;
	public static final int MAX_MODULE_STATES = 64;
	public static final int MAX_PATH_POINTS = 32;
	public static final int MAX_SPALL_RAYS = 128;
	public static final int MAX_MODULE_DELTAS = 64;
	public static final int MAX_DECAL_BATCH = 2048;
	public static final int MAX_RAGDOLL_NPCS = 32;
	public static final int MAX_AMMO_SLOTS = 8;
	public static final int MAX_WEAPONS = 8;
	public static final int MAX_EXTRA_TARGETS = 6;
	public static final int MAX_MRSI_ROUNDS = 4;
	public static final int MAX_MAP_BLIPS = 64;
	public static final int MAX_LASER_SPOTS = 16;
	public static final int MAX_GUIDED_UPDATES = 32;
	public static final int MAX_MAP_TILE_REQUESTS = 16;
	public static final int MAX_MAP_TILE_BYTES = 16_384;
	public static final int MAX_ORDNANCE_ID_LEN = 64;

	public static final int MAX_SPECTRUM_PEAKS = 16;
	public static final int MAX_JAMMED_BANDS = 8;
	public static final int MAX_NEARBY_VEHICLE_RADIOS = 16;
	public static final int MAX_PEER_RADIO_VISUALS = 32;
	public static final int MAX_RADIO_JAMMERS = 32;
	public static final int RADIO_FREQ_MIN_KHZ = 30_000;
	public static final int RADIO_FREQ_MAX_KHZ = 108_000;

	public static final int MAX_UAV_WAYPOINTS = 8;
	public static final int MAX_UAV_STATES = 16;
	public static final int MAX_FIBER_NODES = 96;
	public static final int MAX_FUEL_FIRE_PATCHES = 24;
	public static final int MAX_PEER_UAV_VISUALS = 32;
	public static final int MAX_WOUNDS_PER_ZONE = 4;
	public static final int MAX_MED_ITEM_ID_LEN = 32;

	public static final int MAX_MAG_ROUNDS = 100;
	public static final int MAX_ATTACH_ID_LEN = 48;
	public static final int MAX_WEAPON_ID_LEN = 48;

	private Sector0Limits() {
	}
}
