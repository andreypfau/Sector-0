package com.sector0.client.hud;

import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModelLoader;
import com.sector0.client.model.VehicleRigSolver;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ArmorMaterial;
import com.sector0.client.model.VehicleSpec.ArmorPlateDef;
import com.sector0.client.model.VehicleSpec.ModuleDef;
import com.sector0.client.model.VehicleSpec.ModuleKind;
import com.sector0.client.model.VehicleSpec.ShellDef;
import com.sector0.client.model.VehicleSpec.ShellKind;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import java.util.Map;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Pure-Java War Thunder-style armor penetration indicator evaluator mirroring
 * {@code crates/sector0_ballistics/src/{armor_trace.rs,damage.rs}}.
 * Evaluates a gun aim ray against alive enemy vehicles' posed armor OBBs, ERA depletion state,
 * impact obliquity, ricochet thresholds, and heavy HE adjacent thin-plate overpressure.
 */
public final class ArmorPenetrationPreview {
	public static final int COLOR_PEN_GREEN = 0xFF38FF52;
	public static final int COLOR_PEN_YELLOW = 0xFFFFD22E;
	public static final int COLOR_PEN_RED = 0xFFFF3838;

	public enum PenVerdict {
		NONE,
		GREEN,
		YELLOW,
		RED
	}

	public record PreviewResult(
		PenVerdict verdict,
		double hitDistM,
		float effectiveArmorMm,
		float penetrationMm,
		float incidenceDeg
	) {
		public static final PreviewResult MISS = new PreviewResult(PenVerdict.NONE, Double.POSITIVE_INFINITY, 0.0f, 0.0f, 0.0f);
	}

	public record TargetSnapshot(
		VehicleSpec spec,
		GeoModel geo,
		double posX,
		double posY,
		double posZ,
		Quaternionf chassisRot,
		Map<String, Matrix4f> hullBones,
		int eraDepletedMask
	) {
		public static TargetSnapshot fromPose(
			VehicleSpec spec,
			GeoModel geo,
			double[] pos,
			Quaternionf chassisRot,
			float turretYawRad,
			float turretPitchRad,
			float rcwsYawRad,
			float rcwsPitchRad,
			boolean turretDetached,
			int eraDepletedMask
		) {
			VehicleRigSolver.RigPose rig = new VehicleRigSolver.RigPose(
				turretYawRad, turretPitchRad, rcwsYawRad, rcwsPitchRad,
				new float[0], new float[0], 0.0f, 0.0f, turretDetached
			);
			Map<String, Matrix4f> bones = VehicleRigSolver.solveHullLocalBones(geo, spec, rig);
			return new TargetSnapshot(spec, geo, pos[0], pos[1], pos[2], new Quaternionf(chassisRot), bones, eraDepletedMask);
		}
	}

	private record PlateRayHit(
		int plateIndex,
		float tEnter,
		float tExit,
		Vector3f entryHull,
		Vector3f normalHull,
		float incidenceDeg
	) {
	}

	private record ObbHit(float tEnter, float tExit, Vector3f normalHull) {
	}

	private ArmorPenetrationPreview() {
	}

	public static int colorForVerdict(PenVerdict verdict, int fallbackColor) {
		if (verdict == null) {
			return fallbackColor;
		}
		return switch (verdict) {
			case GREEN -> COLOR_PEN_GREEN;
			case YELLOW -> COLOR_PEN_YELLOW;
			case RED -> COLOR_PEN_RED;
			case NONE -> fallbackColor;
		};
	}

	/**
	 * Evaluates the gun boresight ray against all supplied alive non-self vehicles up to {@code maxDistM}.
	 */
	public static PreviewResult evaluateAimRay(
		double originX,
		double originY,
		double originZ,
		float dirX,
		float dirY,
		float dirZ,
		double maxDistM,
		ShellDef shell,
		List<TargetSnapshot> targets
	) {
		if (shell == null || targets == null || targets.isEmpty() || !Double.isFinite(maxDistM) || maxDistM <= 0.0) {
			return PreviewResult.MISS;
		}
		float dLen = (float) Math.sqrt(dirX * dirX + dirY * dirY + dirZ * dirZ);
		if (!Float.isFinite(dLen) || dLen < 1e-6f) {
			return PreviewResult.MISS;
		}
		float ux = dirX / dLen;
		float uy = dirY / dLen;
		float uz = dirZ / dLen;

		PreviewResult best = PreviewResult.MISS;
		Quaternionf invChassis = new Quaternionf();
		Vector3f originHull = new Vector3f();
		Vector3f dirHull = new Vector3f();

		for (TargetSnapshot target : targets) {
			if (target == null || target.spec() == null || target.hullBones() == null) {
				continue;
			}
			// Broadphase sphere check centered on hull (+1.5 m Y, 9.5 m radius).
			double bx = target.posX() - originX;
			double by = (target.posY() + 1.5) - originY;
			double bz = target.posZ() - originZ;
			double proj = bx * ux + by * uy + bz * uz;
			if (proj < -9.5 || proj > Math.min(maxDistM, best.hitDistM()) + 9.5) {
				continue;
			}
			double perpSq = (bx * bx + by * by + bz * bz) - proj * proj;
			if (perpSq > 90.25) {
				continue;
			}

			target.chassisRot().conjugate(invChassis);
			originHull.set(
				(float) (originX - target.posX()),
				(float) (originY - target.posY()),
				(float) (originZ - target.posZ())
			);
			invChassis.transform(originHull);
			dirHull.set(ux, uy, uz);
			invChassis.transform(dirHull).normalize();

			PreviewResult res = evaluateSingleTarget(target, originHull, dirHull, (float) Math.min(maxDistM, best.hitDistM()), shell);
			if (res.verdict() != PenVerdict.NONE && res.hitDistM() < best.hitDistM()) {
				best = res;
			}
		}
		return best;
	}

	private static PreviewResult evaluateSingleTarget(
		TargetSnapshot target,
		Vector3f originHull,
		Vector3f dirHull,
		float maxDistM,
		ShellDef shell
	) {
		VehicleSpec spec = target.spec();
		Map<String, Matrix4f> bones = target.hullBones();
		List<ArmorPlateDef> plates = spec.armorPlates();
		List<PlateRayHit> hits = new ArrayList<>(6);
		int[] eraIndexByPlate = buildEraIndices(plates);

		for (int i = 0; i < plates.size(); i++) {
			ArmorPlateDef plate = plates.get(i);
			Matrix4f bm = bones.get(plate.parentBone());
			if (bm == null) {
				continue;
			}
			ObbHit obb = traceObb(bm, plate.center(), plate.halfExtents(), plate.rotationDeg(), originHull, dirHull, -0.05f);
			if (obb == null || obb.tEnter() > maxDistM) {
				continue;
			}
			float cosRaw = Math.clamp(-(dirHull.x * obb.normalHull().x + dirHull.y * obb.normalHull().y + dirHull.z * obb.normalHull().z), 0.0f, 1.0f);
			float incDeg = (float) Math.toDegrees(Math.acos(cosRaw));
			Vector3f entryHull = new Vector3f(originHull).fma(obb.tEnter(), dirHull);
			hits.add(new PlateRayHit(i, obb.tEnter(), obb.tExit(), entryHull, obb.normalHull(), incDeg));
		}
		hits.sort(Comparator.comparingDouble(PlateRayHit::tEnter).thenComparingInt(PlateRayHit::plateIndex));

		// Check exposed CannonBarrel / Optics module ahead of armor plates (e.g. gunner sight or barrel tube).
		float firstPlateT = hits.isEmpty() ? maxDistM : hits.get(0).tEnter();
		ObbHit exposedHit = traceExposedExteriorModule(spec, bones, originHull, dirHull, firstPlateT);
		if (hits.isEmpty()) {
			if (exposedHit == null) {
				return PreviewResult.MISS;
			}
			Vector3f extEntry = new Vector3f(originHull).fma(exposedHit.tEnter(), dirHull);
			if (isOverpressureShell(shell.kind()) && shell.explosiveMassKg() >= 2.0f
				&& hasAdjacentThinOverpressurePlate(spec, bones, extEntry, exposedHit.normalHull(), shell)) {
				return new PreviewResult(PenVerdict.GREEN, exposedHit.tEnter(), 45.0f, shell.pen0degMm(), 0.0f);
			}
			PenVerdict v = shell.caliberMm() >= 20.0f ? PenVerdict.GREEN : PenVerdict.YELLOW;
			return new PreviewResult(v, exposedHit.tEnter(), 25.0f, shell.pen0degMm(), 0.0f);
		}

		PlateRayHit first = hits.get(0);
		float distM = Math.max(0.0f, first.tEnter());
		float speedScale = 1.0f;
		if (shell.kind() == ShellKind.APFSDS || shell.kind() == ShellKind.APHE || shell.kind() == ShellKind.BULLET) {
			// Analytical air-drag drop over aim distance: v(d) = v0 * exp(-dragCoeff * d).
			float velRatio = (float) Math.exp(-Math.max(0.0f, shell.dragCoeff()) * distM);
			speedScale = (float) Math.pow(Math.clamp(velRatio, 0.0f, 1.5f), 1.4);
		}
		float remainingPen0 = Math.max(0.0f, shell.pen0degMm()) * speedScale;
		float firstEffAngle = Math.clamp(first.incidenceDeg() - Math.max(0.0f, shell.normalizationDeg()), 0.0f, 89.9f);
		float initialPenMm = remainingPen0 * slopeEfficiency(shell, firstEffAngle);

		boolean prevWasStandoff = false;
		float prevExitT = -1.0f;
		float maxRicochetP = 0.0f;
		float totalEffArmor = 0.0f;

		for (int layerIdx = 0; layerIdx < hits.size(); layerIdx++) {
			PlateRayHit hit = hits.get(layerIdx);
			ArmorPlateDef plate = plates.get(hit.plateIndex());

			if (layerIdx > 0 && prevExitT >= 0.0f) {
				float gapM = Math.max(0.0f, hit.tEnter() - prevExitT);
				if (shell.kind() == ShellKind.HEAT && prevWasStandoff && gapM > 0.15f) {
					float atten = Math.max(0.55f, 1.0f - Math.min(gapM * 0.12f, 0.45f));
					remainingPen0 *= atten;
				}
			}

			float ricP = ricochetProbability(shell, hit.incidenceDeg());
			maxRicochetP = Math.max(maxRicochetP, ricP);
			if (ricP >= 0.55f) {
				float eff = effectivePlateThickness(plate, shell, eraIndexByPlate[hit.plateIndex()], target.eraDepletedMask(), hit.incidenceDeg());
				return new PreviewResult(PenVerdict.RED, distM, eff, initialPenMm, hit.incidenceDeg());
			}

			float effAngle = Math.clamp(hit.incidenceDeg() - Math.max(0.0f, shell.normalizationDeg()), 0.0f, 89.9f);
			float effArmor = effectivePlateThickness(plate, shell, eraIndexByPlate[hit.plateIndex()], target.eraDepletedMask(), hit.incidenceDeg());
			float layerPen = remainingPen0 * slopeEfficiency(shell, effAngle);
			totalEffArmor += effArmor;

			boolean isStandoff = plate.material() == ArmorMaterial.ERA || plate.material() == ArmorMaterial.SPACED;
			if (!isStandoff) {
				// Heavy HE direct thin-plate (excluding blowout-isolated bustle) or adjacent thin-roof overpressure yields GREEN.
				if (isOverpressureShell(shell.kind()) && shell.explosiveMassKg() >= 1.5f) {
					if ((effArmor <= 50.0f && !isIsolatedBustlePlate(spec, plate))
						|| hasAdjacentThinOverpressurePlate(spec, bones, hit.entryHull(), hit.normalHull(), shell)) {
						return new PreviewResult(PenVerdict.GREEN, distM, effArmor, layerPen, hit.incidenceDeg());
					}
				}
				float ratio = effArmor > 1e-3f ? (layerPen / effArmor) : 99.0f;
				PenVerdict verdict;
				if (ratio >= 1.12f && maxRicochetP < 0.15f) {
					verdict = PenVerdict.GREEN;
				} else if (ratio >= 0.88f && maxRicochetP < 0.55f) {
					verdict = PenVerdict.YELLOW;
				} else {
					verdict = PenVerdict.RED;
				}
				return new PreviewResult(verdict, distM, totalEffArmor, initialPenMm, hit.incidenceDeg());
			}

			// Standoff ERA / spaced skirt: if it already stops the round (e.g. intact ERA vs HEAT), return RED/YELLOW.
			if (layerPen < effArmor) {
				float ratio = effArmor > 1e-3f ? (layerPen / effArmor) : 0.0f;
				if (isOverpressureShell(shell.kind()) && shell.explosiveMassKg() >= 2.0f
					&& hasAdjacentThinOverpressurePlate(spec, bones, hit.entryHull(), hit.normalHull(), shell)) {
					return new PreviewResult(PenVerdict.GREEN, distM, effArmor, layerPen, hit.incidenceDeg());
				}
				// Main hull still lies behind the outer standoff plate, so failing to defeat ERA/skirt is clearly RED unless razor-close.
				PenVerdict verdict = ratio >= 0.97f ? PenVerdict.YELLOW : PenVerdict.RED;
				return new PreviewResult(verdict, distM, effArmor, layerPen, hit.incidenceDeg());
			}

			float sf = Math.max(0.1f, slopeEfficiency(shell, effAngle));
			remainingPen0 = Math.max(0.0f, remainingPen0 - effArmor / sf);
			prevExitT = hit.tExit();
			prevWasStandoff = true;
		}

		// Ray only grazed an outer standoff skirt without intersecting a main hull plate behind.
		return new PreviewResult(PenVerdict.YELLOW, distM, totalEffArmor, initialPenMm, first.incidenceDeg());
	}

	private static int[] buildEraIndices(List<ArmorPlateDef> plates) {
		int[] out = new int[plates.size()];
		int eraIdx = 0;
		for (int i = 0; i < plates.size(); i++) {
			ArmorPlateDef p = plates.get(i);
			if (p.material() == ArmorMaterial.ERA && p.eraCharges() > 0) {
				out[i] = eraIdx++;
			} else {
				out[i] = -1;
			}
		}
		return out;
	}

	private static boolean isEraDepleted(int eraIdx, int eraDepletedMask) {
		return eraIdx >= 0 && eraIdx < 32 && ((eraDepletedMask >>> eraIdx) & 1) != 0;
	}

	private static float effectivePlateThickness(
		ArmorPlateDef plate,
		ShellDef shell,
		int eraIdx,
		int eraDepletedMask,
		float incidenceDeg
	) {
		float effAngle = Math.clamp(incidenceDeg - Math.max(0.0f, shell.normalizationDeg()), 0.0f, 89.9f);
		float cosTheta = Math.max(0.05f, (float) Math.cos(Math.toRadians(effAngle)));
		boolean depleted = plate.material() == ArmorMaterial.ERA && isEraDepleted(eraIdx, eraDepletedMask);
		float mult = switch (shell.kind()) {
			case APFSDS, APHE, BULLET -> depleted ? 1.0f : Math.max(0.1f, plate.keMult());
			case HEAT, HE, ROCKET, GUIDED_ROCKET, GUIDED_ARTILLERY, SMOKE_SHELL -> depleted ? 1.0f : Math.max(0.1f, plate.ceMult());
		};
		return Math.max(0.0f, plate.thicknessMm()) * mult / cosTheta;
	}

	private static float slopeEfficiency(ShellDef shell, float effAngleDeg) {
		float s60 = shell.pen0degMm() > 0.0f
			? Math.clamp(2.0f * shell.pen60degMm() / shell.pen0degMm(), 0.4f, 1.6f)
			: 1.0f;
		float t = Math.clamp(effAngleDeg / 60.0f, 0.0f, 1.25f);
		return Math.max(0.4f, 1.0f + (s60 - 1.0f) * t);
	}

	private static float ricochetProbability(ShellDef shell, float incidenceDeg) {
		float startDeg = switch (shell.kind()) {
			case HEAT -> Math.max(shell.ricochetStartDeg(), 76.0f);
			case HE, ROCKET, GUIDED_ROCKET, GUIDED_ARTILLERY, SMOKE_SHELL -> Math.max(shell.ricochetStartDeg(), 78.0f);
			default -> shell.ricochetStartDeg();
		};
		float guarDeg = switch (shell.kind()) {
			case HEAT -> Math.max(shell.ricochetGuaranteedDeg(), 84.0f);
			case HE, ROCKET, GUIDED_ROCKET, GUIDED_ARTILLERY, SMOKE_SHELL -> Math.max(shell.ricochetGuaranteedDeg(), 85.0f);
			default -> shell.ricochetGuaranteedDeg();
		};
		if (!Float.isFinite(incidenceDeg) || incidenceDeg < startDeg) {
			return 0.0f;
		}
		if (incidenceDeg >= guarDeg) {
			return 1.0f;
		}
		float span = Math.max(1e-4f, guarDeg - startDeg);
		float u = Math.clamp((incidenceDeg - startDeg) / span, 0.0f, 1.0f);
		return switch (shell.kind()) {
			case APFSDS -> u * u;
			case HEAT, HE, ROCKET, GUIDED_ROCKET, GUIDED_ARTILLERY, SMOKE_SHELL -> (float) Math.pow(u, 1.3);
			case APHE, BULLET -> (float) Math.pow(u, 0.85);
		};
	}

	private static boolean isOverpressureShell(ShellKind kind) {
		return kind == ShellKind.HE
			|| kind == ShellKind.ROCKET
			|| kind == ShellKind.GUIDED_ROCKET
			|| kind == ShellKind.GUIDED_ARTILLERY;
	}

	private static boolean hasAdjacentThinOverpressurePlate(
		VehicleSpec spec,
		Map<String, Matrix4f> bones,
		Vector3f detHull,
		Vector3f hitNormalHull,
		ShellDef shell
	) {
		if (!isOverpressureShell(shell.kind()) || shell.explosiveMassKg() < 2.0f) {
			return false;
		}
		float reachM = Math.clamp(0.45f + shell.explosiveMassKg() * 0.10f, 0.55f, 0.85f);
		Vector3f n = new Vector3f(hitNormalHull);
		if (n.lengthSquared() > 1e-6f) {
			n.normalize();
		}
		Vector3f probe = new Vector3f(detHull).fma(0.08f, n);
		List<ArmorPlateDef> plates = spec.armorPlates();
		for (int i = 0; i < plates.size(); i++) {
			ArmorPlateDef plate = plates.get(i);
			if (plate.blastDoor() || plate.material() == ArmorMaterial.ERA || plate.material() == ArmorMaterial.SPACED) {
				continue;
			}
			float baseCe = Math.max(0.0f, plate.thicknessMm()) * Math.max(0.1f, plate.ceMult());
			if (baseCe > 48.0f) {
				continue;
			}
			if (isIsolatedBustlePlate(spec, plate)) {
				continue;
			}
			Matrix4f bm = bones.get(plate.parentBone());
			if (bm == null) {
				continue;
			}
			Vector3f closest = closestPointOnObb(bm, plate.center(), plate.halfExtents(), plate.rotationDeg(), probe);
			if (closest == null) {
				continue;
			}
			Vector3f delta = closest.sub(probe, new Vector3f());
			float dist = delta.length();
			if (!Float.isFinite(dist) || dist > reachM) {
				continue;
			}
			if (dist > 0.06f) {
				Vector3f dir = delta.div(dist, new Vector3f());
				float clear = nearestArmorHitDist(plates, bones, probe, dir, dist, i);
				if (clear + 0.06f < dist) {
					continue;
				}
			}
			return true;
		}
		return false;
	}

	private static boolean isIsolatedBustlePlate(VehicleSpec spec, ArmorPlateDef plate) {
		for (ModuleDef m : spec.modules()) {
			if (m.kind() == ModuleKind.AMMO_RACK && m.blowoutPanel()
				&& m.parentBone().equals(plate.parentBone()) && m.blastDoorId() != null) {
				return true;
			}
		}
		return false;
	}

	private static ObbHit traceExposedExteriorModule(
		VehicleSpec spec,
		Map<String, Matrix4f> bones,
		Vector3f originHull,
		Vector3f dirHull,
		float maxT
	) {
		ObbHit best = null;
		for (ModuleDef mod : spec.modules()) {
			if (mod.kind() != ModuleKind.CANNON_BARREL && mod.kind() != ModuleKind.OPTICS) {
				continue;
			}
			Matrix4f bm = bones.get(mod.parentBone());
			if (bm == null) {
				continue;
			}
			ObbHit hit = traceObb(bm, mod.center(), mod.halfExtents(), mod.rotationDeg(), originHull, dirHull, -0.02f);
			if (hit != null && hit.tEnter() < maxT && (best == null || hit.tEnter() < best.tEnter())) {
				best = hit;
			}
		}
		return best;
	}

	private static float nearestArmorHitDist(
		List<ArmorPlateDef> plates,
		Map<String, Matrix4f> bones,
		Vector3f originHull,
		Vector3f dirHull,
		float maxDist,
		int ignoreIdx
	) {
		float nearest = maxDist;
		for (int i = 0; i < plates.size(); i++) {
			if (i == ignoreIdx) {
				continue;
			}
			ArmorPlateDef p = plates.get(i);
			Matrix4f bm = bones.get(p.parentBone());
			if (bm == null) {
				continue;
			}
			ObbHit hit = traceObb(bm, p.center(), p.halfExtents(), p.rotationDeg(), originHull, dirHull, -1e-3f);
			if (hit != null && hit.tEnter() < nearest) {
				nearest = hit.tEnter();
			}
		}
		return nearest;
	}

	private static Vector3f closestPointOnObb(
		Matrix4f boneHullMat,
		float[] center,
		float[] halfExtents,
		float[] rotDeg,
		Vector3f pointHull
	) {
		Matrix4f mat = buildObbMatrix(boneHullMat, center, rotDeg);
		if (Math.abs(mat.determinant()) < 1e-12f) {
			return null;
		}
		Matrix4f inv = new Matrix4f(mat).invert();
		Vector3f loc = inv.transformPosition(new Vector3f(pointHull));
		loc.x = Math.clamp(loc.x, -halfExtents[0], halfExtents[0]);
		loc.y = Math.clamp(loc.y, -halfExtents[1], halfExtents[1]);
		loc.z = Math.clamp(loc.z, -halfExtents[2], halfExtents[2]);
		return mat.transformPosition(loc);
	}

	private static Matrix4f buildObbMatrix(Matrix4f boneHullMat, float[] center, float[] rotDeg) {
		Matrix4f mat = new Matrix4f(boneHullMat).translate(center[0], center[1], center[2]);
		if (rotDeg != null && (rotDeg[0] != 0.0f || rotDeg[1] != 0.0f || rotDeg[2] != 0.0f)) {
			mat.rotate(GeoModelLoader.bedrockRotationToQuat(rotDeg[0], rotDeg[1], rotDeg[2]));
		}
		return mat;
	}

	private static ObbHit traceObb(
		Matrix4f boneHullMat,
		float[] center,
		float[] halfExtents,
		float[] rotDeg,
		Vector3f originHull,
		Vector3f dirHull,
		float minTEnter
	) {
		if (halfExtents[0] <= 0.0f || halfExtents[1] <= 0.0f || halfExtents[2] <= 0.0f) {
			return null;
		}
		Matrix4f mat = buildObbMatrix(boneHullMat, center, rotDeg);
		if (Math.abs(mat.determinant()) < 1e-12f) {
			return null;
		}
		Matrix4f inv = new Matrix4f(mat).invert();
		Vector3f oLoc = inv.transformPosition(new Vector3f(originHull));
		Vector3f dLoc = inv.transformDirection(new Vector3f(dirHull));

		float tEnter = Float.NEGATIVE_INFINITY;
		float tExit = Float.POSITIVE_INFINITY;
		int hitAxis = -1;
		float hitSign = 1.0f;

		for (int axis = 0; axis < 3; axis++) {
			float h = halfExtents[axis];
			float o = axis == 0 ? oLoc.x : (axis == 1 ? oLoc.y : oLoc.z);
			float d = axis == 0 ? dLoc.x : (axis == 1 ? dLoc.y : dLoc.z);
			if (Math.abs(d) < 1e-8f) {
				if (o < -h || o > h) {
					return null;
				}
				continue;
			}
			float invD = 1.0f / d;
			float t1 = (-h - o) * invD;
			float t2 = (h - o) * invD;
			float tMinI;
			float tMaxI;
			float signI;
			if (t1 <= t2) {
				tMinI = t1;
				signI = -1.0f;
				tMaxI = t2;
			} else {
				tMinI = t2;
				signI = 1.0f;
				tMaxI = t1;
			}
			if (tMinI > tEnter) {
				tEnter = tMinI;
				hitAxis = axis;
				hitSign = signI;
			}
			tExit = Math.min(tExit, tMaxI);
			if (tEnter > tExit) {
				return null;
			}
		}

		if (tExit <= 1e-5f || tEnter < minTEnter || hitAxis < 0) {
			return null;
		}

		Vector3f nLocal = new Vector3f(
			hitAxis == 0 ? hitSign : 0.0f,
			hitAxis == 1 ? hitSign : 0.0f,
			hitAxis == 2 ? hitSign : 0.0f
		);
		Vector3f nHull = mat.transformDirection(nLocal);
		if (nHull.lengthSquared() < 1e-6f) {
			return null;
		}
		nHull.normalize();
		float te = Math.max(0.0f, tEnter);
		return new ObbHit(te, Math.max(te, tExit), nHull);
	}
}
