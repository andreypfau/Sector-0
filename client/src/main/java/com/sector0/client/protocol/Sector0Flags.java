package com.sector0.client.protocol;

/**
 * Bitmasks matching {@code VehicleStateMsg::flags} and {@code crew_alive_mask} in {@code sector0_protocol}.
 */
public final class Sector0Flags {
	public static final int FLAG_HEADLIGHTS = 1 << 0;
	public static final int FLAG_STABILIZER = 1 << 1;
	public static final int FLAG_FIRE_ACTIVE = 1 << 2;
	public static final int FLAG_BLOWOUT_VENTING = 1 << 3;
	public static final int FLAG_KNOCKED_OUT = 1 << 4;
	public static final int FLAG_TURRET_DETACHED = 1 << 5;
	public static final int FLAG_ENGINE_DISABLED = 1 << 6;
	public static final int FLAG_TRANSMISSION_DISABLED = 1 << 7;
	public static final int FLAG_BREECH_DISABLED = 1 << 8;
	public static final int FLAG_TURRET_RING_DISABLED = 1 << 9;
	public static final int FLAG_ESS_ACTIVE = 1 << 10;
	public static final int FLAG_REPAIRING = 1 << 11;
	public static final int FLAG_BARREL_RUPTURED = 1 << 12;
	public static final int FLAG_OPTICS_DAMAGED = 1 << 13;
	public static final int FLAG_IR_SPOTLIGHT = 1 << 14;
	public static final int FLAG_HUNTER_KILLER = 1 << 15;

	public static final int EXT_FLAG_DEPLOYING = 1 << 0;
	public static final int EXT_FLAG_DEPLOYED = 1 << 1;
	public static final int EXT_FLAG_UNDEPLOYING = 1 << 2;
	public static final int EXT_FLAG_CAB_HAZARD = 1 << 3;
	public static final int EXT_FLAG_MRSI_ACTIVE = 1 << 4;
	public static final int EXT_FLAG_SALVO_ACTIVE = 1 << 5;
	public static final int EXT_FLAG_POD_RELOADING = 1 << 6;
	public static final int EXT_FLAG_FCC_DISABLED = 1 << 7;
	public static final int EXT_FLAG_JACK_DISABLED = 1 << 8;
	public static final int EXT_FLAG_POD_DISABLED = 1 << 9;
	public static final int EXT_FLAG_EW_JAMMER_MOUNTED = 1 << 10;

	public static final int CREW_DRIVER = 1 << 0;
	public static final int CREW_GUNNER = 1 << 1;
	public static final int CREW_LOADER = 1 << 2;
	public static final int CREW_COMMANDER = 1 << 3;

	private Sector0Flags() {
	}
}
