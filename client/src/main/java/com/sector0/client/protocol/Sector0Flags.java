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

	public static final int UAV_FLAG_RATO_ATTACHED = 1 << 0;
	public static final int UAV_FLAG_ENGINE_DAMAGED = 1 << 1;
	public static final int UAV_FLAG_WING_LEFT_DESTROYED = 1 << 2;
	public static final int UAV_FLAG_WING_RIGHT_DESTROYED = 1 << 3;
	public static final int UAV_FLAG_ON_FIRE = 1 << 4;
	public static final int UAV_FLAG_FUEL_LEAK = 1 << 5;
	public static final int UAV_FLAG_WARHEAD_ARMED = 1 << 6;
	public static final int UAV_FLAG_FIBER_OPTIC = 1 << 7;
	public static final int UAV_FLAG_OPTICAL_LOCK = 1 << 8;
	public static final int UAV_FLAG_PAYLOAD_ATTACHED = 1 << 9;
	public static final int UAV_FLAG_FLIR_FEED = 1 << 10;
	public static final int UAV_FLAG_EW_DEGRADED = 1 << 11;
	public static final int UAV_FLAG_EW_LOST_LINK = 1 << 12;
	public static final int UAV_FLAG_OPERATOR_LIVE = 1 << 13;
	public static final int UAV_FLAG_ACRO_MODE = 1 << 14;

	public static final int FPV_INPUT_FLAG_DETONATE_MANUAL = 1 << 0;
	public static final int FPV_INPUT_FLAG_RTH_REQUEST = 1 << 1;
	public static final int FPV_INPUT_FLAG_MOTORS_ARMED = 1 << 2;
	public static final int FPV_FLAG_MOTORS_ARMED = FPV_INPUT_FLAG_MOTORS_ARMED;

	public static final int UAV_ACTION_PLACE_QUAD_GROUND = 6;
	public static final int UAV_CMD_RTH = 3;
	public static final int UAV_PHASE_GROUNDED_IDLE = 11;

	public static final int SPOT_FLAG_FROM_UAV = 1 << 0;

	private Sector0Flags() {
	}
}
