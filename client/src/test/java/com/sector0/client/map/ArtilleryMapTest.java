package com.sector0.client.map;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.input.OpticsState;
import com.sector0.client.input.OpticsState.FirstPersonOpticRole;
import com.sector0.client.map.ArtilleryMapScreen.BallisticArc3D;
import com.sector0.client.map.ArtilleryMapScreen.MapController;
import com.sector0.client.map.ArtilleryMapScreen.MapViewport;
import com.sector0.client.map.ArtilleryStrategicCamera.CameraPose;
import com.sector0.client.map.ArtilleryStrategicCamera.ViewMode;
import com.sector0.client.map.SatelliteTileCache.CellSample;
import com.sector0.client.map.SatelliteTileCache.DecodedTile;
import com.sector0.client.map.SatelliteTileCache.TileColumnData;
import com.sector0.client.map.SatelliteTileCache.TileKey;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ShellDef;
import com.sector0.client.protocol.Sector0Codec;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Limits;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.IndirectAimRequest;
import com.sector0.client.protocol.Sector0Messages.IndirectFireOrder;
import com.sector0.client.protocol.Sector0Messages.IndirectSolution;
import com.sector0.client.protocol.Sector0Messages.MapBlip;
import com.sector0.client.protocol.Sector0Messages.MapTileChunk;
import com.sector0.client.protocol.Sector0Messages.MapTileRequestEntry;
import com.sector0.client.protocol.Sector0Messages.StrategicViewCenter;
import com.sector0.client.protocol.Sector0Messages.TacticalMapSnapshot;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.state.ClientWorldState;
import java.io.ByteArrayOutputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.Optional;
import java.util.zip.Deflater;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.junit.jupiter.api.Test;

class ArtilleryMapTest {

	private static byte[] compressZlib(byte[] raw) {
		Deflater deflater = new Deflater(Deflater.DEFAULT_COMPRESSION);
		try {
			deflater.setInput(raw);
			deflater.finish();
			ByteArrayOutputStream out = new ByteArrayOutputStream(Math.min(raw.length, 16_384));
			byte[] buf = new byte[1024];
			while (!deflater.finished()) {
				int n = deflater.deflate(buf);
				if (n == 0) {
					break;
				}
				out.write(buf, 0, n);
			}
			return out.toByteArray();
		} finally {
			deflater.end();
		}
	}

	private static byte[] encodeCells(
		int sideCells,
		short[] topY,
		int[] topRgb24,
		int[] sideRgb24,
		byte[] flags
	) {
		int count = sideCells * sideCells;
		byte[] raw = new byte[count * SatelliteTileCache.BYTES_PER_CELL];
		for (int i = 0; i < count; i++) {
			int off = i * SatelliteTileCache.BYTES_PER_CELL;
			short y = topY[i];
			raw[off] = (byte) ((y >>> 8) & 0xFF);
			raw[off + 1] = (byte) (y & 0xFF);
			int top = topRgb24[i];
			raw[off + 2] = (byte) ((top >>> 16) & 0xFF);
			raw[off + 3] = (byte) ((top >>> 8) & 0xFF);
			raw[off + 4] = (byte) (top & 0xFF);
			int side = sideRgb24[i];
			raw[off + 5] = (byte) ((side >>> 16) & 0xFF);
			raw[off + 6] = (byte) ((side >>> 8) & 0xFF);
			raw[off + 7] = (byte) (side & 0xFF);
			raw[off + 8] = flags[i];
		}
		return raw;
	}

	private static MapTileChunk buildFlatChunk(
		int tileX,
		int tileZ,
		int revision,
		int stepBlocks,
		int sideCells,
		short heightY,
		int topRgb,
		int sideRgb
	) {
		int count = sideCells * sideCells;
		short[] ys = new short[count];
		int[] tops = new int[count];
		int[] sides = new int[count];
		byte[] flags = new byte[count];
		for (int i = 0; i < count; i++) {
			ys[i] = heightY;
			tops[i] = topRgb;
			sides[i] = sideRgb;
		}
		return new MapTileChunk(tileX, tileZ, revision, stepBlocks, sideCells, compressZlib(encodeCells(sideCells, ys, tops, sides, flags)));
	}

	@Test
	void inflatePayloadRoundtripsValidTilesAndRejectsZipBombsAndCorruption() {
		int side = 64;
		int count = side * side;
		short[] ys = new short[count];
		int[] tops = new int[count];
		int[] sides = new int[count];
		byte[] flags = new byte[count];
		for (int i = 0; i < count; i++) {
			ys[i] = (short) (-60 + (i % 17));
			tops[i] = 0x447733;
			sides[i] = 0x885533;
			flags[i] = (byte) (i & 0x0F);
		}
		byte[] raw = encodeCells(side, ys, tops, sides, flags);
		byte[] compressed = compressZlib(raw);

		byte[] inflated = SatelliteTileCache.inflatePayload(compressed, side);
		assertArrayEquals(raw, inflated);

		// Zip bomb: uncompressed size exceeds sideCells * sideCells * 9 even though compressed payload is tiny.
		byte[] bombRaw = new byte[SatelliteTileCache.MAX_UNCOMPRESSED_BYTES + 2048];
		byte[] bombCompressed = compressZlib(bombRaw);
		assertTrue(bombCompressed.length < 1024, "test zip bomb should compress small");
		assertThrows(IllegalArgumentException.class, () -> SatelliteTileCache.inflatePayload(bombCompressed, side));

		// Truncated uncompressed payload (too few bytes for 64x64).
		byte[] shortCompressed = compressZlib(new byte[100]);
		assertThrows(IllegalArgumentException.class, () -> SatelliteTileCache.inflatePayload(shortCompressed, side));

		// Corrupted non-zlib bytes.
		assertThrows(
			IllegalArgumentException.class,
			() -> SatelliteTileCache.inflatePayload(new byte[] {0x12, 0x34, 0x56, 0x78, (byte) 0xFF}, side)
		);

		// Invalid sideCells bounds.
		assertThrows(IllegalArgumentException.class, () -> SatelliteTileCache.inflatePayload(compressed, 0));
		assertThrows(IllegalArgumentException.class, () -> SatelliteTileCache.inflatePayload(compressed, 65));
	}

	@Test
	void bakeObliqueTilePixelsRendersBuildingFacadeCastShadowAndCraterContrast() {
		int side = 64;
		int count = side * side;
		short[] flatY = new short[count];
		int[] flatTop = new int[count];
		int[] flatSide = new int[count];
		byte[] flatFlags = new byte[count];
		for (int i = 0; i < count; i++) {
			flatY[i] = -60;
			flatTop[i] = 0x4E8A3E; // green grass
			flatSide[i] = 0xC44A2E; // warm brick facade
		}
		DecodedTile flatTile = new DecodedTile(0, 0, 1, 1, side, flatY, flatTop, flatSide, flatFlags);
		int[] flatPixels = SatelliteTileCache.bakeObliqueTilePixels(flatTile);
		assertEquals(count, flatPixels.length);
		assertEquals(0xFF, (flatPixels[0] >>> 24) & 0xFF);

		// Add a 16-block-tall brick building at ix in [20..30], iz in [20..30] and a crater at (10, 10).
		short[] bldgY = flatY.clone();
		int[] bldgTop = flatTop.clone();
		int[] bldgSide = flatSide.clone();
		byte[] bldgFlags = flatFlags.clone();
		for (int iz = 20; iz <= 30; iz++) {
			for (int ix = 20; ix <= 30; ix++) {
				int idx = iz * side + ix;
				bldgY[idx] = -44; // +16 blocks above ground
				bldgTop[idx] = 0x7A8088; // grey concrete roof
				bldgSide[idx] = 0xC44A2E; // red brick vertical wall
			}
		}
		bldgFlags[10 * side + 10] = (byte) SatelliteTileCache.SURFACE_FLAG_CRATER_SCORCH;

		DecodedTile bldgTile = new DecodedTile(0, 0, 2, 1, side, bldgY, bldgTop, bldgSide, bldgFlags);
		int[] bldgPixels = SatelliteTileCache.bakeObliqueTilePixels(bldgTile);

		// South facade along iz = 28..30, ix = 25 should show brick red (R > G) vs flat grass (G > R).
		int facadePixel = bldgPixels[30 * side + 25];
		int fR = (facadePixel >>> 16) & 0xFF;
		int fG = (facadePixel >>> 8) & 0xFF;
		assertTrue(fR > fG + 20, "expected reddish brick south facade pixel, got ARGB=0x" + Integer.toHexString(facadePixel));

		int flatAtFacade = flatPixels[30 * side + 25];
		int gR = (flatAtFacade >>> 16) & 0xFF;
		int gG = (flatAtFacade >>> 8) & 0xFF;
		assertTrue(gG > gR, "expected greenish flat grass pixel, got ARGB=0x" + Integer.toHexString(flatAtFacade));

		// SE of the tall building (sun is NW (-0.58, 0.74, -0.34)) must receive a cast shadow darker than flat ground.
		int shadowIdx = 32 * side + 33;
		int shadowLum = luminance(bldgPixels[shadowIdx]);
		int litLum = luminance(flatPixels[shadowIdx]);
		assertTrue(
			shadowLum < litLum - 12,
			"expected cast shadow SE of building: shadowLum=" + shadowLum + ", litLum=" + litLum
		);

		// Crater scorch flag darkens cell relative to clean flat ground.
		int craterLum = luminance(bldgPixels[10 * side + 10]);
		int cleanLum = luminance(flatPixels[10 * side + 10]);
		assertTrue(
			craterLum < cleanLum - 15,
			"expected crater scorch darkening: craterLum=" + craterLum + ", cleanLum=" + cleanLum
		);
	}

	@Test
	void sampleElevationSliceAndPickWorldPositionHandleLoadedRidgeAndUnloadedFallback() {
		int side = 64;
		int count = side * side;
		short[] ys = new short[count];
		int[] tops = new int[count];
		int[] sides = new int[count];
		byte[] flags = new byte[count];
		for (int iz = 0; iz < side; iz++) {
			for (int ix = 0; ix < side; ix++) {
				int idx = iz * side + ix;
				// Ridge at ix in [16..24] -> world X in [32..50) when stepBlocks = 2.
				ys[idx] = (ix >= 16 && ix <= 24) ? (short) -38 : (short) -60;
				tops[idx] = 0x557744;
				sides[idx] = 0x554433;
			}
		}
		MapTileChunk chunk = new MapTileChunk(
			0, 0, 1, 2, side,
			compressZlib(encodeCells(side, ys, tops, sides, flags))
		);

		SatelliteTileCache cache = new SatelliteTileCache();
		assertTrue(cache.putChunk(chunk));

		float[] slice = cache.sampleElevationSlice(10.0, 20.0, 200.0, 20.0, 20);
		assertEquals(20, slice.length);
		assertEquals(-60.0f, slice[0], 1e-4f);
		boolean sawRidge = false;
		for (float h : slice) {
			if (Math.abs(h - (-38.0f)) < 1e-4f) {
				sawRidge = true;
			}
		}
		assertTrue(sawRidge, "elevation slice should capture the -38 ridge");
		// Unloaded cells past x = 128 default cleanly to -60.
		assertEquals(-60.0f, slice[19], 1e-4f);

		double[] ridgePick = cache.pickWorldPosition(40.0, 20.0);
		assertArrayEquals(new double[] {40.0, -38.0, 20.0}, ridgePick, 1e-6);

		double[] unloadedPick = cache.pickWorldPosition(450.0, -300.0);
		assertArrayEquals(new double[] {450.0, -60.0, -300.0}, unloadedPick, 1e-6);
	}

	@Test
	void buildMissingOrStaleRequestsCapsAt16EnforcesCooldownSkipsUpToDateAndUpdatesOnRevisionBump() {
		SatelliteTileCache cache = new SatelliteTileCache(8);

		// Wide viewport covering >16 tiles -> capped at Sector0Limits.MAX_MAP_TILE_REQUESTS (16).
		List<MapTileRequestEntry> firstBatch = cache.buildMissingOrStaleRequests(0.0, 0.0, 600.0, 2, 1_000L);
		assertEquals(Sector0Limits.MAX_MAP_TILE_REQUESTS, firstBatch.size());
		for (MapTileRequestEntry e : firstBatch) {
			assertEquals(0, e.knownRevision());
		}

		// Rate-limited within 500 ms cooldown -> empty list.
		assertTrue(cache.buildMissingOrStaleRequests(0.0, 0.0, 600.0, 2, 1_300L).isEmpty());

		// After cooldown (>= 500 ms), requests next missing tiles instead of repeating still-in-flight ones.
		List<MapTileRequestEntry> secondBatch = cache.buildMissingOrStaleRequests(0.0, 0.0, 600.0, 2, 1_600L);
		assertFalse(secondBatch.isEmpty());
		assertTrue(secondBatch.size() <= Sector0Limits.MAX_MAP_TILE_REQUESTS);
		assertNotEquals(firstBatch.getFirst(), secondBatch.getFirst());

		// Insert tile (0, 0) at revision 1; small viewport covering only (0, 0) skips it while fresh.
		MapTileChunk rev1 = buildFlatChunk(0, 0, 1, 2, 64, (short) -60, 0x557744, 0x445533);
		assertTrue(cache.putChunk(rev1));
		// Duplicate/older revision must NOT trigger re-bake.
		assertFalse(cache.putChunk(rev1));

		List<MapTileRequestEntry> freshReqs = cache.buildMissingOrStaleRequests(64.0, 64.0, 20.0, 2, 2_500L);
		assertTrue(freshReqs.isEmpty(), "up-to-date cached tile should be skipped, got " + freshReqs);

		// Revision bump updates cached tile data & revision.
		MapTileChunk rev2 = buildFlatChunk(0, 0, 2, 2, 64, (short) -52, 0x664433, 0x553322);
		assertTrue(cache.putChunk(rev2, 2_500L));
		assertEquals(2, cache.getTile(new TileKey(0, 0)).orElseThrow().revision());
		assertEquals(-52.0, cache.pickWorldPosition(64.0, 64.0)[1], 1e-6);

		// Immediately after rev2 update it is still up-to-date and skipped.
		assertTrue(cache.buildMissingOrStaleRequests(64.0, 64.0, 20.0, 2, 3_100L).isEmpty());

		// Once stale refresh interval passes, tile (0, 0) is re-queried with knownRevision = 2.
		List<MapTileRequestEntry> staleReqs = cache.buildMissingOrStaleRequests(
			64.0, 64.0, 20.0, 2, 2_500L + SatelliteTileCache.STALE_REFRESH_MS + 1_000L
		);
		assertEquals(List.of(new MapTileRequestEntry(0, 0, 2)), staleReqs);

		// LRU eviction respects cache capacity cap (8 tiles).
		for (int i = 0; i < 12; i++) {
			cache.putChunk(buildFlatChunk(i, 5, 1, 2, 64, (short) -60, 0x506050, 0x405040));
		}
		assertEquals(8, cache.size());
	}

	@Test
	void worldToScreenAndScreenToWorldRoundtripAcrossZoomAndPanStates() {
		double[] zooms = {0.5, 1.0, 2.25, 4.0};
		double[][] centers = {{0.0, 0.0}, {-450.5, 320.25}, {1180.0, -940.75}};
		double[][] points = {{0.0, 0.0}, {195.0, -482.0}, {-575.25, -640.5}, {280.0, -1320.0}};

		for (double zoom : zooms) {
			for (double[] c : centers) {
				MapViewport vp = new MapViewport(14, 14, 680, 420, c[0], c[1], zoom);
				for (double[] pt : points) {
					double[] screen = ArtilleryMapScreen.worldToScreen(pt[0], pt[1], vp);
					double[] back = ArtilleryMapScreen.screenToWorld(screen[0], screen[1], vp);
					assertEquals(pt[0], back[0], 1e-6, "X roundtrip mismatch at zoom=" + zoom);
					assertEquals(pt[1], back[1], 1e-6, "Z roundtrip mismatch at zoom=" + zoom);
				}

				// Cardinal direction sanity: North (-Z) is up (smaller screenY), East (+X) is right (larger screenX).
				double[] origin = ArtilleryMapScreen.worldToScreen(c[0], c[1], vp);
				double[] north = ArtilleryMapScreen.worldToScreen(c[0], c[1] - 100.0, vp);
				double[] east = ArtilleryMapScreen.worldToScreen(c[0] + 100.0, c[1], vp);
				assertTrue(north[1] < origin[1], "north (-Z) must map upward on screen");
				assertTrue(east[0] > origin[0], "east (+X) must map rightward on screen");
			}
		}
	}

	@Test
	void buildAimRequestCoversSpgPointMrsiGradAreaCreepingAndHimarsMultiTarget() throws Exception {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		VehicleSpec msta = assets.get("msta_s_2s19m2").spec();
		VehicleSpec pzh = assets.get("pzh_2000").spec();
		VehicleSpec grad = assets.get("bm21_grad").spec();
		VehicleSpec himars = assets.get("m142_himars").spec();

		double[] targetA = {195.0, -60.0, -482.0};
		double[] targetB = {245.0, -60.0, -540.0};

		// 1. Msta-S SPG Point (requesting MRSI on Msta-S must gracefully fall back to POINT since mrsiMaxRounds == 0).
		IndirectAimRequest mstaReq = ArtilleryMapScreen.buildAimRequest(
			10, msta,
			ArtilleryMapScreen.MODE_SPG_MRSI,
			ArtilleryMapScreen.ARC_HIGH,
			ArtilleryMapScreen.CHARGE_AUTO,
			3, 1, 0.0f,
			targetA, Optional.empty(), List.of()
		);
		assertEquals(ArtilleryMapScreen.MODE_SPG_POINT, mstaReq.mode());
		assertEquals(ArtilleryMapScreen.ARC_HIGH, mstaReq.arc());
		assertEquals(ArtilleryMapScreen.CHARGE_AUTO, mstaReq.chargeIndex());
		assertEquals(0, mstaReq.mrsiRounds());
		assertEquals(1, mstaReq.salvoCount());
		assertEquals(mstaReq, Sector0Codec.decodeClient(Sector0Codec.encodeClient(mstaReq)));

		// 2. PzH 2000 MRSI x3.
		IndirectAimRequest pzhMrsi = ArtilleryMapScreen.buildAimRequest(
			11, pzh,
			ArtilleryMapScreen.MODE_SPG_MRSI,
			ArtilleryMapScreen.ARC_HIGH,
			ArtilleryMapScreen.CHARGE_AUTO,
			3, 1, 0.0f,
			targetA, Optional.empty(), List.of()
		);
		assertEquals(ArtilleryMapScreen.MODE_SPG_MRSI, pzhMrsi.mode());
		assertEquals(3, pzhMrsi.mrsiRounds());
		assertEquals(pzhMrsi, Sector0Codec.decodeClient(Sector0Codec.encodeClient(pzhMrsi)));

		// 3. BM-21 Grad Area (clamps radius 25..90m and preserves ARC_HIGH since Grad supports high-angle fire).
		IndirectAimRequest gradArea = ArtilleryMapScreen.buildAimRequest(
			12, grad,
			ArtilleryMapScreen.MODE_MLRS_AREA,
			ArtilleryMapScreen.ARC_HIGH,
			0, 0, 20, 140.0f,
			targetA, Optional.of(targetB), List.of()
		);
		assertEquals(ArtilleryMapScreen.MODE_MLRS_AREA, gradArea.mode());
		assertEquals(ArtilleryMapScreen.ARC_HIGH, gradArea.arc());
		assertEquals(20, gradArea.salvoCount());
		assertEquals(90.0f, gradArea.zoneRadiusM(), 1e-4f);
		assertTrue(gradArea.targetB().isEmpty());
		assertEquals(gradArea, Sector0Codec.decodeClient(Sector0Codec.encodeClient(gradArea)));

		// 4. BM-21 Grad Creeping Line A -> B.
		IndirectAimRequest gradCreep = ArtilleryMapScreen.buildAimRequest(
			12, grad,
			ArtilleryMapScreen.MODE_MLRS_CREEPING_LINE,
			ArtilleryMapScreen.ARC_LOW,
			0, 0, 40, 50.0f,
			targetA, Optional.of(targetB), List.of()
		);
		assertEquals(ArtilleryMapScreen.MODE_MLRS_CREEPING_LINE, gradCreep.mode());
		assertEquals(40, gradCreep.salvoCount());
		assertEquals(0.0f, gradCreep.zoneRadiusM(), 1e-4f);
		assertArrayEquals(targetB, gradCreep.targetB().orElseThrow(), 1e-6);
		assertEquals(gradCreep, Sector0Codec.decodeClient(Sector0Codec.encodeClient(gradCreep)));

		// 5. M142 HIMARS 6-target queue (targetA + up to 5 extraTargets = 6 total; excess targets trimmed).
		List<double[]> sevenExtras = new ArrayList<>();
		for (int i = 0; i < 7; i++) {
			sevenExtras.add(new double[] {280.0 + i * 20.0, -60.0, -1320.0 - i * 15.0});
		}
		IndirectAimRequest himarsReq = ArtilleryMapScreen.buildAimRequest(
			13, himars,
			ArtilleryMapScreen.MODE_MLRS_MULTI_TARGET,
			ArtilleryMapScreen.ARC_HIGH,
			ArtilleryMapScreen.CHARGE_AUTO,
			0, 6, 0.0f,
			targetA, Optional.empty(), sevenExtras
		);
		assertEquals(ArtilleryMapScreen.MODE_MLRS_MULTI_TARGET, himarsReq.mode());
		assertEquals(5, himarsReq.extraTargets().size(), "1 targetA + 5 extraTargets == 6 maxTargets");
		assertEquals(6, himarsReq.salvoCount());
		assertEquals(himarsReq, Sector0Codec.decodeClient(Sector0Codec.encodeClient(himarsReq)));
	}

	@Test
	void formatRejectReasonCoversAllCodes0Through7AndUnknown() {
		assertEquals("ОК", ArtilleryMapScreen.formatRejectReason(0));
		assertEquals("ВНЕ ДАЛЬНОСТИ", ArtilleryMapScreen.formatRejectReason(1));
		assertEquals("СЛИШКОМ БЛИЗКО", ArtilleryMapScreen.formatRejectReason(2));
		assertEquals("ПЕРЕКРЫТО", ArtilleryMapScreen.formatRejectReason(3));
		assertEquals("ПРЕДЕЛ АЗИМУТА", ArtilleryMapScreen.formatRejectReason(4));
		assertEquals("ЗОНА КАБИНЫ", ArtilleryMapScreen.formatRejectReason(5));
		assertEquals("СУО ОТКЛЮЧЕНА", ArtilleryMapScreen.formatRejectReason(6));
		assertEquals("НУЖНЫ ОПОРЫ", ArtilleryMapScreen.formatRejectReason(7));
		assertTrue(ArtilleryMapScreen.formatRejectReason(99).contains("99"));
	}

	@Test
	void canExecuteAllowsAutoDeployOnNotDeployedAndApexUsesBlockedTrajectory() {
		IndirectSolution feasible = new IndirectSolution(
			1, true, 0, 1, 0.0f, 0.4f, 12.0f, 95.0f, 8.0f, 6.0f, 1.0f,
			Optional.empty(), List.of(), 12.0f, 12.0f
		);
		IndirectSolution notDeployed = new IndirectSolution(
			1, false, ArtilleryMapScreen.REJECT_NOT_DEPLOYED, 0, 0.0f, 0.0f, 0.0f, -60.0f, 0.0f, 0.0f, 1.0f,
			Optional.empty(), List.of(), 0.0f, 0.0f
		);
		IndirectSolution blocked = new IndirectSolution(
			1, false, ArtilleryMapScreen.REJECT_OBSTACLE_BLOCKED, 1, 0.0f, 0.25f, 8.0f, -22.0f, 5.0f, 4.0f, 1.0f,
			Optional.of(new double[] {0.0, -35.0, -100.0}), List.of(), 8.0f, 8.0f
		);
		IndirectSolution blockedNoArc = new IndirectSolution(
			1, false, ArtilleryMapScreen.REJECT_OBSTACLE_BLOCKED, 0, 0.0f, 0.0f, 0.0f, -60.0f, 0.0f, 0.0f, 1.0f,
			Optional.empty(), List.of(), 0.0f, 0.0f
		);
		IndirectSolution outOfRange = new IndirectSolution(
			1, false, 1, 0, 0.0f, 0.0f, 0.0f, -60.0f, 0.0f, 0.0f, 1.0f,
			Optional.empty(), List.of(), 0.0f, 0.0f
		);

		assertTrue(ArtilleryMapScreen.canExecuteSolution(false, true, null));
		assertTrue(ArtilleryMapScreen.canExecuteSolution(false, true, feasible));
		assertTrue(
			ArtilleryMapScreen.canExecuteSolution(false, true, notDeployed),
			"EXECUTE button must allow auto-deploy when rejectReason == 7 (NotDeployed)"
		);
		assertTrue(
			ArtilleryMapScreen.canExecuteSolution(false, true, blocked),
			"advisory obstacle hit with valid flightTimeS > 0 must remain executable"
		);
		assertFalse(ArtilleryMapScreen.canExecuteSolution(false, true, blockedNoArc));
		assertFalse(ArtilleryMapScreen.canExecuteSolution(false, true, outOfRange));
		assertFalse(ArtilleryMapScreen.canExecuteSolution(true, true, notDeployed));
		assertFalse(ArtilleryMapScreen.canExecuteSolution(false, false, feasible));

		// Blocked trajectory whose solved apex (-22m) is below the blocking wall (+10m) must preserve -22m apex!
		assertEquals(
			-22.0,
			ArtilleryMapScreen.resolveElevationSliceApexY(blocked, -60.0, -60.0, 10.0, 800.0, ArtilleryMapScreen.ARC_LOW),
			1e-6
		);
		// Feasible trajectory uses its solved apex.
		assertEquals(
			95.0,
			ArtilleryMapScreen.resolveElevationSliceApexY(feasible, -60.0, -60.0, -50.0, 800.0, ArtilleryMapScreen.ARC_LOW),
			1e-6
		);
		// Infeasible without obstacleHit falls back to preview arch above terrain.
		double previewApex = ArtilleryMapScreen.resolveElevationSliceApexY(
			outOfRange, -60.0, -60.0, -50.0, 800.0, ArtilleryMapScreen.ARC_LOW
		);
		assertTrue(previewApex > 0.0, "preview fallback should arch cleanly above terrain, got " + previewApex);
	}

	@Test
	void canOpenChecksSeatedVehicleSupportsArtilleryMap() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		ClientWorldState world = new ClientWorldState();

		assertFalse(ArtilleryMapScreen.canOpen(world, assets));

		world.apply(new VehicleSpawn(1, "m1a2_sepv3_abrams", new double[] {0, -60, 0}, 0, 0, 0, 0, 0, 0, 0), 100L);
		world.setLocalSeat(1, "driver_main");
		assertFalse(ArtilleryMapScreen.canOpen(world, assets), "MBT must not open artillery map");

		world.apply(new VehicleSpawn(2, "pzh_2000", new double[] {0, -60, 0}, 0, 0, 0, 0, 0, 0, 0), 100L);
		world.setLocalSeat(2, "driver_main");
		assertTrue(ArtilleryMapScreen.canOpen(world, assets));

		world.apply(new VehicleSpawn(3, "bm21_grad", new double[] {0, -60, 0}, 0, 0, 0, 0, 0, 0, 0), 100L);
		world.setLocalSeat(3, "driver_main");
		assertTrue(ArtilleryMapScreen.canOpen(world, assets));

		world.apply(new VehicleSpawn(4, "m142_himars", new double[] {0, -60, 0}, 0, 0, 0, 0, 0, 0, 0), 100L);
		world.setLocalSeat(4, "driver_main");
		assertTrue(ArtilleryMapScreen.canOpen(world, assets));

		world.apply(new VehicleSpawn(5, "msta_s_2s19m2", new double[] {0, -60, 0}, 0, 0, 0, 0, 0, 0, 0), 100L);
		world.setLocalSeat(5, "driver_main");
		assertTrue(ArtilleryMapScreen.canOpen(world, assets));
	}

	@Test
	void tiltedWorldToScreen3DAndScreenToWorld3DRoundtripAndElevationLift() {
		double refY = -60.0;
		double[] zooms = {0.5, 1.0, 2.0, 4.0};
		double[][] centers = {{0.0, 0.0}, {320.5, -480.25}};
		double[][] pts = {{0.0, 0.0}, {180.0, -240.0}, {-145.5, 92.25}};

		for (double zoom : zooms) {
			for (double[] c : centers) {
				MapViewport vp = new MapViewport(12, 12, 620, 460, c[0], c[1], zoom);
				double pxPerM = vp.pixelsPerMeter();

				// Ground-plane round-trip exactness.
				for (double[] pt : pts) {
					double[] sc = ArtilleryMapScreen.worldToScreen3D(pt[0], refY, pt[1], refY, vp);
					double[] back = ArtilleryMapScreen.screenToWorld3D(sc[0], sc[1], refY, vp);
					assertEquals(pt[0], back[0], 1e-6);
					assertEquals(refY, back[1], 1e-6);
					assertEquals(pt[1], back[2], 1e-6);
				}

				// Tilted foreshortening: +100m South shifts Y by 100 * pxPerM * cos(38 deg).
				double[] o = ArtilleryMapScreen.worldToScreen3D(c[0], refY, c[1], refY, vp);
				double[] east = ArtilleryMapScreen.worldToScreen3D(c[0] + 100.0, refY, c[1], refY, vp);
				double[] south = ArtilleryMapScreen.worldToScreen3D(c[0], refY, c[1] + 100.0, refY, vp);
				assertEquals(100.0 * pxPerM, east[0] - o[0], 1e-6);
				assertEquals(100.0 * pxPerM * ArtilleryMapScreen.TILT_Y_SCALE, south[1] - o[1], 1e-6);
				assertTrue((south[1] - o[1]) < (east[0] - o[0]), "tilted Z axis must foreshorten relative to X");

				// Elevation lift: +20m vertically shifts screenY UP (smaller screenY) by 20 * pxPerM * sin(38 deg).
				double[] lifted = ArtilleryMapScreen.worldToScreen3D(c[0], refY + 20.0, c[1], refY, vp);
				assertEquals(o[0], lifted[0], 1e-6);
				assertEquals(20.0 * pxPerM * ArtilleryMapScreen.TILT_HEIGHT_SCALE, o[1] - lifted[1], 1e-6);
			}
		}

		// Verify SatelliteTileCache exposes clean cell-level and tile-column 3D data.
		SatelliteTileCache cache = new SatelliteTileCache();
		cache.putChunk(buildFlatChunk(0, 1, 1, 2, 64, (short) -50, 0x608050, 0x804030));
		cache.putChunk(buildFlatChunk(0, 0, 1, 2, 64, (short) -60, 0x406040, 0x504030));

		CellSample sample = cache.sampleCell(20.0, 140.0);
		assertTrue(sample.loaded());
		assertEquals(-50, sample.topY());
		assertEquals(0x608050, sample.topRgb24());
		assertEquals(0x804030, sample.sideRgb24());
		assertEquals(-50, sample.baseY());

		assertFalse(cache.sampleCell(999.0, 999.0).loaded());

		List<TileColumnData> visible = cache.visibleTileColumns(0.0, 120.0, 0.0, 250.0);
		assertEquals(2, visible.size());
		assertTrue(visible.get(0).tileZ() < visible.get(1).tileZ(), "visible tiles must sort north-to-south");
	}

	@Test
	void middleMouseDragPansMapCenterAccurately() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		ClientWorldState world = new ClientWorldState();
		world.apply(new VehicleSpawn(1, "pzh_2000", new double[] {100.0, -60.0, -200.0}, 0, 0, 0, 0, 0, 0, 0), 100L);
		world.setLocalSeat(1, "driver_main");

		SatelliteTileCache cache = new SatelliteTileCache();
		List<ClientMessage> sent = new ArrayList<>();
		MapController map = new MapController(world, assets, cache, sent::add);

		MapViewport beforeVp = map.viewportFor(800, 500);
		double startX = map.centerWorldX();
		double startZ = map.centerWorldZ();
		double pxPerM = beforeVp.pixelsPerMeter();

		// Anchor ground point under cursor (220, 210) before MMB drag.
		double[] groundBefore = ArtilleryMapScreen.screenToWorld3D(220.0, 210.0, map.refGroundY(), beforeVp);

		assertTrue(map.onMapMouseClicked(2, 220.0, 210.0, beforeVp), "MMB click (button == 2) inside map must start pan");

		double dragX = 60.0;
		double dragY = 48.0;
		assertTrue(
			map.onMapMouseDragged(2, 220.0 + dragX, 210.0 + dragY, dragX, dragY, beforeVp),
			"MMB drag (button == 2) must pan tilted map"
		);

		assertEquals(startX - dragX / pxPerM, map.centerWorldX(), 1e-6);
		assertEquals(startZ - dragY / (pxPerM * ArtilleryMapScreen.TILT_Y_SCALE), map.centerWorldZ(), 1e-6);

		// Verify 1:1 cursor tracking: the same world ground point now projects exactly under the dragged cursor.
		MapViewport afterVp = map.viewportFor(800, 500);
		double[] projectedAfter = ArtilleryMapScreen.worldToScreen3D(
			groundBefore[0], map.refGroundY(), groundBefore[2], map.refGroundY(), afterVp
		);
		assertEquals(220.0 + dragX, projectedAfter[0], 1e-5);
		assertEquals(210.0 + dragY, projectedAfter[1], 1e-5);

		assertTrue(map.onMapMouseReleased(2, 220.0 + dragX, 210.0 + dragY, afterVp));
		assertTrue(sent.isEmpty(), "MMB panning must not place targets or send aim packets");
	}

	@Test
	void ballisticArc3DSamplingProducesPositiveApexAndLandsNearTarget() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		VehicleSpec himars = assets.get("m142_himars").spec();
		ShellDef gmlrs = ArtilleryMapScreen.activePrimaryShell(himars, null);
		VehicleSpec msta = assets.get("msta_s_2s19m2").spec();
		ShellDef he152 = ArtilleryMapScreen.activePrimaryShell(msta, null);

		double[] origin = {0.0, -58.0, 0.0};
		double[] target400 = {0.0, -60.0, -400.0};

		// 1. HIMARS GMLRS 400m LOW arc (rocket motor + quadratic drag + gravity).
		BallisticArc3D himarsArc = ArtilleryMapScreen.solveLocalPreviewArc3D(
			origin, target400, himars, gmlrs, ArtilleryMapScreen.ARC_LOW, ArtilleryMapScreen.CHARGE_AUTO, 44
		);
		assertTrue(himarsArc.solved(), "HIMARS ARC_LOW must solve 400m target");
		assertTrue(himarsArc.points().size() >= 10);
		assertTrue(himarsArc.apexY() > origin[1] + 5.0, "expected positive apex above launch height, got " + himarsArc.apexY());
		assertTrue(himarsArc.flightTimeS() > 1.5, "expected realistic flight time, got " + himarsArc.flightTimeS());
		double himarsMissM = Math.hypot(himarsArc.impactX() - target400[0], himarsArc.impactZ() - target400[2]);
		assertTrue(himarsMissM <= 2.5, "HIMARS 3D arc must land near target, miss=" + himarsMissM);

		// 2. Msta-S 152mm HE 600m LOW arc & 850m HIGH arc (propellant charges + quadratic drag + gravity).
		double[] target600 = {360.0, -60.0, -480.0};
		BallisticArc3D mstaLow = ArtilleryMapScreen.solveLocalPreviewArc3D(
			origin, target600, msta, he152, ArtilleryMapScreen.ARC_LOW, ArtilleryMapScreen.CHARGE_AUTO, 44
		);
		assertTrue(mstaLow.solved(), "Msta-S ARC_LOW must solve 600m target");
		assertTrue(mstaLow.apexY() > origin[1] + 20.0, "low arc must arch above ground, got " + mstaLow.apexY());
		assertTrue(Math.hypot(mstaLow.impactX() - target600[0], mstaLow.impactZ() - target600[2]) <= 2.5);

		double[] target850 = {510.0, -60.0, -680.0};
		BallisticArc3D mstaHigh = ArtilleryMapScreen.solveLocalPreviewArc3D(
			origin, target850, msta, he152, ArtilleryMapScreen.ARC_HIGH, ArtilleryMapScreen.CHARGE_AUTO, 44
		);
		assertTrue(mstaHigh.solved(), "Msta-S ARC_HIGH must solve 850m target");
		assertTrue(mstaHigh.apexY() > origin[1] + 200.0, "high arc must climb well above ground, got " + mstaHigh.apexY());
		double mstaMissM = Math.hypot(mstaHigh.impactX() - target850[0], mstaHigh.impactZ() - target850[2]);
		assertTrue(mstaMissM <= 2.5, "Msta-S high 3D arc must land near target, miss=" + mstaMissM);

		// 3. Direct replay with sampleBallisticArc3D matches solved apex & impact.
		float yaw = (float) Math.atan2(-target850[0], -target850[2]);
		BallisticArc3D replayed = ArtilleryMapScreen.sampleBallisticArc3D(
			origin, target850, yaw, mstaHigh.solvedPitchRad(), he152, mstaHigh.resolvedCharge(), (float) mstaHigh.flightTimeS(), 40
		);
		assertTrue(replayed.solved());
		assertEquals(mstaHigh.apexY(), replayed.apexY(), 0.5);
		assertEquals(mstaHigh.impactX(), replayed.impactX(), 0.5);
		assertEquals(mstaHigh.impactZ(), replayed.impactZ(), 0.5);
	}

	@Test
	void himarsDefaultsToLowArcAccepts400mTargetAndHidesChargeAndMrsiButtons() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		VehicleSpec himars = assets.get("m142_himars").spec();
		ShellDef gmlrs = ArtilleryMapScreen.activePrimaryShell(himars, null);

		assertEquals(ArtilleryMapScreen.ARC_LOW, ArtilleryMapScreen.defaultArcFor(himars));
		assertTrue(ArtilleryMapScreen.shouldShowArcControl(himars), "HIMARS supports low/high arc toggle");
		assertFalse(ArtilleryMapScreen.shouldShowMrsiControl(himars), "HIMARS must hide MRSI buttons");
		assertFalse(ArtilleryMapScreen.shouldShowChargeControl(himars, gmlrs), "HIMARS rockets must hide charge buttons");
		assertFalse(ArtilleryMapScreen.shouldShowSalvoControl(himars), "HIMARS must hide Grad salvo preset buttons");

		// Both ARC_HIGH and ARC_LOW now cleanly solve 400m on HIMARS (via loft energy stages).
		double[] origin = {0.0, -58.0, 0.0};
		double[] target400 = {0.0, -60.0, -400.0};
		BallisticArc3D himarsHigh400 = ArtilleryMapScreen.solveLocalPreviewArc3D(
			origin, target400, himars, gmlrs, ArtilleryMapScreen.ARC_HIGH, ArtilleryMapScreen.CHARGE_AUTO, 32
		);
		assertTrue(himarsHigh400.solved(), "HIMARS ARC_HIGH must solve 400m via loft stages");
		assertTrue(himarsHigh400.solvedPitchRad() > Math.toRadians(45.0), "HIMARS ARC_HIGH must launch steep >45 deg");
		assertTrue(
			ArtilleryMapScreen.solveLocalPreviewArc3D(
				origin, target400, himars, gmlrs, ArtilleryMapScreen.ARC_LOW, ArtilleryMapScreen.CHARGE_AUTO, 32
			).solved(),
			"HIMARS ARC_LOW must accept 400m target cleanly"
		);

		// Instantiate headless MapController seated in HIMARS -> defaults to ARC_LOW, sends ARC_LOW on click,
		// toggles arc cleanly with J / TAB, and dispatches auto-deploy EXECUTE on SPACE when NotDeployed.
		ClientWorldState world = new ClientWorldState();
		world.apply(new VehicleSpawn(7, "m142_himars", new double[] {0.0, -60.0, 0.0}, 0, 0, 0, 0, 0, 0, 0), 100L);
		world.setLocalSeat(7, "driver_main");
		SatelliteTileCache cache = new SatelliteTileCache();
		List<ClientMessage> sent = new ArrayList<>();
		MapController map = new MapController(world, assets, cache, sent::add);

		assertEquals(ArtilleryMapScreen.ARC_LOW, map.arc(), "HIMARS must initialize to ARC_LOW");
		assertEquals(ArtilleryMapScreen.MODE_MLRS_MULTI_TARGET, map.fireMode());

		// Left-click north of launcher and verify sent IndirectAimRequest uses ARC_LOW.
		MapViewport vp = map.viewportFor(800, 500);
		double[] targetScreen = ArtilleryMapScreen.worldToScreen3D(0.0, -60.0, -180.0, map.refGroundY(), vp);
		assertTrue(map.onMapMouseClicked(0, targetScreen[0], targetScreen[1], vp));
		assertEquals(1, sent.size());
		IndirectAimRequest req = (IndirectAimRequest) sent.getFirst();
		assertEquals(ArtilleryMapScreen.MODE_MLRS_MULTI_TARGET, req.mode());
		assertEquals(ArtilleryMapScreen.ARC_LOW, req.arc());

		// Server replies NotDeployed (7) -> SPACE still sends ORDER_EXECUTE for server auto-deploy + fire!
		world.apply(new IndirectSolution(
			7, false, ArtilleryMapScreen.REJECT_NOT_DEPLOYED, 0, 0.0f, 0.0f, 0.0f, -60.0f, 0.0f, 0.0f, 1.0f,
			Optional.empty(), List.of(), 0.0f, 0.0f
		), 200L);
		assertTrue(map.onKeyPressed(InputConstants.KEY_SPACE));
		assertEquals(new IndirectFireOrder(7, ArtilleryMapScreen.ORDER_EXECUTE), sent.getLast());

		// J / TAB cleanly toggle ARC_LOW <-> ARC_HIGH for HIMARS.
		assertTrue(map.onKeyPressed(InputConstants.KEY_J));
		assertEquals(ArtilleryMapScreen.ARC_HIGH, map.arc());
		assertTrue(map.onKeyPressed(InputConstants.KEY_TAB));
		assertEquals(ArtilleryMapScreen.ARC_LOW, map.arc());
	}

	@Test
	void mstaHidesMrsiAndSalvoButtonsAndRussianUiStringsVerified() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		VehicleSpec msta = assets.get("msta_s_2s19m2").spec();
		VehicleSpec pzh = assets.get("pzh_2000").spec();
		VehicleSpec grad = assets.get("bm21_grad").spec();
		ShellDef mstaShell = ArtilleryMapScreen.activePrimaryShell(msta, null);
		ShellDef pzhShell = ArtilleryMapScreen.activePrimaryShell(pzh, null);
		ShellDef gradShell = ArtilleryMapScreen.activePrimaryShell(grad, null);

		// Msta-S: no MRSI, no multi-salvo, yes arc, yes propellant charges.
		assertFalse(ArtilleryMapScreen.shouldShowMrsiControl(msta), "Msta-S must hide MRSI buttons");
		assertFalse(ArtilleryMapScreen.shouldShowSalvoControl(msta), "Msta-S must hide salvo preset buttons");
		assertTrue(ArtilleryMapScreen.shouldShowArcControl(msta));
		assertTrue(ArtilleryMapScreen.shouldShowChargeControl(msta, mstaShell));

		// PzH 2000: supports MRSI x3, arc, charges; hides salvo presets.
		assertTrue(ArtilleryMapScreen.shouldShowMrsiControl(pzh));
		assertFalse(ArtilleryMapScreen.shouldShowSalvoControl(pzh));
		assertTrue(ArtilleryMapScreen.shouldShowArcControl(pzh));
		assertTrue(ArtilleryMapScreen.shouldShowChargeControl(pzh, pzhShell));

		// BM-21 Grad: supports salvo presets & low/high arc toggle; hides MRSI and manual charges.
		assertFalse(ArtilleryMapScreen.shouldShowMrsiControl(grad));
		assertTrue(ArtilleryMapScreen.shouldShowSalvoControl(grad));
		assertTrue(ArtilleryMapScreen.shouldShowArcControl(grad), "Grad supports low/high arc toggle");
		assertFalse(ArtilleryMapScreen.shouldShowChargeControl(grad, gradShell));
		assertTrue(
			ArtilleryMapScreen.solveLocalPreviewArc3D(
				new double[] {0.0, -58.0, 0.0},
				new double[] {0.0, -60.0, -350.0},
				grad,
				gradShell,
				ArtilleryMapScreen.ARC_HIGH,
				ArtilleryMapScreen.CHARGE_AUTO,
				32
			).solved(),
			"Grad ARC_HIGH must solve 350m target cleanly"
		);

		// Verify Russian UI strings across statuses, actions, hints, and unit labels.
		assertEquals("НЕТ ЦЕЛИ", ArtilleryMapScreen.formatStatusLabel(false, false, false, false, null, null));
		assertEquals("ЗАЛП", ArtilleryMapScreen.formatStatusLabel(false, true, true, false, null, null));
		assertEquals("НУЖНЫ ОПОРЫ", ArtilleryMapScreen.formatStatusLabel(false, false, true, true, null, null));
		assertEquals("СУО ОТКЛЮЧЕНА", ArtilleryMapScreen.formatStatusLabel(true, false, true, false, null, null));
		assertEquals("ОГОНЬ [SPACE]", ArtilleryMapScreen.formatPrimaryActionLabel(false, false));
		assertEquals("РАЗВЕРНУТЬ И ОГОНЬ", ArtilleryMapScreen.formatPrimaryActionLabel(false, true));
		assertEquals("СТОП [BKSP]", ArtilleryMapScreen.formatPrimaryActionLabel(true, false));
		assertEquals("ТАНК", ArtilleryMapScreen.unitKindLabel(ArtilleryMapScreen.UNIT_KIND_MBT));
		assertEquals("САУ", ArtilleryMapScreen.unitKindLabel(ArtilleryMapScreen.UNIT_KIND_SPG));
		assertEquals("РСЗО", ArtilleryMapScreen.unitKindLabel(ArtilleryMapScreen.UNIT_KIND_MLRS));
		assertEquals("ПЕХ", ArtilleryMapScreen.unitKindLabel(ArtilleryMapScreen.UNIT_KIND_INFANTRY));
		assertTrue(ArtilleryMapScreen.MAP_NO_TARGET_HINT.contains("ЛКМ"));
		assertTrue(ArtilleryMapScreen.MAP_NO_TARGET_HINT.contains("Пробел"));
		assertFalse(ArtilleryMapScreen.formatRejectHint(ArtilleryMapScreen.REJECT_CAB_HAZARD).isEmpty());
	}

	@Test
	void clearingTargetsHidesStaleRejectionSolutionAndPrimaryArcCacheSeparatesShells() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		ClientWorldState world = new ClientWorldState();
		world.apply(new VehicleSpawn(9, "pzh_2000", new double[] {0.0, -60.0, 0.0}, 0, 0, 0, 0, 0, 0, 0), 100L);
		world.setLocalSeat(9, "driver_main");
		SatelliteTileCache cache = new SatelliteTileCache();
		List<ClientMessage> sent = new ArrayList<>();
		MapController map = new MapController(world, assets, cache, sent::add);

		MapViewport vp = map.viewportFor(800, 500);
		double[] screenPt = ArtilleryMapScreen.worldToScreen3D(0.0, -60.0, -180.0, map.refGroundY(), vp);
		assertTrue(map.onMapMouseClicked(0, screenPt[0], screenPt[1], vp));

		IndirectSolution rejected = new IndirectSolution(
			9, false, ArtilleryMapScreen.REJECT_OUT_OF_RANGE, 0, 0.0f, 0.0f, 0.0f, -60.0f, 0.0f, 0.0f, 1.0f,
			Optional.empty(), List.of(), 0.0f, 0.0f
		);
		world.apply(rejected, 200L);
		assertEquals(rejected, map.activeSolution(9));
		assertNotEquals("НЕТ ЦЕЛИ", ArtilleryMapScreen.formatStatusLabel(false, false, true, false, null, map.activeSolution(9)));

		// Clearing targets must immediately hide the stale rejection solution and restore "НЕТ ЦЕЛИ".
		map.clearTargets();
		assertEquals(null, map.activeSolution(9), "clearing targets must suppress stale IndirectSolution");
		assertEquals("НЕТ ЦЕЛИ", ArtilleryMapScreen.formatStatusLabel(false, false, false, false, null, map.activeSolution(9)));

		// Primary arc cache key includes shell ID so switching shells with identical solution angles never reuses stale drag curves.
		VehicleSpec pzhSpec = assets.get("pzh_2000").spec();
		assertTrue(pzhSpec.shells().size() >= 2);
		ShellDef shellA = pzhSpec.shells().get(0);
		ShellDef shellB = pzhSpec.shells().get(1);
		double[] origin = {0.0, -58.0, 0.0};
		double[] target = {0.0, -60.0, -500.0};
		IndirectSolution sol = new IndirectSolution(
			9, true, 0, 1, 0.0f, 0.35f, 4.5f, 10.0f, 0.0f, 0.0f, 1.0f,
			Optional.empty(), List.of(), 10.0f, 10.0f
		);
		BallisticArc3D arcA = map.resolvePrimaryArc3D(origin, target, pzhSpec, shellA, sol);
		BallisticArc3D arcB = map.resolvePrimaryArc3D(origin, target, pzhSpec, shellB, sol);
		assertTrue(arcA != arcB, "primary arc cache must not return the same cached instance for different shells");
	}

	@Test
	void strategicCameraReverseZUnprojectRoundtripModeToggleMmbPanChunkSafeClampAndAntiRadar() {
		ArtilleryStrategicCamera cam = new ArtilleryStrategicCamera();
		cam.activate(42, 100.0, -60.0, -200.0);
		assertTrue(cam.isActive());
		assertEquals(ViewMode.STRATEGIC, cam.viewMode());

		// 1. Reverse-Z [1..0] projection matrix matching MC 26.4 camera (yaw=180 North-up, pitch=58 down).
		int guiW = 960;
		int guiH = 540;
		CameraPose pose = cam.computeCameraPose(100.0, -200.0, 100.0, -200.0, 12, 320.0);
		assertEquals(ArtilleryStrategicCamera.STRATEGIC_PITCH_DEG, pose.pitchDeg(), 1e-4f);
		assertEquals(ArtilleryStrategicCamera.DEFAULT_YAW_DEG, pose.yawDeg(), 1e-4f);
		assertFalse(pose.liftedAboveMaxSection());

		Matrix4f viewRot = buildMcViewRotationMatrix(pose.yawDeg(), pose.pitchDeg());
		Matrix4f reverseZProj = buildReverseZPerspective(
			(float) Math.toRadians(ArtilleryStrategicCamera.STRATEGIC_FOV_DEG),
			(float) guiW / (float) guiH,
			0.05f,
			2048.0f
		);
		Matrix4f viewRotProj = new Matrix4f(reverseZProj).mul(viewRot);
		cam.updateFrameMatrices(pose.x(), pose.y(), pose.z(), viewRotProj, guiW, guiH);

		// Round-trip accuracy across screen corners and center in Reverse-Z.
		double[][] screenSamples = {{480.0, 270.0}, {220.0, 140.0}, {760.0, 410.0}, {120.0, 460.0}};
		for (double[] s : screenSamples) {
			Vec3 ray = cam.unprojectCursorRay(s[0], s[1]);
			assertEquals(1.0, ray.length(), 1e-4, "unprojected ray must be unit length");
			assertTrue(ray.y < -0.05, "overhead strategic camera ray must point downward, got " + ray);
			double dist = 85.0;
			float[] back = cam.projectWorldToGui(
				pose.x() + ray.x * dist,
				pose.y() + ray.y * dist,
				pose.z() + ray.z * dist
			);
			assertNotNull(back);
			assertEquals(s[0], back[0], 0.25, "Reverse-Z roundtrip guiX mismatch");
			assertEquals(s[1], back[1], 0.25, "Reverse-Z roundtrip guiY mismatch");
		}
		// Point strictly behind camera must return null.
		assertNull(cam.projectWorldToGui(pose.x(), pose.y() + 60.0, pose.z() + 80.0));

		// Also verify standard OpenGL [-1..1] projection works identically (clip-depth convention immune).
		Matrix4f glProj = new Matrix4f().perspective(
			(float) Math.toRadians(ArtilleryStrategicCamera.STRATEGIC_FOV_DEG),
			(float) guiW / (float) guiH,
			0.05f,
			2048.0f
		);
		cam.updateFrameMatrices(pose.x(), pose.y(), pose.z(), new Matrix4f(glProj).mul(viewRot), guiW, guiH);
		Vec3 glCenterRay = cam.unprojectCursorRay(480.0, 270.0);
		assertTrue(glCenterRay.y < -0.5, "OpenGL projection ray must also point forward/down, got " + glCenterRay);
		float[] glBack = cam.projectWorldToGui(
			pose.x() + glCenterRay.x * 80.0,
			pose.y() + glCenterRay.y * 80.0,
			pose.z() + glCenterRay.z * 80.0
		);
		assertNotNull(glBack);
		assertEquals(480.0, glBack[0], 0.25);
		assertEquals(270.0, glBack[1], 0.25);

		// 2. G key toggles STRATEGIC <-> TRAJECTORY (32..38 deg pitch aligned along gun->focus azimuth).
		cam.setFocus(250.0, -60.0, -350.0);
		assertEquals(ViewMode.TRAJECTORY, cam.toggleViewMode(100.0, -200.0));
		CameraPose trajPose = cam.computeCameraPose(100.0, -200.0, 100.0, -200.0, 16, 320.0);
		assertTrue(
			trajPose.pitchDeg() >= ArtilleryStrategicCamera.TRAJECTORY_MIN_PITCH_DEG - 1e-3f
				&& trajPose.pitchDeg() <= ArtilleryStrategicCamera.TRAJECTORY_MAX_PITCH_DEG + 1e-3f,
			"TRAJECTORY pitch must be in 32..38 deg, got " + trajPose.pitchDeg()
		);
		float expectedAz = (float) Math.toDegrees(Math.atan2(-(250.0 - 100.0), (-350.0 - (-200.0))));
		assertEquals(expectedAz, trajPose.yawDeg(), 0.2f);
		assertEquals(ViewMode.STRATEGIC, cam.toggleViewMode(100.0, -200.0));

		// 3. MMB drag updates focus XZ cleanly.
		cam.setFocus(100.0, -60.0, -200.0);
		cam.computeCameraPose(100.0, -200.0, 100.0, -200.0, 12, 320.0);
		double beforeX = cam.focusX();
		double beforeZ = cam.focusZ();
		cam.panByScreenDelta(40.0, 30.0, 540);
		assertTrue(cam.focusX() < beforeX, "dragging right must move North-up focus West (-X)");
		assertTrue(cam.focusZ() < beforeZ, "dragging down must move North-up focus North (-Z)");

		// 4. Infinite panning: orbits freely around focus at any distance with NO player-centered clamp & NO forced Y=322 lift.
		double maxSectionTopY = ArtilleryStrategicCamera.maxSectionTopBlockY(19); // 320 m
		cam.setAltitudeM(ArtilleryStrategicCamera.DEFAULT_ALTITUDE_M);
		cam.setFocus(0.0, -60.0, -600.0);
		CameraPose distantPose = cam.computeCameraPose(0.0, 0.0, 0.0, 0.0, 10, maxSectionTopY, (cx, cz) -> true);
		assertFalse(distantPose.liftedAboveMaxSection());
		assertEquals(-60.0 + ArtilleryStrategicCamera.DEFAULT_ALTITUDE_M, distantPose.y(), 1e-3);
		assertTrue(Math.hypot(distantPose.x(), distantPose.z()) > 550.0, "camera must pan freely past old safeRadiusM");

		// If camera chunk is momentarily unloaded while zoomed low (<42 m), keep camY gently at focusY + 42 m (never Y=322).
		cam.setAltitudeM(24.0);
		CameraPose unloadedPose = cam.computeCameraPose(0.0, 0.0, 0.0, 0.0, 10, maxSectionTopY, (cx, cz) -> false);
		assertFalse(unloadedPose.liftedAboveMaxSection());
		assertEquals(-60.0 + 42.0, unloadedPose.y(), 1e-3);

		// 5. Airtight Fog of War: own vehicle, knocked out, or server TacticalMapSnapshot blips ONLY (no teamId bypass!).
		ClientWorldState world = new ClientWorldState();
		world.apply(new VehicleSpawn(1, "pzh_2000", new double[] {0, -60, 0}, 0, 0, 0, 0, 0, 0, 0, 1), 100L);
		world.apply(new VehicleSpawn(2, "m1a2_sepv3_abrams", new double[] {30, -60, -40}, 0, 0, 0, 0, 0, 0, 0, 1), 100L);
		world.apply(new VehicleSpawn(3, "t90m_proryv", new double[] {0, -60, -200}, 0, 0, 0, 0, 0, 0, 0, 2), 100L);
		world.apply(new VehicleSpawn(4, "t90m_proryv", new double[] {50, -60, -250}, 0, 0, 0, 0, 0, 0, 0, 2), 100L);
		world.apply(new VehicleSpawn(5, "m1a2_sepv3_abrams", new double[] {60, -60, -80}, 0, 0, 0, 0, 0, 0, 0, 1), 100L);
		world.setLocalSeat(1, "driver_main");
		world.apply(new TacticalMapSnapshot(
			10,
			List.of(
				new MapBlip(5, 1, ArtilleryMapScreen.UNIT_KIND_MBT, new double[] {60, -60, -80}, 0.0f, 0.0f),
				new MapBlip(3, 2, ArtilleryMapScreen.UNIT_KIND_MBT, new double[] {0, -60, -200}, 0.0f, 6.5f),
				new MapBlip(4, 2, ArtilleryMapScreen.UNIT_KIND_MBT, new double[] {50, -60, -250}, 0.0f, 0.0f),
				new MapBlip(501, 2, ArtilleryMapScreen.UNIT_KIND_INFANTRY, new double[] {20, -60, -180}, 0.0f, 4.0f)
			),
			List.of()
		), 150L);

		assertTrue(ArtilleryStrategicCamera.isVehicleVisibleInStrategicView(1, world), "own vehicle visible");
		assertFalse(ArtilleryStrategicCamera.isVehicleVisibleInStrategicView(2, world), "unspotted unoccupied same-team vehicle hidden");
		assertTrue(ArtilleryStrategicCamera.isVehicleVisibleInStrategicView(5, world), "server-authorized friendly blip visible");
		assertTrue(ArtilleryStrategicCamera.isVehicleVisibleInStrategicView(3, world), "actively spotted enemy visible");
		assertFalse(ArtilleryStrategicCamera.isVehicleVisibleInStrategicView(4, world), "expired/unspotted enemy hidden");
		assertFalse(ArtilleryStrategicCamera.isVehicleVisibleInStrategicView(999, world), "unknown unspotted enemy hidden");
		assertTrue(ArtilleryStrategicCamera.isPlayerVisibleInStrategicView(501, 100, world), "spotted enemy player visible");
		assertFalse(ArtilleryStrategicCamera.isPlayerVisibleInStrategicView(502, 100, world), "unspotted enemy player hidden");
		assertFalse(ArtilleryStrategicCamera.isPlayerVisibleInStrategicView(100, 100, world), "local seated player hidden");
	}

	@Test
	void liveMouseMovedThrottlesAimRequestsSpgLmbFiresImmediatelyAndHimarsPinsInBothArcs() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		ClientWorldState world = new ClientWorldState();
		world.apply(new VehicleSpawn(10, "pzh_2000", new double[] {0.0, -60.0, 0.0}, 0, 0, 0, 0, 0, 0, 0), 100L);
		world.setLocalSeat(10, "driver_main");

		SatelliteTileCache cache = new SatelliteTileCache();
		List<ClientMessage> sent = new ArrayList<>();
		ArtilleryStrategicCamera cam = new ArtilleryStrategicCamera();
		MapController spgMap = new MapController(world, assets, cache, sent::add, cam);
		spgMap.activateStrategicCamera();

		CameraPose pose = cam.computeCameraPose(0.0, 0.0, 0.0, 0.0, 12, 320.0);
		Matrix4f viewRotProj = new Matrix4f(buildReverseZPerspective(
			(float) Math.toRadians(ArtilleryStrategicCamera.STRATEGIC_FOV_DEG), 16.0f / 9.0f, 0.05f, 2048.0f
		)).mul(buildMcViewRotationMatrix(pose.yawDeg(), pose.pitchDeg()));
		cam.updateFrameMatrices(pose.x(), pose.y(), pose.z(), viewRotProj, 960, 540);

		// Live mouseMoved dispatches throttled IndirectAimRequest (~10 Hz).
		assertTrue(spgMap.onLiveMouseMoved(480.0, 220.0, 1_000L, null));
		assertEquals(1, sent.size());
		assertTrue(sent.getFirst() instanceof IndirectAimRequest);

		// Within 100 ms throttle window -> cursor updates without flooding packets.
		assertFalse(spgMap.onLiveMouseMoved(490.0, 210.0, 1_040L, null));
		assertEquals(1, sent.size());

		// After >= 100 ms -> emits next IndirectAimRequest tracking cursor.
		assertTrue(spgMap.onLiveMouseMoved(510.0, 190.0, 1_120L, null));
		assertEquals(2, sent.size());
		assertTrue(sent.getLast() instanceof IndirectAimRequest);

		// G key toggles strategic camera view mode from MapController.
		assertEquals(ViewMode.STRATEGIC, cam.viewMode());
		assertTrue(spgMap.onKeyPressed(InputConstants.KEY_G));
		assertEquals(ViewMode.TRAJECTORY, cam.viewMode());

		// LMB click on SPG immediately fires (ORDER_EXECUTE) at aimed cursor target!
		int beforeClick = sent.size();
		assertTrue(spgMap.onWorldMouseClicked(
			0, 510.0, 190.0, new double[] {15.0, -60.0, -240.0}, spgMap.viewportFor(960, 540)
		));
		assertTrue(sent.size() > beforeClick);
		assertEquals(
			new IndirectFireOrder(10, ArtilleryMapScreen.ORDER_EXECUTE),
			sent.getLast(),
			"LMB click on SPG must dispatch instant ORDER_EXECUTE"
		);

		// HIMARS multi-target: LMB places pins without auto-firing, works in ARC_LOW & ARC_HIGH, SPACE launches.
		ClientWorldState himarsWorld = new ClientWorldState();
		himarsWorld.apply(new VehicleSpawn(11, "m142_himars", new double[] {0.0, -60.0, 0.0}, 0, 0, 0, 0, 0, 0, 0), 100L);
		himarsWorld.setLocalSeat(11, "driver_main");
		List<ClientMessage> hSent = new ArrayList<>();
		ArtilleryStrategicCamera hCam = new ArtilleryStrategicCamera();
		MapController hMap = new MapController(himarsWorld, assets, cache, hSent::add, hCam);
		hMap.activateStrategicCamera();

		assertEquals(ArtilleryMapScreen.ARC_LOW, hMap.arc());
		assertTrue(hMap.onWorldMouseClicked(0, 480.0, 240.0, new double[] {0.0, -60.0, -400.0}, hMap.viewportFor(960, 540)));
		assertTrue(hMap.onWorldMouseClicked(0, 520.0, 220.0, new double[] {40.0, -60.0, -420.0}, hMap.viewportFor(960, 540)));
		assertEquals(2, hSent.size(), "HIMARS LMB pins targets without premature auto-fire");
		IndirectAimRequest pinReq = (IndirectAimRequest) hSent.getLast();
		assertEquals(ArtilleryMapScreen.ARC_LOW, pinReq.arc());
		assertEquals(1, pinReq.extraTargets().size());

		// Toggle to ARC_HIGH -> preserves all pins and re-aims in ARC_HIGH, then SPACE launches cleanly.
		assertTrue(hMap.onKeyPressed(InputConstants.KEY_J));
		assertEquals(ArtilleryMapScreen.ARC_HIGH, hMap.arc());
		assertEquals(ArtilleryMapScreen.ARC_HIGH, ((IndirectAimRequest) hSent.getLast()).arc());
		assertTrue(hMap.onKeyPressed(InputConstants.KEY_SPACE));
		assertEquals(new IndirectFireOrder(11, ArtilleryMapScreen.ORDER_EXECUTE), hSent.getLast());
	}

	@Test
	void compactBottomBarHidesUnsupportedButtonsAndFormatsRussianCursorTelemetry() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		VehicleSpec pzh = assets.get("pzh_2000").spec();
		VehicleSpec msta = assets.get("msta_s_2s19m2").spec();
		VehicleSpec grad = assets.get("bm21_grad").spec();
		VehicleSpec himars = assets.get("m142_himars").spec();

		List<String> pzhBtns = ArtilleryMapScreen.buildBottomBarControlIds(pzh, ArtilleryMapScreen.activePrimaryShell(pzh, null));
		assertTrue(pzhBtns.containsAll(List.of("view", "mrsi", "arc", "charge", "fire", "clear")));
		assertFalse(pzhBtns.contains("salvo"));
		assertFalse(pzhBtns.contains("deploy"));

		List<String> mstaBtns = ArtilleryMapScreen.buildBottomBarControlIds(msta, ArtilleryMapScreen.activePrimaryShell(msta, null));
		assertTrue(mstaBtns.containsAll(List.of("view", "arc", "charge", "deploy", "fire", "clear")));
		assertFalse(mstaBtns.contains("mrsi"), "Msta-S bottom bar must hide MRSI");
		assertFalse(mstaBtns.contains("salvo"), "Msta-S bottom bar must hide salvo presets");

		List<String> gradBtns = ArtilleryMapScreen.buildBottomBarControlIds(grad, ArtilleryMapScreen.activePrimaryShell(grad, null));
		assertTrue(gradBtns.containsAll(List.of("view", "grad_mode", "arc", "salvo", "deploy", "fire", "clear")));
		assertFalse(gradBtns.contains("mrsi"), "Grad bottom bar must hide MRSI");
		assertFalse(gradBtns.contains("charge"), "Grad bottom bar must hide charges");

		List<String> himarsBtns = ArtilleryMapScreen.buildBottomBarControlIds(himars, ArtilleryMapScreen.activePrimaryShell(himars, null));
		assertTrue(himarsBtns.containsAll(List.of("view", "arc", "himars_pop", "deploy", "fire", "clear")));
		assertFalse(himarsBtns.contains("mrsi"), "HIMARS bottom bar must hide MRSI");
		assertFalse(himarsBtns.contains("salvo"), "HIMARS bottom bar must hide Grad salvo presets");
		assertFalse(himarsBtns.contains("charge"), "HIMARS bottom bar must hide charges");

		IndirectSolution blocked = new IndirectSolution(
			1, false, ArtilleryMapScreen.REJECT_OBSTACLE_BLOCKED, 1, 0.0f, 0.3f, 6.4f, 40.0f, 8.0f, 6.0f, 1.0f,
			Optional.of(new double[] {0.0, -40.0, -100.0}), List.of(), 6.4f, 6.4f
		);
		IndirectSolution readySol = new IndirectSolution(
			1, true, 0, 1, 0.0f, 0.3f, 6.4f, 40.0f, 8.0f, 6.0f, 1.0f,
			Optional.empty(), List.of(), 6.4f, 6.4f
		);
		assertEquals("420 м · ПЕРЕКРЫТО", ArtilleryMapScreen.formatCursorTelemetry(420.0, null, blocked, 100, false, false));
		assertEquals("420 м · 6.4 с · СВЕДЕНИЕ 74%", ArtilleryMapScreen.formatCursorTelemetry(420.0, null, readySol, 74, false, false));
		assertEquals("420 м · НУЖНЫ ОПОРЫ", ArtilleryMapScreen.formatCursorTelemetry(420.0, null, null, 100, false, true));
	}

	@Test
	void dispersionOvalDoesNotSquareBloomAndNpcFilterAndStationaryThrottleWork() {
		// Server dispLongM = 20.0, dispLatM = 15.0 ALREADY multiplied by server aimBloom = 2.5 -> base is 8.0 x 6.0.
		IndirectSolution bloomed = new IndirectSolution(
			1, true, 0, 1, 0.0f, 0.3f, 6.4f, 40.0f, 20.0f, 15.0f, 2.5f,
			Optional.empty(), List.of(), 6.4f, 6.4f
		);
		double[] sameBloom = ArtilleryWorldOverlayRenderer.computeDispersionOvalAxes(bloomed, 400.0, 2.5f);
		assertEquals(20.0, sameBloom[0], 1e-3, "oval must NOT square server aimBloom");
		assertEquals(15.0, sameBloom[1], 1e-3, "oval must NOT square server aimBloom");
		double[] converged = ArtilleryWorldOverlayRenderer.computeDispersionOvalAxes(bloomed, 400.0, 1.0f);
		assertEquals(8.0, converged[0], 1e-3, "converged bloom=1.0 must recover base server dispersion");
		assertEquals(6.0, converged[1], 1e-3, "converged bloom=1.0 must recover base server dispersion");

		// Anti-radar NPC filter: hides unspotted living NPCs, shows spotted NPCs and dead corpses.
		ClientWorldState world = new ClientWorldState();
		world.apply(new TacticalMapSnapshot(
			100,
			List.of(new MapBlip(ArtilleryStrategicCamera.NPC_SPOT_ID_BASE + 7, 1, ArtilleryMapScreen.UNIT_KIND_INFANTRY, new double[] {10.0, -60.0, -40.0}, 0.0f, 15.0f)),
			List.of()
		), 100L);
		assertTrue(ArtilleryStrategicCamera.isNpcVisibleInStrategicView(7, true, world), "spotted living NPC must render");
		assertFalse(ArtilleryStrategicCamera.isNpcVisibleInStrategicView(9, true, world), "unspotted living NPC must hide");
		assertTrue(ArtilleryStrategicCamera.isNpcVisibleInStrategicView(9, false, world), "dead NPC corpse/gibs always stay visible");

		// FCS independent pitch: true for LRF-active SPG gunner, false for MBT gunner.
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		VehicleSpec pzh = assets.get("pzh_2000").spec();
		VehicleSpec abrams = assets.get("m1a2_sepv3_abrams").spec();
		world.apply(new VehicleSpawn(1, "pzh_2000", new double[] {0.0, -60.0, 0.0}, 0, 0, 0, 0, 0, 0, 0), 100L);
		world.apply(new VehicleSpawn(2, "m1a2_sepv3_abrams", new double[] {20.0, -60.0, 0.0}, 0, 0, 0, 0, 0, 0, 0), 100L);
		VehicleState pzhLrfState = new VehicleState(
			1, 1, new double[] {0.0, -60.0, 0.0}, new float[] {0, 0, 0},
			0, 0, 0, 0, 0, 0, 0, (byte) 0, 800.0f,
			new float[0], new float[0], 0, 0, 0, 0, new float[0],
			Optional.of(350.0f), 1.0f, Optional.empty(), 0, 0, 20, 0, 0, 0, 0xFF, List.of(),
			0, new int[] {20}, new int[0], new int[0], new float[0], 0, 0.0f, Optional.of(350.0f), 0L,
			0, 0.0f, 0.0f, 0.0f, 0, 0
		);
		VehicleState abramsLrfState = new VehicleState(
			2, 1, new double[] {20.0, -60.0, 0.0}, new float[] {0, 0, 0},
			0, 0, 0, 0, 0, 0, 0, (byte) 0, 800.0f,
			new float[0], new float[0], 0, 0, 0, 0, new float[0],
			Optional.of(350.0f), 1.0f, Optional.empty(), 0, 0, 20, 0, 0, 0, 0xFF, List.of(),
			0, new int[] {20}, new int[0], new int[0], new float[0], 0, 0.0f, Optional.of(350.0f), 0L,
			0, 0.0f, 0.0f, 0.0f, 0, 0
		);
		assertTrue(OpticsState.isFcsIndependentPitch(pzh, pzhLrfState, FirstPersonOpticRole.GUNNER));
		assertFalse(OpticsState.isFcsIndependentPitch(abrams, abramsLrfState, FirstPersonOpticRole.GUNNER));
		assertFalse(OpticsState.isFcsIndependentPitch(pzh, world.vehicle(1).orElseThrow().currState(), FirstPersonOpticRole.GUNNER));

		// Stationary cursor relaxes packet rate from 100 ms to 800 ms keepalive.
		world.setLocalSeat(1, "driver_main");
		SatelliteTileCache cache = new SatelliteTileCache();
		List<ClientMessage> sent = new ArrayList<>();
		MapController map = new MapController(world, assets, cache, sent::add);
		assertTrue(map.onLiveCursorAim(new double[] {0.0, -60.0, -250.0}, 1000L));
		assertFalse(map.onLiveCursorAim(new double[] {0.0, -60.0, -250.0}, 1150L), "stationary cursor must NOT resend at 150 ms");
		assertTrue(map.onLiveCursorAim(new double[] {0.0, -60.0, -250.0}, 1850L), "stationary cursor must send keepalive at >= 800 ms");
		assertTrue(map.onLiveCursorAim(new double[] {5.0, -60.0, -250.0}, 1960L), "moving cursor >= 0.25 m must send at 100 ms");
	}

	@Test
	void fogOfWarHidesUnspottedSameTeamUnoccupiedVehicleUntilSpottedAndShowsWrecks() {
		ClientWorldState world = new ClientWorldState();
		world.apply(new VehicleSpawn(1, "pzh_2000", new double[] {0, -60, 0}, 0, 0, 0, 0, 0, 0, 0, 1), 100L);
		world.apply(new VehicleSpawn(2, "t90m_proryv", new double[] {40, -60, -180}, 0, 0, 0, 0, 0, 0, 0, 1), 100L);
		world.apply(new VehicleSpawn(3, "t90m_proryv", new double[] {-30, -60, -220}, 0, 0, 0, 0, 0, 0, 0, 2), 100L);
		world.setLocalSeat(1, "driver_main");

		// Unoccupied same-team vehicle #2 and enemy #3 must stay hidden with no TacticalMapSnapshot.
		assertTrue(ArtilleryStrategicCamera.isVehicleVisibleInStrategicView(1, world));
		assertFalse(ArtilleryStrategicCamera.isVehicleVisibleInStrategicView(2, world));
		assertFalse(ArtilleryStrategicCamera.isVehicleVisibleInStrategicView(3, world));

		// Destroyed wreck (#3 knocked out) becomes visible even without a spot blip.
		world.apply(new VehicleState(
			3, 2, new double[] {-30, -60, -220}, new float[3],
			0, 0, 0, 0, 0, 0, 0, (byte) 0, 0.0f,
			new float[0], new float[0], 0, 0, 0, 0, new float[0],
			Optional.empty(), 0.0f, Optional.empty(), Sector0Flags.FLAG_KNOCKED_OUT, 0, 0, 0, 0, 0, 0, List.of(),
			0, new int[0], new int[0], new int[0], new float[0], 0, 0.0f, Optional.empty(), 0L,
			0, 0.0f, 0.0f, 0.0f, 0, 0
		), 150L);
		assertTrue(ArtilleryStrategicCamera.isVehicleVisibleInStrategicView(3, world), "knocked-out vehicle wreck visible");

		// Once spotted with X (in TacticalMapSnapshot), vehicle #2 becomes visible.
		world.apply(new TacticalMapSnapshot(
			20,
			List.of(new MapBlip(2, 1, ArtilleryMapScreen.UNIT_KIND_MBT, new double[] {40, -60, -180}, 0.0f, 12.0f)),
			List.of()
		), 200L);
		assertTrue(ArtilleryStrategicCamera.isVehicleVisibleInStrategicView(2, world));
	}

	@Test
	void himarsPerPinIndependentConvergenceShrinksFrom17Point8To1Point6WithoutResetOnNewPin() {
		assertEquals(2.8f, ArtilleryStrategicCamera.himarsPinBloom(0L, 2.0f), 1e-4f);
		assertEquals(17.8f, ArtilleryStrategicCamera.himarsPinCepRadiusM(2.8f), 1e-4f);
		assertEquals(0, ArtilleryStrategicCamera.himarsPinConvergencePercent(2.8f));

		float midBloom = ArtilleryStrategicCamera.himarsPinBloom(1_000_000_000L, 2.0f);
		assertEquals(1.9f, midBloom, 1e-4f);
		assertEquals(9.7f, ArtilleryStrategicCamera.himarsPinCepRadiusM(midBloom), 1e-4f);
		assertEquals(50, ArtilleryStrategicCamera.himarsPinConvergencePercent(midBloom));

		float settledBloom = ArtilleryStrategicCamera.himarsPinBloom(2_000_000_000L, 2.0f);
		assertEquals(1.0f, settledBloom, 1e-4f);
		assertEquals(1.6f, ArtilleryStrategicCamera.himarsPinCepRadiusM(settledBloom), 1e-4f);
		assertEquals(100, ArtilleryStrategicCamera.himarsPinConvergencePercent(settledBloom));

		// Adding pin #2 and hovering cursor must NEVER reset pin #1's placement timestamp.
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		ClientWorldState world = new ClientWorldState();
		world.apply(new VehicleSpawn(11, "m142_himars", new double[] {0.0, -60.0, 0.0}, 0, 0, 0, 0, 0, 0, 0), 100L);
		world.setLocalSeat(11, "driver_main");
		SatelliteTileCache cache = new SatelliteTileCache();
		List<ClientMessage> sent = new ArrayList<>();
		ArtilleryStrategicCamera cam = new ArtilleryStrategicCamera();
		MapController map = new MapController(world, assets, cache, sent::add, cam);
		map.activateStrategicCamera();
		MapViewport vp = map.viewportFor(960, 540);

		assertTrue(map.onWorldMouseClicked(0, 480.0, 240.0, new double[] {0.0, -60.0, -400.0}, vp));
		long pin1PlacedNs = cam.targetPlacedNs()[0];
		assertTrue(pin1PlacedNs > 0L);

		// Move mouse across map to drop pin #2 — must not reset pin #1 or inflate cursor bloom.
		map.onLiveCursorAim(new double[] {80.0, -60.0, -480.0}, 200L);
		map.onLiveCursorAim(new double[] {160.0, -60.0, -520.0}, 350L);
		assertTrue(map.onWorldMouseClicked(0, 560.0, 210.0, new double[] {160.0, -60.0, -520.0}, vp));

		long[] placedAfterPin2 = cam.targetPlacedNs();
		assertEquals(2, placedAfterPin2.length);
		assertEquals(pin1PlacedNs, placedAfterPin2[0], "adding pin #2 must preserve pin #1 placedNs");
		assertTrue(placedAfterPin2[1] >= pin1PlacedNs, "pin #2 gets its own fresh placement timestamp");
	}

	@Test
	void gradAreaConvergenceRadiiIncludeUndeployedMultAndBloom() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		VehicleSpec grad = assets.get("bm21_grad").spec();
		float expectedUndeployMult = grad.deploy() != null && grad.deploy().canFireUndeployed()
			? Math.max(1.0f, grad.deploy().undeployedDispersionMult())
			: 1.0f;

		float[] deployedSettled = ArtilleryWorldOverlayRenderer.computeGradAreaRadii(45.0f, grad, true, 1.0f);
		assertEquals(45.0f, deployedSettled[0], 1e-4f);
		assertEquals(45.0f, deployedSettled[1], 1e-4f);

		float[] deployedBloomed = ArtilleryWorldOverlayRenderer.computeGradAreaRadii(45.0f, grad, true, 2.2f);
		assertEquals(45.0f, deployedBloomed[0], 1e-4f);
		assertEquals(99.0f, deployedBloomed[1], 1e-4f);

		float[] undeployedBloomed = ArtilleryWorldOverlayRenderer.computeGradAreaRadii(45.0f, grad, false, 1.5f);
		assertEquals(45.0f * expectedUndeployMult, undeployedBloomed[0], 1e-4f);
		assertEquals(45.0f * expectedUndeployMult * 1.5f, undeployedBloomed[1], 1e-4f);

		// Clamps zoneRadiusM to server [8..120] bounds.
		assertEquals(8.0f, ArtilleryWorldOverlayRenderer.computeGradAreaRadii(2.0f, grad, true, 1.0f)[0], 1e-4f);
		assertEquals(120.0f, ArtilleryWorldOverlayRenderer.computeGradAreaRadii(250.0f, grad, true, 1.0f)[0], 1e-4f);
	}

	@Test
	void strategicViewCenterStreamsOnlyWhileMapOpenAndSendsDeactivateOnce() {
		ArtilleryStrategicCamera cam = new ArtilleryStrategicCamera();
		List<StrategicViewCenter> msgs = new ArrayList<>();
		cam.setStrategicViewSender(msgs::add);

		// Closed map sends zero packets even on repeated deactivate/sync calls.
		cam.syncStrategicViewCenter();
		cam.deactivate();
		assertTrue(msgs.isEmpty(), "closed map must send zero StrategicViewCenter packets");

		// Activate at (35.0, -60.0, -48.0) -> chunk (2, -3), headless fallback radius 16.
		cam.activate(1, 35.0, -60.0, -48.0);
		assertEquals(List.of(new StrategicViewCenter(true, 2, -3, 16)), msgs);

		// Moving focus within same chunk sends zero duplicate packets.
		cam.setFocus(40.0, -60.0, -40.0);
		cam.syncStrategicViewCenter();
		assertEquals(1, msgs.size());

		// Crossing chunk boundary sends updated chunk center.
		cam.setFocus(-20.0, -60.0, 18.0);
		assertEquals(2, msgs.size());
		assertEquals(new StrategicViewCenter(true, -2, 1, 16), msgs.getLast());

		// Closing map sends deactivate exactly once; repeated deactivate sends zero packets.
		cam.deactivate();
		assertEquals(3, msgs.size());
		assertEquals(new StrategicViewCenter(false, 0, 0, 0), msgs.getLast());
		cam.deactivate();
		cam.syncStrategicViewCenter();
		assertEquals(3, msgs.size());
	}

	@Test
	void savedTargetPlanPersistsAcrossMapReopenAndClearsOnExecuteOrClearSavedPlan() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		ClientWorldState world = new ClientWorldState();
		world.apply(new VehicleSpawn(21, "m142_himars", new double[] {0.0, -60.0, 0.0}, 0, 0, 0, 0, 0, 0, 0), 100L);
		world.setLocalSeat(21, "driver_main");
		SatelliteTileCache cache = new SatelliteTileCache();
		ArtilleryStrategicCamera sharedCam = new ArtilleryStrategicCamera();

		// 1. Place two HIMARS pins and toggle to ARC_HIGH, then close the map (deactivate).
		List<ClientMessage> sent1 = new ArrayList<>();
		MapController map1 = new MapController(world, assets, cache, sent1::add, sharedCam);
		map1.activateStrategicCamera();
		MapViewport vp = map1.viewportFor(960, 540);
		double[] pin1 = {10.0, -60.0, -420.0};
		double[] pin2 = {65.0, -60.0, -460.0};
		assertTrue(map1.onWorldMouseClicked(0, 480.0, 240.0, pin1, vp));
		assertTrue(map1.onWorldMouseClicked(0, 520.0, 220.0, pin2, vp));
		assertTrue(map1.onKeyPressed(InputConstants.KEY_J));
		assertEquals(ArtilleryMapScreen.ARC_HIGH, map1.arc());
		long[] origPlacedNs = sharedCam.targetPlacedNs();
		assertEquals(2, origPlacedNs.length);

		map1.deactivateStrategicCamera();
		assertFalse(sharedCam.isActive());
		assertNotNull(sharedCam.savedPlanFor(21, "m142_himars"), "deactivate() must preserve saved target plan");

		// 2. Reopen with a brand-new MapController -> pins, timestamps, and ARC_HIGH restore & re-aim immediately!
		List<ClientMessage> sent2 = new ArrayList<>();
		MapController map2 = new MapController(world, assets, cache, sent2::add, sharedCam);
		map2.activateStrategicCamera();
		assertEquals(ArtilleryMapScreen.ARC_HIGH, map2.arc());
		assertArrayEquals(pin1, sharedCam.targetA(), 1e-6);
		assertEquals(1, sharedCam.extraTargets().size());
		assertArrayEquals(pin2, sharedCam.extraTargets().getFirst(), 1e-6);
		assertArrayEquals(origPlacedNs, sharedCam.targetPlacedNs(), "restored pins must keep original placedNs timestamps");
		assertEquals(1, sent2.size(), "reopening with saved pins must dispatch an immediate IndirectAimRequest");
		IndirectAimRequest restoredReq = (IndirectAimRequest) sent2.getFirst();
		assertEquals(ArtilleryMapScreen.ARC_HIGH, restoredReq.arc());
		assertEquals(1, restoredReq.extraTargets().size());

		// 3. Executing the salvo clears pinned targets while preserving mode/arc preference.
		assertTrue(map2.onKeyPressed(InputConstants.KEY_SPACE));
		assertEquals(new IndirectFireOrder(21, ArtilleryMapScreen.ORDER_EXECUTE), sent2.getLast());
		assertNull(sharedCam.targetA(), "ORDER_EXECUTE must clear pinned targetA");
		assertTrue(sharedCam.extraTargets().isEmpty(), "ORDER_EXECUTE must clear extraTargets");
		var planAfterFire = sharedCam.savedPlanFor(21, "m142_himars");
		assertNotNull(planAfterFire);
		assertNull(planAfterFire.targetA());
		assertEquals(ArtilleryMapScreen.ARC_HIGH, planAfterFire.arc(), "mode/arc preference preserved after firing");

		// 4. clearSavedPlan() (called on seat exit / disconnect / knockout) wipes the saved plan completely.
		sharedCam.clearSavedPlan();
		assertNull(sharedCam.savedPlanFor(21, "m142_himars"));
	}

	@Test
	void dynamicAimBloomGrowsWithCursorAngularErrorUpToCapAndScalesShortRangeDispersion() {
		ArtilleryStrategicCamera cam = new ArtilleryStrategicCamera();
		cam.activate(5, 0.0, -60.0, 0.0);

		// Vehicle facing North (yaw=0, turretYaw=0, turretPitch=0.35 rad) at origin.
		VehicleState st = new VehicleState(
			5, 1, new double[] {0.0, -60.0, 0.0}, new float[3],
			0.0f, 0.0f, 0.0f, 0.0f, 0.35f, 0.0f, 0.0f, (byte) 0, 800.0f,
			new float[0], new float[0], 0, 0, 0, 0, new float[0],
			Optional.empty(), 1.0f, Optional.empty(), 0, 0, 20, 0, 0, 0, 0xFF, List.of(),
			0, new int[] {20}, new int[0], new int[0], new float[0], 0, 0.0f, Optional.empty(), 0L,
			0, 0.0f, 0.0f, 0.0f, 0, 0
		);
		// Rejected/infeasible solution must NOT collapse local yaw-error bloom to 1.0.
		IndirectSolution rejectedSol = new IndirectSolution(
			5, false, ArtilleryMapScreen.REJECT_OUT_OF_RANGE, 0, 0.0f, 0.0f, 0.0f, -60.0f, 0.0f, 0.0f, 1.0f,
			Optional.empty(), List.of(), 0.0f, 0.0f
		);

		// Aim straight ahead (-Z, 0 deg error) -> bloom == 1.0, convergence == 100%.
		cam.updateCursorPositionOnly(new double[] {0.0, -60.0, -300.0});
		float bloom0 = cam.effectiveAimBloom(st, rejectedSol);
		assertEquals(1.0f, bloom0, 1e-4f);
		assertEquals(100, cam.convergencePercent(st, rejectedSol));

		// Aim 30 deg off-axis -> strictly larger bloom even when !sol.feasible().
		cam.updateCursorPositionOnly(new double[] {150.0, -60.0, -259.8076});
		float bloom30 = cam.effectiveAimBloom(st, rejectedSol);
		assertTrue(bloom30 > bloom0 + 0.8f, "30 deg yaw error must grow bloom, got " + bloom30);

		// Aim 90 deg off-axis -> strictly larger still.
		cam.updateCursorPositionOnly(new double[] {300.0, -60.0, 0.0});
		float bloom90 = cam.effectiveAimBloom(st, rejectedSol);
		assertTrue(bloom90 > bloom30 + 1.0f, "90 deg yaw error must grow bloom monotonically, got " + bloom90);

		// Aim 180 deg behind (+Z) -> caps cleanly at MAX_AIM_BLOOM (4.5f) and convergence == 0%.
		cam.updateCursorPositionOnly(new double[] {0.0, -60.0, 300.0});
		float bloom180 = cam.effectiveAimBloom(st, rejectedSol);
		assertEquals(ArtilleryStrategicCamera.MAX_AIM_BLOOM, bloom180, 1e-4f);
		assertEquals(0, cam.convergencePercent(st, rejectedSol));

		// Short-range SPG dispersion (< 2.0 m base) must scale cleanly with liveBloom instead of pinning at 2.0 m.
		IndirectSolution tightSpg = new IndirectSolution(
			5, true, 0, 0, 0.0f, 0.35f, 3.0f, -20.0f, 1.1f, 0.8f, 1.0f,
			Optional.empty(), List.of(), 3.0f, 3.0f
		);
		double[] settledAxes = ArtilleryWorldOverlayRenderer.computeDispersionOvalAxes(tightSpg, 280.0, 1.0f);
		double[] bloomedAxes = ArtilleryWorldOverlayRenderer.computeDispersionOvalAxes(tightSpg, 280.0, 4.5f);
		assertEquals(2.0, settledAxes[0], 1e-4);
		assertEquals(2.0, settledAxes[1], 1e-4);
		assertEquals(9.0, bloomedAxes[0], 1e-4, "short-range dispersion must expand smoothly up to 4.5x");
		assertEquals(9.0, bloomedAxes[1], 1e-4, "short-range dispersion must expand smoothly up to 4.5x");
	}

	@Test
	void creepingLineHoverAimKeepaliveAndZeroBloomInflationAfterPinA() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		ClientWorldState world = new ClientWorldState();
		world.apply(new VehicleSpawn(31, "bm21_grad", new double[] {0.0, -60.0, 0.0}, 0, 0, 0, 0, 0, 0, 0), 100L);
		world.setLocalSeat(31, "driver_main");
		SatelliteTileCache cache = new SatelliteTileCache();
		ArtilleryStrategicCamera cam = new ArtilleryStrategicCamera();
		List<ClientMessage> sent = new ArrayList<>();
		MapController map = new MapController(world, assets, cache, sent::add, cam);
		map.activateStrategicCamera();
		MapViewport vp = map.viewportFor(960, 540);

		// Hovering in AREA sets targetA; toggling to CREEPING_LINE must clear stale targetA.
		assertTrue(map.onLiveCursorAim(new double[] {5.0, -60.0, -220.0}, 1000L));
		assertNotNull(cam.targetA());
		assertTrue(map.onKeyPressed(InputConstants.KEY_TAB));
		assertEquals(ArtilleryMapScreen.MODE_MLRS_CREEPING_LINE, map.fireMode());
		assertNull(cam.targetA(), "switching AREA -> CREEPING_LINE must clear stale hover targetA");

		// 1. Before placing A, hovering sends live IndirectAimRequest so launcher slews toward cursor.
		sent.clear();
		assertTrue(map.onLiveCursorAim(new double[] {20.0, -60.0, -300.0}, 2000L));
		assertEquals(1, sent.size());
		IndirectAimRequest hoverReq = (IndirectAimRequest) sent.getFirst();
		assertEquals(ArtilleryMapScreen.MODE_MLRS_CREEPING_LINE, hoverReq.mode());
		assertArrayEquals(new double[] {20.0, -60.0, -300.0}, hoverReq.targetA(), 1e-6);

		// 2. Place A and B, then let cursorBloomExtra decay cleanly.
		double[] ptA = {20.0, -60.0, -300.0};
		double[] ptB = {90.0, -60.0, -320.0};
		assertTrue(map.onWorldMouseClicked(0, 480.0, 240.0, ptA, vp));
		assertTrue(map.onWorldMouseDragged(0, 540.0, 230.0, 60.0, -10.0, ptB, vp));
		assertTrue(map.onMapMouseReleased(0, 540.0, 230.0, vp));
		cam.stepSmoothing(5.0f);

		// Vehicle fully aligned on ptA (atan2(-20, 300)) and settled server solution -> 100% convergence.
		float alignedYaw = (float) Math.atan2(-20.0, 300.0);
		VehicleState alignedSt = new VehicleState(
			31, 1, new double[] {0.0, -60.0, 0.0}, new float[3],
			0.0f, 0.0f, 0.0f, alignedYaw, 0.25f, 0.0f, 0.0f, (byte) 0, 800.0f,
			new float[0], new float[0], 0, 0, 0, 0, new float[0],
			Optional.empty(), 1.0f, Optional.empty(), 0, 0, 40, 0, 0, 0, 0xFF, List.of(),
			0, new int[] {40}, new int[0], new int[0], new float[0], 0, 0.0f, Optional.empty(), 0L,
			0, 0.0f, 0.0f, 0.0f, 0, 0
		);
		IndirectSolution settledSol = new IndirectSolution(
			31, true, 0, 0, alignedYaw, 0.25f, 4.5f, -15.0f, 18.0f, 8.0f, 1.0f,
			Optional.empty(), List.of(), 4.5f, 7.0f
		);

		// Moving mouse across map after A-B is pinned must NOT inflate bloom and must keep sending keepalives.
		sent.clear();
		map.onLiveCursorAim(new double[] {220.0, -60.0, -120.0}, 2600L);
		assertEquals(1.0f, cam.effectiveAimBloom(alignedSt, settledSol), 1e-4f,
			"hovering after Line A-B is pinned must not inflate cursor bloom");
		assertEquals(100, cam.convergencePercent(alignedSt, settledSol),
			"Line A-B must converge cleanly to 100%");
		assertEquals(1, sent.size(), "stationary keepalive must refresh server live window every 450ms");

		// Even with mouse over bottom bar (tickPinnedAimKeepalive alone), keepalives keep firing past 1.5s.
		assertFalse(map.tickPinnedAimKeepalive(2600L + ArtilleryMapScreen.STATIONARY_AIM_KEEPALIVE_MS - 100L));
		assertTrue(map.tickPinnedAimKeepalive(2600L + ArtilleryMapScreen.STATIONARY_AIM_KEEPALIVE_MS));
		assertEquals(2, sent.size());
		IndirectAimRequest keepalive = (IndirectAimRequest) sent.getLast();
		assertArrayEquals(ptA, keepalive.targetA(), 1e-6);
		assertTrue(keepalive.targetB().isPresent());
		assertArrayEquals(ptB, keepalive.targetB().get(), 1e-6);
	}

	private static Matrix4f buildMcViewRotationMatrix(float yawDeg, float pitchDeg) {
		Quaternionf q = new Quaternionf().rotationYXZ(
			(float) Math.PI - (float) Math.toRadians(yawDeg),
			-(float) Math.toRadians(pitchDeg),
			0.0f
		);
		return new Matrix4f().rotation(q.conjugate(new Quaternionf()));
	}

	private static Matrix4f buildReverseZPerspective(float fovyRad, float aspect, float zNear, float zFar) {
		float f = (float) (1.0 / Math.tan(fovyRad * 0.5));
		Matrix4f m = new Matrix4f().zero();
		m.m00(f / aspect);
		m.m11(f);
		m.m22(zNear / (zFar - zNear));
		m.m23(-1.0f);
		m.m32((zFar * zNear) / (zFar - zNear));
		return m;
	}

	private static int luminance(int argb) {
		int r = (argb >>> 16) & 0xFF;
		int g = (argb >>> 8) & 0xFF;
		int b = argb & 0xFF;
		return (r * 299 + g * 587 + b * 114) / 1000;
	}
}
