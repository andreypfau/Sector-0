package com.sector0.client.state;

import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.TurretDetach;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import java.util.List;
import java.util.Objects;
import java.util.Optional;

/**
 * Client-side mirror of a spawned Sector-0 vehicle holding previous/current authoritative snapshots.
 */
public final class VehicleClientEntity {
	private final int vehicleId;
	private final String specId;
	private VehicleState prevState;
	private VehicleState currState;
	private long prevStateTimeMs;
	private long currStateTimeMs;
	private TurretDetach turretDetach;
	private DetachedTurretSim detachedTurretSim;

	public VehicleClientEntity(VehicleSpawn spawn, long nowMs) {
		Objects.requireNonNull(spawn, "spawn");
		this.vehicleId = spawn.vehicleId();
		this.specId = spawn.specId();
		VehicleState initial = new VehicleState(
			spawn.vehicleId(),
			0,
			spawn.pos(),
			new float[3],
			spawn.yawRad(),
			spawn.pitchRad(),
			spawn.rollRad(),
			spawn.turretYawRad(),
			spawn.turretPitchRad(),
			spawn.rcwsYawRad(),
			spawn.rcwsPitchRad(),
			(byte) 0,
			0.0f,
			new float[0],
			new float[0],
			0.0f,
			0.0f,
			0.0f,
			0.0f,
			new float[0],
			Optional.empty(),
			1.0f,
			Optional.empty(),
			0,
			0,
			0,
			0,
			0,
			0,
			0,
			List.of()
		);
		this.prevState = initial;
		this.currState = initial;
		this.prevStateTimeMs = nowMs;
		this.currStateTimeMs = nowMs;
	}

	public int vehicleId() {
		return vehicleId;
	}

	public String specId() {
		return specId;
	}

	public VehicleState prevState() {
		return prevState;
	}

	public VehicleState currState() {
		return currState;
	}

	public long prevStateTimeMs() {
		return prevStateTimeMs;
	}

	public long currStateTimeMs() {
		return currStateTimeMs;
	}

	public Optional<TurretDetach> turretDetach() {
		return Optional.ofNullable(turretDetach);
	}

	public Optional<DetachedTurretSim> detachedTurretSim() {
		return Optional.ofNullable(detachedTurretSim);
	}

	public boolean isTurretDetached() {
		return (currState.flags() & Sector0Flags.FLAG_TURRET_DETACHED) != 0 || turretDetach != null;
	}

	public boolean isKnockedOut() {
		return (currState.flags() & Sector0Flags.FLAG_KNOCKED_OUT) != 0;
	}

	public void applyState(VehicleState next, long nowMs) {
		this.prevState = this.currState;
		this.currState = Objects.requireNonNull(next, "next");
		this.prevStateTimeMs = this.currStateTimeMs;
		this.currStateTimeMs = nowMs;
	}

	public void applyTurretDetach(TurretDetach detach) {
		this.turretDetach = Objects.requireNonNull(detach, "detach");
		this.detachedTurretSim = DetachedTurretSim.fromMessage(detach);
	}
}
