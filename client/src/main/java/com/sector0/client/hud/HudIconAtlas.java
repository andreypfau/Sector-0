package com.sector0.client.hud;

import com.mojang.blaze3d.platform.NativeImage;
import com.mojang.blaze3d.platform.NativeImage.Format;
import com.mojang.blaze3d.systems.RenderSystem;
import com.mojang.renderpearl.api.textures.FilterMode;
import com.mojang.renderpearl.api.textures.GpuSampler;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.model.VehicleSpec.ModuleKind;
import com.sector0.client.model.VehicleSpec.ShellKind;
import java.util.Objects;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.texture.TextureManager;
import net.minecraft.client.renderer.texture.TextureResources;
import net.minecraft.resources.Identifier;

/**
 * Generates crisp nearest-neighbor pixel-art War Thunder HUD icons packed into two compact atlases:
 * <ul>
 *   <li>{@code hud/action_icons} (192x24 = 8 tiles of 24x24): APFSDS, HEAT, HE, APHE, BULLET, SMOKE, FPE, CREW_HELMET.</li>
 *   <li>{@code hud/xray_icons} (96x12 = 8 tiles of 12x12): ENGINE, BREECH, TRANSMISSION, AMMO, FUEL, TRACK, TURRET_RING, CREW.</li>
 * </ul>
 */
public final class HudIconAtlas {
	public static final int ACTION_TILE_PX = 24;
	public static final int ACTION_TILE_COUNT = 8;
	public static final int ACTION_ATLAS_W = ACTION_TILE_PX * ACTION_TILE_COUNT;
	public static final int ACTION_ATLAS_H = ACTION_TILE_PX;

	public static final int MINI_TILE_PX = 12;
	public static final int MINI_TILE_COUNT = 8;
	public static final int MINI_ATLAS_W = MINI_TILE_PX * MINI_TILE_COUNT;
	public static final int MINI_ATLAS_H = MINI_TILE_PX;

	public enum ActionIcon {
		APFSDS(0),
		HEAT(1),
		HE(2),
		APHE(3),
		BULLET(4),
		SMOKE(5),
		FPE(6),
		CREW_HELMET(7);

		private final int index;

		ActionIcon(int index) {
			this.index = index;
		}

		public int index() {
			return index;
		}

		public int uPx() {
			return index * ACTION_TILE_PX;
		}

		public static ActionIcon forShellKind(ShellKind kind) {
			if (kind == null) {
				return APFSDS;
			}
			return switch (kind) {
				case APFSDS -> APFSDS;
				case HEAT -> HEAT;
				case HE, ROCKET, GUIDED_ROCKET, GUIDED_ARTILLERY -> HE;
				case APHE -> APHE;
				case BULLET -> BULLET;
				case SMOKE_SHELL -> SMOKE;
			};
		}
	}

	public enum MiniIcon {
		ENGINE(0),
		BREECH(1),
		TRANSMISSION(2),
		AMMO(3),
		FUEL(4),
		TRACK(5),
		TURRET_RING(6),
		CREW(7);

		private final int index;

		MiniIcon(int index) {
			this.index = index;
		}

		public int index() {
			return index;
		}

		public int uPx() {
			return index * MINI_TILE_PX;
		}

		public static MiniIcon forModule(String moduleId, ModuleKind kind) {
			if (moduleId != null && moduleId.toLowerCase(java.util.Locale.ROOT).contains("track")) {
				return TRACK;
			}
			if (kind == null) {
				return ENGINE;
			}
			return switch (kind) {
				case ENGINE -> ENGINE;
				case BREECH, CANNON_BARREL -> BREECH;
				case TRANSMISSION, STABILIZER_JACK -> TRANSMISSION;
				case AMMO_RACK, ROCKET_POD -> AMMO;
				case FUEL_TANK -> FUEL;
				case WHEEL_TIRE -> TRACK;
				case TURRET_RING, TURRET_DRIVE, OPTICS, FIRE_CONTROL_COMPUTER -> TURRET_RING;
				case DRIVER, GUNNER, COMMANDER, LOADER -> CREW;
			};
		}
	}

	private static final Identifier ACTION_ATLAS_ID = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID, "hud/action_icons"
	);
	private static final Identifier MINI_ATLAS_ID = Identifier.fromNamespaceAndPath(
		Sector0ClientMod.MOD_ID, "hud/xray_icons"
	);

	private static volatile boolean uploaded;

	private HudIconAtlas() {
	}

	public static Identifier actionAtlasId() {
		return ACTION_ATLAS_ID;
	}

	public static Identifier miniAtlasId() {
		return MINI_ATLAS_ID;
	}

	public static void ensureUploaded() {
		if (uploaded) {
			return;
		}
		TextureManager manager = Minecraft.getInstance().getTextureManager();
		GpuSampler nearest = RenderSystem.getSamplerCache().getClampToEdge(FilterMode.NEAREST);

		int[] actionPixels = generateActionAtlasPixels();
		try (NativeImage img = new NativeImage(Format.RGBA, ACTION_ATLAS_W, ACTION_ATLAS_H, true)) {
			copyPixels(img, actionPixels, ACTION_ATLAS_W, ACTION_ATLAS_H);
			manager.register(
				ACTION_ATLAS_ID,
				TextureResources.from2dImage(ACTION_ATLAS_ID::toString, img, nearest)
			);
		}

		int[] miniPixels = generateMiniAtlasPixels();
		try (NativeImage img = new NativeImage(Format.RGBA, MINI_ATLAS_W, MINI_ATLAS_H, true)) {
			copyPixels(img, miniPixels, MINI_ATLAS_W, MINI_ATLAS_H);
			manager.register(
				MINI_ATLAS_ID,
				TextureResources.from2dImage(MINI_ATLAS_ID::toString, img, nearest)
			);
		}

		uploaded = true;
	}

	static int[] generateActionAtlasPixels() {
		int[] buf = new int[ACTION_ATLAS_W * ACTION_ATLAS_H];
		paintApfsds(buf, ActionIcon.APFSDS.uPx());
		paintHeat(buf, ActionIcon.HEAT.uPx());
		paintHe(buf, ActionIcon.HE.uPx());
		paintAphe(buf, ActionIcon.APHE.uPx());
		paintBullet(buf, ActionIcon.BULLET.uPx());
		paintSmoke(buf, ActionIcon.SMOKE.uPx());
		paintFpe(buf, ActionIcon.FPE.uPx());
		paintCrewHelmet(buf, ActionIcon.CREW_HELMET.uPx());
		return buf;
	}

	static int[] generateMiniAtlasPixels() {
		int[] buf = new int[MINI_ATLAS_W * MINI_ATLAS_H];
		paintMiniEngine(buf, MiniIcon.ENGINE.uPx());
		paintMiniBreech(buf, MiniIcon.BREECH.uPx());
		paintMiniTransmission(buf, MiniIcon.TRANSMISSION.uPx());
		paintMiniAmmo(buf, MiniIcon.AMMO.uPx());
		paintMiniFuel(buf, MiniIcon.FUEL.uPx());
		paintMiniTrack(buf, MiniIcon.TRACK.uPx());
		paintMiniTurretRing(buf, MiniIcon.TURRET_RING.uPx());
		paintMiniCrew(buf, MiniIcon.CREW.uPx());
		return buf;
	}

	// ---- 24x24 War Thunder Action Bar Icons ----

	private static void paintApfsds(int[] buf, int ox) {
		int dark = 0xFF1A2026;
		int rod = 0xFFDCE6EE;
		int rodHi = 0xFFF7FBFF;
		int rodDark = 0xFF8C9BA8;
		int sabot = 0xFFAAB8C4;
		int sabotEdge = 0xFF60707E;
		int fin = 0xFFC4D2DE;
		int tracer = 0xFFFF5A32;

		// Central long tungsten dart rod (x = 11..12, y = 2..20)
		rect(buf, ACTION_ATLAS_W, ox, 10, 4, 13, 21, dark);
		px(buf, ACTION_ATLAS_W, ox, 11, 2, rodHi);
		px(buf, ACTION_ATLAS_W, ox, 12, 2, rodHi);
		rect(buf, ACTION_ATLAS_W, ox, 11, 3, 12, 20, rod);
		rect(buf, ACTION_ATLAS_W, ox, 11, 3, 11, 18, rodHi);
		rect(buf, ACTION_ATLAS_W, ox, 12, 5, 12, 19, rodDark);

		// Separating left & right discarding sabot petals (classic WT APFSDS silhouette!)
		rect(buf, ACTION_ATLAS_W, ox, 4, 8, 8, 16, dark);
		rect(buf, ACTION_ATLAS_W, ox, 5, 9, 7, 15, sabot);
		rect(buf, ACTION_ATLAS_W, ox, 5, 9, 5, 15, rodHi);
		rect(buf, ACTION_ATLAS_W, ox, 7, 10, 7, 14, sabotEdge);
		// Separation chevrons
		px(buf, ACTION_ATLAS_W, ox, 8, 8, sabot);
		px(buf, ACTION_ATLAS_W, ox, 8, 15, sabot);

		rect(buf, ACTION_ATLAS_W, ox, 15, 8, 19, 16, dark);
		rect(buf, ACTION_ATLAS_W, ox, 16, 9, 18, 15, sabot);
		rect(buf, ACTION_ATLAS_W, ox, 18, 9, 18, 15, sabotEdge);
		px(buf, ACTION_ATLAS_W, ox, 15, 8, sabot);
		px(buf, ACTION_ATLAS_W, ox, 15, 15, sabot);

		// Stabilizing tail fins
		rect(buf, ACTION_ATLAS_W, ox, 7, 17, 16, 21, dark);
		rect(buf, ACTION_ATLAS_W, ox, 8, 18, 10, 20, fin);
		rect(buf, ACTION_ATLAS_W, ox, 13, 18, 15, 20, fin);
		rect(buf, ACTION_ATLAS_W, ox, 11, 17, 12, 20, rod);
		// Glowing red tracer base
		rect(buf, ACTION_ATLAS_W, ox, 11, 21, 12, 22, tracer);
	}

	private static void paintHeat(int[] buf, int ox) {
		int dark = 0xFF1A1412;
		int probe = 0xFFE4ECF2;
		int copper = 0xFFFF9832;
		int blast = 0xFFFF5024;
		int body = 0xFF5A6858;
		int bodyHi = 0xFF7B8C78;
		int band = 0xFFF4D042;
		int fin = 0xFFB8C4CE;

		// Standoff probe tip (y = 2..5)
		rect(buf, ACTION_ATLAS_W, ox, 11, 2, 12, 5, probe);
		// Ogive warhead + internal orange shaped-charge jet burst silhouette
		rect(buf, ACTION_ATLAS_W, ox, 8, 5, 15, 16, dark);
		rect(buf, ACTION_ATLAS_W, ox, 10, 5, 13, 7, copper);
		rect(buf, ACTION_ATLAS_W, ox, 9, 7, 14, 10, body);
		rect(buf, ACTION_ATLAS_W, ox, 9, 7, 10, 14, bodyHi);
		// Bright copper-orange shaped-charge cone highlight across chest
		rect(buf, ACTION_ATLAS_W, ox, 10, 8, 13, 9, blast);
		rect(buf, ACTION_ATLAS_W, ox, 11, 6, 12, 10, copper);
		// Yellow explosive ring
		rect(buf, ACTION_ATLAS_W, ox, 9, 11, 14, 12, band);
		rect(buf, ACTION_ATLAS_W, ox, 9, 13, 14, 15, body);
		// Side shaped-charge blast sparks (distinct from APFSDS & HE at a glance!)
		rect(buf, ACTION_ATLAS_W, ox, 4, 9, 7, 10, copper);
		rect(buf, ACTION_ATLAS_W, ox, 16, 9, 19, 10, copper);
		px(buf, ACTION_ATLAS_W, ox, 5, 7, blast);
		px(buf, ACTION_ATLAS_W, ox, 18, 7, blast);
		px(buf, ACTION_ATLAS_W, ox, 5, 12, blast);
		px(buf, ACTION_ATLAS_W, ox, 18, 12, blast);
		// Boom & tail fins
		rect(buf, ACTION_ATLAS_W, ox, 10, 16, 13, 21, dark);
		rect(buf, ACTION_ATLAS_W, ox, 11, 16, 12, 20, fin);
		rect(buf, ACTION_ATLAS_W, ox, 7, 18, 16, 21, fin);
		rect(buf, ACTION_ATLAS_W, ox, 10, 18, 13, 20, body);
	}

	private static void paintHe(int[] buf, int ox) {
		int dark = 0xFF1A1610;
		int fuse = 0xFFECE6D8;
		int burstHot = 0xFFFFE448;
		int burstOrg = 0xFFFF7A20;
		int olive = 0xFF6B7C4E;
		int oliveHi = 0xFF8EA468;
		int band = 0xFFF8D848;
		int base = 0xFFD4AC54;

		// Starburst explosion crown behind warhead tip
		px(buf, ACTION_ATLAS_W, ox, 6, 4, burstOrg);
		px(buf, ACTION_ATLAS_W, ox, 17, 4, burstOrg);
		px(buf, ACTION_ATLAS_W, ox, 4, 8, burstHot);
		px(buf, ACTION_ATLAS_W, ox, 19, 8, burstHot);
		px(buf, ACTION_ATLAS_W, ox, 5, 12, burstOrg);
		px(buf, ACTION_ATLAS_W, ox, 18, 12, burstOrg);
		rect(buf, ACTION_ATLAS_W, ox, 6, 5, 8, 7, burstHot);
		rect(buf, ACTION_ATLAS_W, ox, 15, 5, 17, 7, burstHot);

		// Thick HE artillery shell body
		rect(buf, ACTION_ATLAS_W, ox, 8, 4, 15, 21, dark);
		rect(buf, ACTION_ATLAS_W, ox, 11, 3, 12, 5, fuse);
		rect(buf, ACTION_ATLAS_W, ox, 10, 5, 13, 7, burstOrg);
		rect(buf, ACTION_ATLAS_W, ox, 9, 7, 14, 17, olive);
		rect(buf, ACTION_ATLAS_W, ox, 9, 7, 10, 17, oliveHi);
		// Classic yellow HE paint band + red-orange blast core
		rect(buf, ACTION_ATLAS_W, ox, 9, 9, 14, 11, band);
		rect(buf, ACTION_ATLAS_W, ox, 10, 12, 13, 15, burstOrg);
		rect(buf, ACTION_ATLAS_W, ox, 11, 13, 12, 14, burstHot);
		// Brass driving band / base
		rect(buf, ACTION_ATLAS_W, ox, 9, 18, 14, 20, base);
	}

	private static void paintAphe(int[] buf, int ox) {
		int dark = 0xFF14181E;
		int steel = 0xFF8E9EAB;
		int steelHi = 0xFFC8D6E2;
		int core = 0xFFFF6828;
		int coreHot = 0xFFFFD848;
		int band = 0xFFD4A848;

		rect(buf, ACTION_ATLAS_W, ox, 8, 4, 15, 21, dark);
		rect(buf, ACTION_ATLAS_W, ox, 11, 3, 12, 5, steelHi);
		rect(buf, ACTION_ATLAS_W, ox, 10, 5, 13, 7, steel);
		rect(buf, ACTION_ATLAS_W, ox, 9, 7, 14, 18, steel);
		rect(buf, ACTION_ATLAS_W, ox, 9, 7, 10, 18, steelHi);
		rect(buf, ACTION_ATLAS_W, ox, 10, 11, 13, 15, core);
		rect(buf, ACTION_ATLAS_W, ox, 11, 12, 12, 14, coreHot);
		rect(buf, ACTION_ATLAS_W, ox, 9, 18, 14, 20, band);
	}

	private static void paintBullet(int[] buf, int ox) {
		int dark = 0xFF1A1610;
		int copper = 0xFFD47C44;
		int brass = 0xFFE2BE56;
		int brassHi = 0xFFFCE28A;
		int link = 0xFF566068;

		// Three side-by-side belted 12.7mm cartridges
		for (int c = 0; c < 3; c++) {
			int bx = 4 + c * 6;
			rect(buf, ACTION_ATLAS_W, ox, bx, 5, bx + 4, 20, dark);
			rect(buf, ACTION_ATLAS_W, ox, bx + 1, 4, bx + 2, 8, copper);
			rect(buf, ACTION_ATLAS_W, ox, bx + 1, 9, bx + 3, 19, brass);
			rect(buf, ACTION_ATLAS_W, ox, bx + 1, 9, bx + 1, 18, brassHi);
		}
		// Steel ammo belt link band
		rect(buf, ACTION_ATLAS_W, ox, 3, 13, 20, 15, link);
	}

	private static void paintSmoke(int[] buf, int ox) {
		int dark = 0xFF1A2024;
		int cloudBright = 0xFFE8EEF2;
		int cloudMid = 0xFFB8C4CE;
		int cloudShade = 0xFF8292A0;
		int can = 0xFF586854;
		int canHi = 0xFF7B9076;
		int cap = 0xFFD8D0A8;

		// Billowing white-gray smoke cloud rising top-right
		rect(buf, ACTION_ATLAS_W, ox, 8, 3, 17, 11, cloudMid);
		rect(buf, ACTION_ATLAS_W, ox, 10, 2, 16, 9, cloudBright);
		rect(buf, ACTION_ATLAS_W, ox, 14, 5, 20, 12, cloudMid);
		rect(buf, ACTION_ATLAS_W, ox, 15, 6, 19, 10, cloudBright);
		rect(buf, ACTION_ATLAS_W, ox, 6, 6, 11, 12, cloudShade);
		rect(buf, ACTION_ATLAS_W, ox, 7, 7, 11, 10, cloudBright);

		// Military smoke grenade canister bottom-left
		rect(buf, ACTION_ATLAS_W, ox, 5, 11, 13, 21, dark);
		rect(buf, ACTION_ATLAS_W, ox, 7, 11, 11, 12, cap);
		rect(buf, ACTION_ATLAS_W, ox, 6, 13, 12, 20, can);
		rect(buf, ACTION_ATLAS_W, ox, 6, 13, 8, 20, canHi);
		rect(buf, ACTION_ATLAS_W, ox, 6, 16, 12, 17, cap);
	}

	private static void paintFpe(int[] buf, int ox) {
		int dark = 0xFF1C1010;
		int red = 0xFFD8302A;
		int redHi = 0xFFFF5A4E;
		int redShade = 0xFF981A16;
		int metal = 0xFFD0DCE4;
		int hose = 0xFF283038;
		int foam = 0xFFF2FAFF;

		// Fire extinguisher cylinder
		rect(buf, ACTION_ATLAS_W, ox, 6, 7, 15, 21, dark);
		rect(buf, ACTION_ATLAS_W, ox, 7, 8, 14, 20, red);
		rect(buf, ACTION_ATLAS_W, ox, 7, 8, 9, 19, redHi);
		rect(buf, ACTION_ATLAS_W, ox, 13, 9, 14, 20, redShade);
		// White FPE label stripe
		rect(buf, ACTION_ATLAS_W, ox, 8, 12, 13, 16, foam);
		rect(buf, ACTION_ATLAS_W, ox, 9, 13, 12, 15, red);
		// Valve & lever at top
		rect(buf, ACTION_ATLAS_W, ox, 9, 4, 12, 7, metal);
		rect(buf, ACTION_ATLAS_W, ox, 6, 3, 14, 4, metal);
		// Hose & spray horn on right
		rect(buf, ACTION_ATLAS_W, ox, 13, 5, 17, 6, hose);
		rect(buf, ACTION_ATLAS_W, ox, 16, 6, 17, 12, hose);
		rect(buf, ACTION_ATLAS_W, ox, 16, 11, 20, 14, metal);
		px(buf, ACTION_ATLAS_W, ox, 21, 11, foam);
		px(buf, ACTION_ATLAS_W, ox, 21, 13, foam);
	}

	private static void paintCrewHelmet(int[] buf, int ox) {
		// Cubic Minecraft tanker silhouette icon (head with padded tanker helmet + blocky shoulders)
		int outline = 0xFF14181E;
		int helmet = 0xFFD8E4EC;
		int shade = 0xFF96A6B2;
		int visor = 0xFF24303C;

		// Blocky head + ribbed tanker helmet (x = 7..16, y = 3..13)
		rect(buf, ACTION_ATLAS_W, ox, 6, 2, 17, 14, outline);
		rect(buf, ACTION_ATLAS_W, ox, 7, 3, 16, 12, helmet);
		rect(buf, ACTION_ATLAS_W, ox, 13, 4, 16, 12, shade);
		// Earphone cups
		rect(buf, ACTION_ATLAS_W, ox, 5, 6, 6, 10, shade);
		rect(buf, ACTION_ATLAS_W, ox, 17, 6, 18, 10, shade);
		// Goggles/face band
		rect(buf, ACTION_ATLAS_W, ox, 8, 7, 15, 9, visor);
		px(buf, ACTION_ATLAS_W, ox, 9, 8, 0xFF7CA4C0);
		px(buf, ACTION_ATLAS_W, ox, 13, 8, 0xFF7CA4C0);
		// Blocky Minecraft shoulders/torso (x = 4..19, y = 15..21)
		rect(buf, ACTION_ATLAS_W, ox, 3, 14, 20, 22, outline);
		rect(buf, ACTION_ATLAS_W, ox, 4, 15, 19, 21, helmet);
		rect(buf, ACTION_ATLAS_W, ox, 14, 15, 19, 21, shade);
	}

	// ---- 12x12 White-Tinted War Thunder X-Ray Damage Icons (tinted dynamically at blit time!) ----

	private static void paintMiniEngine(int[] buf, int ox) {
		int w = 0xFFFFFFFF;
		int s = 0xFFB8C2CA;
		rect(buf, MINI_ATLAS_W, ox, 3, 2, 8, 3, s);
		rect(buf, MINI_ATLAS_W, ox, 2, 4, 9, 9, w);
		rect(buf, MINI_ATLAS_W, ox, 1, 5, 1, 8, s);
		rect(buf, MINI_ATLAS_W, ox, 10, 5, 10, 8, s);
		rect(buf, MINI_ATLAS_W, ox, 4, 6, 7, 7, 0xFF282E34);
		rect(buf, MINI_ATLAS_W, ox, 3, 10, 8, 10, s);
	}

	private static void paintMiniBreech(int[] buf, int ox) {
		int w = 0xFFFFFFFF;
		int s = 0xFFB8C2CA;
		rect(buf, MINI_ATLAS_W, ox, 1, 3, 6, 8, w);
		rect(buf, MINI_ATLAS_W, ox, 2, 4, 5, 7, s);
		rect(buf, MINI_ATLAS_W, ox, 7, 4, 11, 7, w);
		rect(buf, MINI_ATLAS_W, ox, 3, 5, 4, 6, 0xFF282E34);
	}

	private static void paintMiniTransmission(int[] buf, int ox) {
		int w = 0xFFFFFFFF;
		int s = 0xFFB8C2CA;
		rect(buf, MINI_ATLAS_W, ox, 2, 2, 3, 9, w);
		rect(buf, MINI_ATLAS_W, ox, 8, 2, 9, 9, w);
		rect(buf, MINI_ATLAS_W, ox, 4, 5, 7, 6, s);
		rect(buf, MINI_ATLAS_W, ox, 5, 3, 6, 8, w);
	}

	private static void paintMiniAmmo(int[] buf, int ox) {
		int w = 0xFFFFFFFF;
		int s = 0xFFC0CAD2;
		for (int i = 0; i < 3; i++) {
			int x = 2 + i * 3;
			px(buf, MINI_ATLAS_W, ox, x, 2, s);
			rect(buf, MINI_ATLAS_W, ox, x, 3, x + 1, 9, w);
		}
		rect(buf, MINI_ATLAS_W, ox, 1, 10, 10, 10, s);
	}

	private static void paintMiniFuel(int[] buf, int ox) {
		int w = 0xFFFFFFFF;
		int s = 0xFFC0CAD2;
		// Liquid drop / jerrycan silhouette
		rect(buf, MINI_ATLAS_W, ox, 3, 2, 6, 3, s);
		rect(buf, MINI_ATLAS_W, ox, 2, 3, 9, 10, w);
		rect(buf, MINI_ATLAS_W, ox, 4, 5, 7, 8, 0xFF282E34);
		px(buf, MINI_ATLAS_W, ox, 5, 6, w);
		px(buf, MINI_ATLAS_W, ox, 6, 7, w);
	}

	private static void paintMiniTrack(int[] buf, int ox) {
		int w = 0xFFFFFFFF;
		int s = 0xFFB8C2CA;
		rect(buf, MINI_ATLAS_W, ox, 2, 3, 9, 8, w);
		rect(buf, MINI_ATLAS_W, ox, 1, 4, 10, 7, w);
		rect(buf, MINI_ATLAS_W, ox, 3, 5, 8, 6, 0xFF282E34);
		px(buf, MINI_ATLAS_W, ox, 3, 5, s);
		px(buf, MINI_ATLAS_W, ox, 6, 5, s);
		px(buf, MINI_ATLAS_W, ox, 8, 5, s);
	}

	private static void paintMiniTurretRing(int[] buf, int ox) {
		int w = 0xFFFFFFFF;
		int s = 0xFFB8C2CA;
		rect(buf, MINI_ATLAS_W, ox, 3, 2, 8, 9, w);
		rect(buf, MINI_ATLAS_W, ox, 2, 3, 9, 8, w);
		rect(buf, MINI_ATLAS_W, ox, 4, 4, 7, 7, 0xFF282E34);
		px(buf, MINI_ATLAS_W, ox, 5, 1, s);
		px(buf, MINI_ATLAS_W, ox, 6, 10, s);
		px(buf, MINI_ATLAS_W, ox, 1, 5, s);
		px(buf, MINI_ATLAS_W, ox, 10, 6, s);
	}

	private static void paintMiniCrew(int[] buf, int ox) {
		// Mini cubic Minecraft crewman bust
		int w = 0xFFFFFFFF;
		int s = 0xFFC0CAD2;
		rect(buf, MINI_ATLAS_W, ox, 4, 1, 7, 5, w);
		rect(buf, MINI_ATLAS_W, ox, 3, 3, 8, 4, s);
		rect(buf, MINI_ATLAS_W, ox, 2, 7, 9, 10, w);
		rect(buf, MINI_ATLAS_W, ox, 5, 3, 6, 3, 0xFF282E34);
	}

	private static void copyPixels(NativeImage img, int[] pixels, int w, int h) {
		Objects.requireNonNull(img, "img");
		for (int y = 0; y < h; y++) {
			int row = y * w;
			for (int x = 0; x < w; x++) {
				img.setPixel(x, y, pixels[row + x]);
			}
		}
	}

	private static void rect(int[] buf, int stride, int ox, int x0, int y0, int x1, int y1, int argb) {
		for (int y = y0; y <= y1; y++) {
			int row = y * stride;
			for (int x = x0; x <= x1; x++) {
				buf[row + ox + x] = argb;
			}
		}
	}

	private static void px(int[] buf, int stride, int ox, int x, int y, int argb) {
		buf[y * stride + ox + x] = argb;
	}
}
