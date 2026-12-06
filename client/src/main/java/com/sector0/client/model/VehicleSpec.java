package com.sector0.client.model;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Objects;
import java.util.Optional;

/**
 * Complete vehicle data specification parsed from {@code .sector0.json}.
 * Mirrors {@code crates/sector0_data/src/{vehicle.rs,armor.rs,ammo.rs}}.
 */
public record VehicleSpec(
	String id,
	String displayName,
	NationId nation,
	float unitsPerMeter,
	MobilitySpec mobility,
	TurretDef turret,
	TrackSideDef tracksLeft,
	TrackSideDef tracksRight,
	List<ArmorPlateDef> armorPlates,
	List<ModuleDef> modules,
	List<SeatDef> seats,
	List<OpticDef> optics,
	List<HeadlightDef> headlights,
	List<WeaponDef> weapons,
	List<ShellDef> shells,
	List<SmokeLauncherDef> smokeLaunchers,
	List<ExhaustDef> exhausts
) {
	public VehicleSpec {
		id = Objects.requireNonNull(id, "id");
		displayName = Objects.requireNonNull(displayName, "displayName");
		nation = nation != null ? nation : NationId.USA;
		mobility = Objects.requireNonNull(mobility, "mobility");
		turret = Objects.requireNonNull(turret, "turret");
		tracksLeft = Objects.requireNonNull(tracksLeft, "tracksLeft");
		tracksRight = Objects.requireNonNull(tracksRight, "tracksRight");
		armorPlates = List.copyOf(Objects.requireNonNull(armorPlates, "armorPlates"));
		modules = List.copyOf(Objects.requireNonNull(modules, "modules"));
		seats = List.copyOf(Objects.requireNonNull(seats, "seats"));
		optics = List.copyOf(Objects.requireNonNull(optics, "optics"));
		headlights = List.copyOf(Objects.requireNonNull(headlights, "headlights"));
		weapons = List.copyOf(Objects.requireNonNull(weapons, "weapons"));
		shells = List.copyOf(Objects.requireNonNull(shells, "shells"));
		smokeLaunchers = List.copyOf(Objects.requireNonNull(smokeLaunchers, "smokeLaunchers"));
		exhausts = List.copyOf(Objects.requireNonNull(exhausts, "exhausts"));
	}

	public Optional<ShellDef> findShell(String shellId) {
		for (ShellDef s : shells) {
			if (s.id().equals(shellId)) {
				return Optional.of(s);
			}
		}
		return Optional.empty();
	}

	public Optional<WeaponDef> findWeapon(String weaponId) {
		for (WeaponDef w : weapons) {
			if (w.id().equals(weaponId)) {
				return Optional.of(w);
			}
		}
		return Optional.empty();
	}

	public Optional<ArmorPlateDef> findPlate(String plateId) {
		for (ArmorPlateDef p : armorPlates) {
			if (p.id().equals(plateId)) {
				return Optional.of(p);
			}
		}
		return Optional.empty();
	}

	public Optional<ModuleDef> findModule(String moduleId) {
		for (ModuleDef m : modules) {
			if (m.id().equals(moduleId)) {
				return Optional.of(m);
			}
		}
		return Optional.empty();
	}

	public Optional<OpticDef> findOptic(String opticId) {
		for (OpticDef o : optics) {
			if (o.id().equals(opticId)) {
				return Optional.of(o);
			}
		}
		return Optional.empty();
	}

	public Optional<SeatDef> findSeat(String seatId) {
		for (SeatDef s : seats) {
			if (s.id().equals(seatId)) {
				return Optional.of(s);
			}
		}
		return Optional.empty();
	}

	public enum ArmorMaterial {
		RHA, COMPOSITE, ERA, SPACED, STRUCTURAL;

		public static ArmorMaterial parse(String raw) {
			return parseEnum(ArmorMaterial.class, raw);
		}
	}

	public enum EngineKind {
		TURBINE, DIESEL;

		public static EngineKind parse(String raw) {
			return parseEnum(EngineKind.class, raw);
		}
	}

	public enum NationId {
		USA, RU, DE;

		public static NationId parse(String raw) {
			return parseEnum(NationId.class, raw);
		}
	}

	public enum ReticleStyle {
		NATO_ABRAMS, NATO_LEOPARD, RU_SOSNA, RU_TSHSM;

		public static ReticleStyle parse(String raw) {
			return parseEnum(ReticleStyle.class, raw);
		}
	}

	public enum ModuleKind {
		AMMO_RACK, BREECH, CANNON_BARREL, OPTICS, ENGINE, TRANSMISSION, FUEL_TANK, TURRET_RING, TURRET_DRIVE,
		DRIVER, GUNNER, LOADER, COMMANDER;

		public boolean isCrew() {
			return this == DRIVER || this == GUNNER || this == LOADER || this == COMMANDER;
		}

		public static ModuleKind parse(String raw) {
			return parseEnum(ModuleKind.class, raw);
		}
	}

	public enum SeatRole {
		DRIVER_MAIN, RCWS_MG, GUNNER_OVERRIDE, COMMANDER_SIGHT;

		public static SeatRole parse(String raw) {
			return parseEnum(SeatRole.class, raw);
		}
	}

	public enum WeaponRole {
		MAIN_CANNON, COAX_MG, RCWS_MG;

		public static WeaponRole parse(String raw) {
			return parseEnum(WeaponRole.class, raw);
		}
	}

	public enum ShellKind {
		APFSDS, HEAT, HE, APHE, BULLET;

		public static ShellKind parse(String raw) {
			return parseEnum(ShellKind.class, raw);
		}
	}

	public record MobilitySpec(
		float massTons,
		float enginePowerHp,
		float maxForwardSpeedMps,
		float maxReverseSpeedMps,
		float neutralSteerDegPerSec,
		float suspensionStiffness,
		float suspensionDamping,
		float[] hullHalfExtentsU,
		EngineKind engineKind,
		boolean canNeutralSteer,
		boolean hasEss
	) {
		public MobilitySpec {
			hullHalfExtentsU = copyVec(hullHalfExtentsU, 3, "hullHalfExtentsU");
			engineKind = engineKind != null ? engineKind : EngineKind.DIESEL;
		}

		@Override
		public float[] hullHalfExtentsU() {
			return hullHalfExtentsU.clone();
		}
	}

	public record TurretDef(
		String yawBone,
		String pitchBone,
		float maxTraverseDegPerSec,
		float maxElevationDegPerSec,
		float minPitchDeg,
		float maxPitchDeg,
		float engineDeckMinPitchDeg,
		float engineDeckArcHalfDeg,
		boolean hasStabilizer,
		String rcwsYawBone,
		String rcwsPitchBone,
		float rcwsTraverseDegPerSec,
		float rcwsMinPitchDeg,
		float rcwsMaxPitchDeg,
		boolean rcwsStabilized
	) {
		public TurretDef {
			yawBone = Objects.requireNonNull(yawBone, "yawBone");
			pitchBone = Objects.requireNonNull(pitchBone, "pitchBone");
		}
	}

	public record TrackLinkDef(
		float[] size,
		float[] uvOrigin,
		float[] uvSize,
		float linkSpacing
	) {
		public TrackLinkDef {
			size = copyVec(size, 3, "size");
			uvOrigin = copyVec(uvOrigin, 2, "uvOrigin");
			uvSize = copyVec(uvSize, 2, "uvSize");
		}

		@Override
		public float[] size() {
			return size.clone();
		}

		@Override
		public float[] uvOrigin() {
			return uvOrigin.clone();
		}

		@Override
		public float[] uvSize() {
			return uvSize.clone();
		}
	}

	public record TrackSideDef(
		String rootBone,
		String beltBoneToHide,
		String idlerBone,
		float[] idlerCenter,
		float idlerRadius,
		String sprocketBone,
		float[] sprocketCenter,
		float sprocketRadius,
		List<String> roadwheelBones,
		List<float[]> roadwheelCenters,
		float roadwheelRadius,
		float suspensionTravelUp,
		float suspensionTravelDown,
		float upperSag,
		TrackLinkDef link
	) {
		public TrackSideDef {
			rootBone = Objects.requireNonNull(rootBone, "rootBone");
			beltBoneToHide = Objects.requireNonNull(beltBoneToHide, "beltBoneToHide");
			idlerBone = Objects.requireNonNull(idlerBone, "idlerBone");
			idlerCenter = copyVec(idlerCenter, 3, "idlerCenter");
			sprocketBone = Objects.requireNonNull(sprocketBone, "sprocketBone");
			sprocketCenter = copyVec(sprocketCenter, 3, "sprocketCenter");
			roadwheelBones = List.copyOf(Objects.requireNonNull(roadwheelBones, "roadwheelBones"));
			Objects.requireNonNull(roadwheelCenters, "roadwheelCenters");
			List<float[]> copied = new ArrayList<>(roadwheelCenters.size());
			for (float[] c : roadwheelCenters) {
				copied.add(copyVec(c, 3, "roadwheelCenter"));
			}
			roadwheelCenters = List.copyOf(copied);
			link = Objects.requireNonNull(link, "link");
		}

		@Override
		public float[] idlerCenter() {
			return idlerCenter.clone();
		}

		@Override
		public float[] sprocketCenter() {
			return sprocketCenter.clone();
		}
	}

	public record ArmorPlateDef(
		String id,
		String parentBone,
		float[] center,
		float[] halfExtents,
		float[] rotationDeg,
		float thicknessMm,
		ArmorMaterial material,
		float keMult,
		float ceMult,
		int eraCharges,
		boolean blastDoor
	) {
		public ArmorPlateDef {
			id = Objects.requireNonNull(id, "id");
			parentBone = Objects.requireNonNull(parentBone, "parentBone");
			center = copyVec(center, 3, "center");
			halfExtents = copyVec(halfExtents, 3, "halfExtents");
			rotationDeg = copyVec(rotationDeg, 3, "rotationDeg");
			material = Objects.requireNonNull(material, "material");
		}

		@Override
		public float[] center() {
			return center.clone();
		}

		@Override
		public float[] halfExtents() {
			return halfExtents.clone();
		}

		@Override
		public float[] rotationDeg() {
			return rotationDeg.clone();
		}
	}

	public record ModuleDef(
		String id,
		ModuleKind kind,
		String parentBone,
		float[] center,
		float[] halfExtents,
		float[] rotationDeg,
		float hp,
		boolean blowoutPanel,
		String blastDoorId,
		int ammoCapacity,
		boolean isReadyRack
	) {
		public ModuleDef {
			id = Objects.requireNonNull(id, "id");
			kind = Objects.requireNonNull(kind, "kind");
			parentBone = Objects.requireNonNull(parentBone, "parentBone");
			center = copyVec(center, 3, "center");
			halfExtents = copyVec(halfExtents, 3, "halfExtents");
			rotationDeg = copyVec(rotationDeg, 3, "rotationDeg");
		}

		@Override
		public float[] center() {
			return center.clone();
		}

		@Override
		public float[] halfExtents() {
			return halfExtents.clone();
		}

		@Override
		public float[] rotationDeg() {
			return rotationDeg.clone();
		}
	}

	public record SeatDef(
		String id,
		SeatRole role,
		String parentBone,
		float[] eyePos,
		float[] seatPos,
		String opticId
	) {
		public SeatDef {
			id = Objects.requireNonNull(id, "id");
			role = Objects.requireNonNull(role, "role");
			parentBone = Objects.requireNonNull(parentBone, "parentBone");
			eyePos = copyVec(eyePos, 3, "eyePos");
			seatPos = copyVec(seatPos, 3, "seatPos");
		}

		@Override
		public float[] eyePos() {
			return eyePos.clone();
		}

		@Override
		public float[] seatPos() {
			return seatPos.clone();
		}
	}

	public record OpticDef(
		String id,
		String parentBone,
		float[] pos,
		List<Float> zoomLevels,
		boolean hasFlir,
		boolean hasNvg,
		boolean hasLrf,
		int flirGen,
		ReticleStyle reticleStyle,
		boolean hasIrSpotlight
	) {
		public OpticDef {
			id = Objects.requireNonNull(id, "id");
			parentBone = Objects.requireNonNull(parentBone, "parentBone");
			pos = copyVec(pos, 3, "pos");
			zoomLevels = List.copyOf(Objects.requireNonNull(zoomLevels, "zoomLevels"));
			reticleStyle = reticleStyle != null ? reticleStyle : ReticleStyle.NATO_ABRAMS;
		}

		@Override
		public float[] pos() {
			return pos.clone();
		}
	}

	public record HeadlightDef(
		String id,
		String parentBone,
		float[] pos,
		float[] dir,
		float coneDeg,
		float rangeM
	) {
		public HeadlightDef {
			id = Objects.requireNonNull(id, "id");
			parentBone = Objects.requireNonNull(parentBone, "parentBone");
			pos = copyVec(pos, 3, "pos");
			dir = copyVec(dir, 3, "dir");
		}

		@Override
		public float[] pos() {
			return pos.clone();
		}

		@Override
		public float[] dir() {
			return dir.clone();
		}
	}

	public record WeaponDef(
		String id,
		String displayName,
		WeaponRole role,
		String parentBone,
		float[] muzzlePos,
		float[] muzzleDir,
		float[] casingEjectPos,
		float[] casingEjectDir,
		String heatBone,
		float heatPerShot,
		float coolRatePerSec,
		float reloadTimeS,
		float rpm,
		List<String> ammoIds,
		SeatRole seatControl,
		boolean fireWithSecondaryWhenUnmanned,
		int magCapacity,
		int reserveAmmo,
		float magReloadS,
		List<Integer> defaultShellWeights
	) {
		public WeaponDef {
			id = Objects.requireNonNull(id, "id");
			displayName = Objects.requireNonNull(displayName, "displayName");
			role = Objects.requireNonNull(role, "role");
			parentBone = Objects.requireNonNull(parentBone, "parentBone");
			muzzlePos = copyVec(muzzlePos, 3, "muzzlePos");
			muzzleDir = copyVec(muzzleDir, 3, "muzzleDir");
			casingEjectPos = casingEjectPos == null ? null : copyVec(casingEjectPos, 3, "casingEjectPos");
			casingEjectDir = casingEjectDir == null ? null : copyVec(casingEjectDir, 3, "casingEjectDir");
			ammoIds = List.copyOf(Objects.requireNonNull(ammoIds, "ammoIds"));
			seatControl = Objects.requireNonNull(seatControl, "seatControl");
			defaultShellWeights = defaultShellWeights == null ? List.of() : List.copyOf(defaultShellWeights);
		}

		@Override
		public float[] muzzlePos() {
			return muzzlePos.clone();
		}

		@Override
		public float[] muzzleDir() {
			return muzzleDir.clone();
		}

		@Override
		public float[] casingEjectPos() {
			return casingEjectPos == null ? null : casingEjectPos.clone();
		}

		@Override
		public float[] casingEjectDir() {
			return casingEjectDir == null ? null : casingEjectDir.clone();
		}
	}

	public record ShellDef(
		String id,
		String displayName,
		ShellKind kind,
		float caliberMm,
		float massKg,
		float muzzleVelocityMps,
		float pen0degMm,
		float pen60degMm,
		float normalizationDeg,
		float ricochetStartDeg,
		float ricochetGuaranteedDeg,
		float explosiveMassKg,
		float blastRadiusM,
		float spallConeDeg,
		int spallRays,
		float dragCoeff
	) {
		public ShellDef {
			id = Objects.requireNonNull(id, "id");
			displayName = Objects.requireNonNull(displayName, "displayName");
			kind = Objects.requireNonNull(kind, "kind");
		}
	}

	public record SmokeLauncherDef(
		String id,
		String parentBone,
		float[] pos,
		float[] dir,
		int charges
	) {
		public SmokeLauncherDef {
			id = Objects.requireNonNull(id, "id");
			parentBone = Objects.requireNonNull(parentBone, "parentBone");
			pos = copyVec(pos, 3, "pos");
			dir = copyVec(dir, 3, "dir");
		}

		@Override
		public float[] pos() {
			return pos.clone();
		}

		@Override
		public float[] dir() {
			return dir.clone();
		}
	}

	public record ExhaustDef(
		String id,
		String parentBone,
		float[] pos,
		float[] dir
	) {
		public ExhaustDef {
			id = Objects.requireNonNull(id, "id");
			parentBone = Objects.requireNonNull(parentBone, "parentBone");
			pos = copyVec(pos, 3, "pos");
			dir = copyVec(dir, 3, "dir");
		}

		@Override
		public float[] pos() {
			return pos.clone();
		}

		@Override
		public float[] dir() {
			return dir.clone();
		}
	}

	private static float[] copyVec(float[] vec, int len, String name) {
		Objects.requireNonNull(vec, name);
		if (vec.length != len) {
			throw new IllegalArgumentException(name + " must have length " + len);
		}
		return vec.clone();
	}

	private static <E extends Enum<E>> E parseEnum(Class<E> type, String raw) {
		Objects.requireNonNull(raw, type.getSimpleName());
		try {
			return Enum.valueOf(type, raw.toUpperCase(Locale.ROOT));
		} catch (IllegalArgumentException ex) {
			throw new IllegalArgumentException("invalid " + type.getSimpleName() + ": " + raw, ex);
		}
	}
}
