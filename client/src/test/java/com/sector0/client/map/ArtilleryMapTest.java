package com.sector0.client.map;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.map.ArtilleryMapScreen.MapViewport;
import com.sector0.client.map.SatelliteTileCache.DecodedTile;
import com.sector0.client.map.SatelliteTileCache.TileKey;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.protocol.Sector0Codec;
import com.sector0.client.protocol.Sector0Limits;
import com.sector0.client.protocol.Sector0Messages.IndirectAimRequest;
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
		assertEquals("OK", ArtilleryMapScreen.formatRejectReason(0));
		assertEquals("OUT OF RANGE", ArtilleryMapScreen.formatRejectReason(1));
		assertEquals("TOO CLOSE", ArtilleryMapScreen.formatRejectReason(2));
		assertEquals("BLOCKED", ArtilleryMapScreen.formatRejectReason(3));
		assertEquals("YAW LIMIT", ArtilleryMapScreen.formatRejectReason(4));
		assertEquals("CAB HAZARD", ArtilleryMapScreen.formatRejectReason(5));
		assertEquals("FCC DISABLED", ArtilleryMapScreen.formatRejectReason(6));
		assertEquals("DEPLOY REQUIRED", ArtilleryMapScreen.formatRejectReason(7));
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

	private static int luminance(int argb) {
		int r = (argb >>> 16) & 0xFF;
		int g = (argb >>> 8) & 0xFF;
		int b = argb & 0xFF;
		return (r * 299 + g * 587 + b * 114) / 1000;
	}
}
