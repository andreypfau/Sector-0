package com.sector0.client.map;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.map.ArtilleryMapScreen.BallisticArc3D;
import com.sector0.client.map.ArtilleryMapScreen.MapController;
import com.sector0.client.map.ArtilleryMapScreen.MapViewport;
import com.sector0.client.map.SatelliteTileCache.CellSample;
import com.sector0.client.map.SatelliteTileCache.DecodedTile;
import com.sector0.client.map.SatelliteTileCache.TileColumnData;
import com.sector0.client.map.SatelliteTileCache.TileKey;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ShellDef;
import com.sector0.client.protocol.Sector0Codec;
import com.sector0.client.protocol.Sector0Limits;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.IndirectAimRequest;
import com.sector0.client.protocol.Sector0Messages.IndirectFireOrder;
import com.sector0.client.protocol.Sector0Messages.IndirectSolution;
import com.sector0.client.protocol.Sector0Messages.MapTileChunk;
import com.sector0.client.protocol.Sector0Messages.MapTileRequestEntry;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.state.ClientWorldState;
import java.io.ByteArrayOutputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.Optional;
import java.util.zip.Deflater;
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

		// 3. BM-21 Grad Area (clamps radius 25..90m and forces LOW arc since allowHighAngle == false).
		IndirectAimRequest gradArea = ArtilleryMapScreen.buildAimRequest(
			12, grad,
			ArtilleryMapScreen.MODE_MLRS_AREA,
			ArtilleryMapScreen.ARC_HIGH,
			0, 0, 20, 140.0f,
			targetA, Optional.of(targetB), List.of()
		);
		assertEquals(ArtilleryMapScreen.MODE_MLRS_AREA, gradArea.mode());
		assertEquals(ArtilleryMapScreen.ARC_LOW, gradArea.arc());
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
		assertFalse(ArtilleryMapScreen.canExecuteSolution(false, true, blocked));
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

		// Confirm why ARC_HIGH was broken for 400m while ARC_LOW cleanly accepts it.
		double[] origin = {0.0, -58.0, 0.0};
		double[] target400 = {0.0, -60.0, -400.0};
		assertFalse(
			ArtilleryMapScreen.solveLocalPreviewArc3D(
				origin, target400, himars, gmlrs, ArtilleryMapScreen.ARC_HIGH, ArtilleryMapScreen.CHARGE_AUTO, 32
			).solved(),
			"HIMARS ARC_HIGH rejects 400m (<2359m min high-angle range)"
		);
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

		// BM-21 Grad: supports salvo presets; hides MRSI, high arc, charges.
		assertFalse(ArtilleryMapScreen.shouldShowMrsiControl(grad));
		assertTrue(ArtilleryMapScreen.shouldShowSalvoControl(grad));
		assertFalse(ArtilleryMapScreen.shouldShowArcControl(grad));
		assertFalse(ArtilleryMapScreen.shouldShowChargeControl(grad, gradShell));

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

	private static int luminance(int argb) {
		int r = (argb >>> 16) & 0xFF;
		int g = (argb >>> 8) & 0xFF;
		int b = argb & 0xFF;
		return (r * 299 + g * 587 + b * 114) / 1000;
	}
}
