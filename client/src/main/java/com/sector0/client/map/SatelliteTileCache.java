package com.sector0.client.map;

import com.mojang.blaze3d.platform.NativeImage;
import com.mojang.blaze3d.platform.NativeImage.Format;
import com.mojang.blaze3d.systems.RenderSystem;
import com.mojang.renderpearl.api.textures.FilterMode;
import com.mojang.renderpearl.api.textures.GpuSampler;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.protocol.Sector0Limits;
import com.sector0.client.protocol.Sector0Messages.MapTileChunk;
import com.sector0.client.protocol.Sector0Messages.MapTileRequestEntry;
import com.sector0.client.state.ClientWorldState;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.HashMap;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.zip.DataFormatException;
import java.util.zip.Inflater;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.texture.TextureManager;
import net.minecraft.client.renderer.texture.TextureResources;
import net.minecraft.resources.Identifier;

/**
 * Client-side LRU cache of server-streamed {@code 64x64} satellite surface tiles ({@link MapTileChunk}),
 * pure headless 2.5D oblique ({@code 20 deg}) hillshade/facade/shadow baker, elevation slice sampler,
 * and rate-limited tile request scheduler.
 */
public final class SatelliteTileCache implements AutoCloseable {
	public static final int DEFAULT_SIDE_CELLS = 64;
	public static final int MAX_SIDE_CELLS = 64;
	public static final int BYTES_PER_CELL = 9;
	public static final int MAX_UNCOMPRESSED_BYTES = MAX_SIDE_CELLS * MAX_SIDE_CELLS * BYTES_PER_CELL;
	public static final int DEFAULT_STEP_BLOCKS = 2;
	public static final short DEFAULT_UNLOADED_Y = -60;
	public static final int DEFAULT_MAX_TILES = 64;
	public static final long REQUEST_COOLDOWN_MS = 500L;
	public static final long INFLIGHT_RETRY_MS = 2_000L;
	public static final long STALE_REFRESH_MS = 10_000L;

	public static final int SURFACE_FLAG_WATER = 1 << 0;
	public static final int SURFACE_FLAG_FOLIAGE = 1 << 1;
	public static final int SURFACE_FLAG_ROAD_OR_CONCRETE = 1 << 2;
	public static final int SURFACE_FLAG_CRATER_SCORCH = 1 << 3;

	public static final double OBLIQUE_ANGLE_RAD = Math.toRadians(20.0);
	public static final double OBLIQUE_COS = Math.cos(OBLIQUE_ANGLE_RAD);
	public static final double OBLIQUE_SIN = Math.sin(OBLIQUE_ANGLE_RAD);

	private static final int MAX_SHADOW_STEPS = 14;
	private static final int MAX_OBLIQUE_LIFT_PX = 12;
	private static final double SUN_RAW_X = -0.58;
	private static final double SUN_RAW_Y = 0.74;
	private static final double SUN_RAW_Z = -0.34;
	private static final double SUN_LEN = Math.sqrt(
		SUN_RAW_X * SUN_RAW_X + SUN_RAW_Y * SUN_RAW_Y + SUN_RAW_Z * SUN_RAW_Z
	);
	private static final double SUN_X = SUN_RAW_X / SUN_LEN;
	private static final double SUN_Y = SUN_RAW_Y / SUN_LEN;
	private static final double SUN_Z = SUN_RAW_Z / SUN_LEN;
	private static final double SUN_HORIZ_LEN = Math.hypot(SUN_RAW_X, SUN_RAW_Z);
	private static final double SUN_STEP_X = SUN_RAW_X / SUN_HORIZ_LEN;
	private static final double SUN_STEP_Z = SUN_RAW_Z / SUN_HORIZ_LEN;
	private static final double SUN_SLOPE_PER_BLOCK = SUN_RAW_Y / SUN_HORIZ_LEN;

	public record TileKey(int tileX, int tileZ) {
	}

	public record DecodedTile(
		int tileX,
		int tileZ,
		int revision,
		int stepBlocks,
		int sideCells,
		short[] topY,
		int[] topRgb24,
		int[] sideRgb24,
		byte[] surfaceFlags
	) {
		public DecodedTile {
			if (sideCells < 1 || sideCells > MAX_SIDE_CELLS) {
				throw new IllegalArgumentException("sideCells out of range: " + sideCells);
			}
			if (stepBlocks < 1 || stepBlocks > 16) {
				throw new IllegalArgumentException("stepBlocks out of range: " + stepBlocks);
			}
			int expected = sideCells * sideCells;
			Objects.requireNonNull(topY, "topY");
			Objects.requireNonNull(topRgb24, "topRgb24");
			Objects.requireNonNull(sideRgb24, "sideRgb24");
			Objects.requireNonNull(surfaceFlags, "surfaceFlags");
			if (topY.length != expected || topRgb24.length != expected
				|| sideRgb24.length != expected || surfaceFlags.length != expected) {
				throw new IllegalArgumentException("tile cell arrays must have length " + expected);
			}
		}

		public int spanBlocks() {
			return sideCells * stepBlocks;
		}

		public int worldOriginX() {
			return tileX * spanBlocks();
		}

		public int worldOriginZ() {
			return tileZ * spanBlocks();
		}

		public short topYAt(int ix, int iz) {
			return topY[iz * sideCells + ix];
		}

		public int topRgbAt(int ix, int iz) {
			return topRgb24[iz * sideCells + ix];
		}

		public int sideRgbAt(int ix, int iz) {
			return sideRgb24[iz * sideCells + ix];
		}

		public int flagsAt(int ix, int iz) {
			return surfaceFlags[iz * sideCells + ix] & 0xFF;
		}
	}

	/**
	 * Single sampled terrain column cell exposed for tilted 3D terrain rendering and 3D roof picking.
	 */
	public record CellSample(
		short topY,
		int topRgb24,
		int sideRgb24,
		int flags,
		short baseY,
		boolean loaded
	) {
	}

	public static final CellSample UNLOADED_CELL = new CellSample(
		DEFAULT_UNLOADED_Y, 0, 0, 0, DEFAULT_UNLOADED_Y, false
	);

	/**
	 * Read-only per-tile column arrays + precomputed NW-hillshaded top/side colors for fast 3D rendering.
	 */
	public record TileColumnData(
		int tileX,
		int tileZ,
		int revision,
		int stepBlocks,
		int sideCells,
		short baseY,
		short[] topY,
		int[] topRgb24,
		int[] sideRgb24,
		int[] shadedTopArgb,
		int[] shadedSideArgb,
		byte[] surfaceFlags
	) {
		public int spanBlocks() {
			return sideCells * stepBlocks;
		}

		public int worldOriginX() {
			return tileX * spanBlocks();
		}

		public int worldOriginZ() {
			return tileZ * spanBlocks();
		}

		public short topYAt(int ix, int iz) {
			return topY[iz * sideCells + ix];
		}

		public int topRgbAt(int ix, int iz) {
			return topRgb24[iz * sideCells + ix];
		}

		public int sideRgbAt(int ix, int iz) {
			return sideRgb24[iz * sideCells + ix];
		}

		public int shadedTopAt(int ix, int iz) {
			return shadedTopArgb[iz * sideCells + ix];
		}

		public int shadedSideAt(int ix, int iz) {
			return shadedSideArgb[iz * sideCells + ix];
		}

		public int flagsAt(int ix, int iz) {
			return surfaceFlags[iz * sideCells + ix] & 0xFF;
		}
	}

	private static final class CachedTile {
		DecodedTile tile;
		TileColumnData columnData;
		int[] bakedPixels;
		short refY;
		int uploadedRevision = -1;
		int uploadedGroundRevision = -1;
		long receivedAtMs = -1L;
		boolean stale;
		final Identifier textureId;
		final Identifier groundTextureId;

		CachedTile(
			DecodedTile tile,
			TileColumnData columnData,
			int[] bakedPixels,
			short refY,
			Identifier textureId,
			Identifier groundTextureId
		) {
			this.tile = tile;
			this.columnData = columnData;
			this.bakedPixels = bakedPixels;
			this.refY = refY;
			this.textureId = textureId;
			this.groundTextureId = groundTextureId;
		}
	}

	private final int maxTiles;
	private final LinkedHashMap<TileKey, CachedTile> tiles;
	private final Map<TileKey, Long> lastRequestedByTile = new HashMap<>();
	private final ArrayDeque<Identifier> pendingTextureReleases = new ArrayDeque<>();
	private long lastRequestBatchMs = Long.MIN_VALUE;
	private int activeStepBlocks = DEFAULT_STEP_BLOCKS;
	private int activeSideCells = DEFAULT_SIDE_CELLS;

	public SatelliteTileCache() {
		this(DEFAULT_MAX_TILES);
	}

	public SatelliteTileCache(int maxTiles) {
		if (maxTiles < 1) {
			throw new IllegalArgumentException("maxTiles must be >= 1");
		}
		this.maxTiles = maxTiles;
		this.tiles = new LinkedHashMap<>(Math.min(maxTiles + 4, 128), 0.75f, true);
	}

	public int size() {
		return tiles.size();
	}

	public int maxTiles() {
		return maxTiles;
	}

	public int activeStepBlocks() {
		return activeStepBlocks;
	}

	public int activeSideCells() {
		return activeSideCells;
	}

	public Optional<DecodedTile> getTile(TileKey key) {
		Objects.requireNonNull(key, "key");
		CachedTile entry = tiles.get(key);
		return entry == null ? Optional.empty() : Optional.of(entry.tile);
	}

	public Optional<TileColumnData> getTileColumnData(TileKey key) {
		Objects.requireNonNull(key, "key");
		CachedTile entry = tiles.get(key);
		return entry == null ? Optional.empty() : Optional.of(entry.columnData);
	}

	/**
	 * Returns all cached tiles intersecting {@code [minWX..maxWX, minWZ..maxWZ]}, sorted north-to-south
	 * ({@code tileZ} ascending, then {@code tileX} ascending) for back-to-front 3D painter's order.
	 */
	public List<TileColumnData> visibleTileColumns(double minWX, double maxWX, double minWZ, double maxWZ) {
		List<TileColumnData> out = new ArrayList<>();
		for (CachedTile entry : tiles.values()) {
			TileColumnData col = entry.columnData;
			int ox = col.worldOriginX();
			int oz = col.worldOriginZ();
			int span = col.spanBlocks();
			if (ox + span < minWX || ox > maxWX || oz + span < minWZ || oz > maxWZ) {
				continue;
			}
			out.add(col);
		}
		out.sort(Comparator.comparingInt(TileColumnData::tileZ).thenComparingInt(TileColumnData::tileX));
		return out;
	}

	/**
	 * Samples terrain elevation, top/side colors, flags, and tile ground reference height at {@code (worldX, worldZ)}.
	 */
	public CellSample sampleCell(double worldX, double worldZ) {
		if (!Double.isFinite(worldX) || !Double.isFinite(worldZ)) {
			return UNLOADED_CELL;
		}
		CachedTile entry = findContainingEntry(worldX, worldZ);
		if (entry == null) {
			return UNLOADED_CELL;
		}
		DecodedTile tile = entry.tile;
		int ix = Math.clamp(
			Math.floorDiv((int) Math.floor(worldX) - tile.worldOriginX(), tile.stepBlocks()),
			0, tile.sideCells() - 1
		);
		int iz = Math.clamp(
			Math.floorDiv((int) Math.floor(worldZ) - tile.worldOriginZ(), tile.stepBlocks()),
			0, tile.sideCells() - 1
		);
		int idx = iz * tile.sideCells() + ix;
		return new CellSample(
			tile.topY()[idx],
			tile.topRgb24()[idx],
			tile.sideRgb24()[idx],
			tile.surfaceFlags()[idx] & 0xFF,
			entry.refY,
			true
		);
	}

	public List<DecodedTile> cachedTilesSnapshot() {
		List<DecodedTile> out = new ArrayList<>(tiles.size());
		for (CachedTile entry : tiles.values()) {
			out.add(entry.tile);
		}
		return out;
	}

	public void markTileStale(int tileX, int tileZ) {
		CachedTile entry = tiles.get(new TileKey(tileX, tileZ));
		if (entry != null) {
			entry.stale = true;
		}
	}

	/**
	 * Drains all pending {@link MapTileChunk} packets queued in {@link ClientWorldState}
	 * and decodes them into the cache, ignoring malformed chunks safely.
	 */
	public int ingestFrom(ClientWorldState worldState) {
		Objects.requireNonNull(worldState, "worldState");
		int applied = 0;
		for (MapTileChunk chunk : worldState.drainPendingMapTileChunks()) {
			try {
				if (putChunk(chunk)) {
					applied++;
				}
			} catch (IllegalArgumentException ignored) {
				// Ignore malformed or zip-bomb payloads from untrusted network frames.
			}
		}
		return applied;
	}

	/**
	 * Decodes and stores a {@link MapTileChunk} if missing or newer than the cached revision.
	 * Returns {@code true} if the cache was updated and pixels were baked.
	 */
	public boolean putChunk(MapTileChunk chunk) {
		return putChunk(chunk, -1L);
	}

	/**
	 * Decodes and stores a {@link MapTileChunk} with an explicit reception timestamp (or {@code -1L} to
	 * lazily anchor on the next {@link #buildMissingOrStaleRequests} call).
	 */
	public boolean putChunk(MapTileChunk chunk, long nowMs) {
		Objects.requireNonNull(chunk, "chunk");
		TileKey key = new TileKey(chunk.tileX(), chunk.tileZ());
		CachedTile existing = tiles.get(key);
		if (existing != null
			&& existing.tile.revision() >= chunk.revision()
			&& existing.tile.stepBlocks() == chunk.stepBlocks()
			&& existing.tile.sideCells() == chunk.sideCells()) {
			existing.stale = false;
			return false;
		}

		DecodedTile decoded = decodeChunk(chunk);
		short refY = computeReferenceGroundY(decoded.topY());
		int[] shadedTop = computeShadedTop(decoded);
		int[] shadedSide = computeShadedSide(decoded);
		int[] baked = bakeObliqueFromShadedTop(decoded, refY, shadedTop);
		TileColumnData columnData = new TileColumnData(
			decoded.tileX(), decoded.tileZ(), decoded.revision(), decoded.stepBlocks(), decoded.sideCells(),
			refY, decoded.topY(), decoded.topRgb24(), decoded.sideRgb24(), shadedTop, shadedSide, decoded.surfaceFlags()
		);
		activeStepBlocks = decoded.stepBlocks();
		activeSideCells = decoded.sideCells();
		lastRequestedByTile.remove(key);

		if (existing != null) {
			existing.tile = decoded;
			existing.columnData = columnData;
			existing.bakedPixels = baked;
			existing.refY = refY;
			existing.receivedAtMs = nowMs;
			existing.stale = false;
		} else {
			CachedTile created = new CachedTile(
				decoded, columnData, baked, refY, tileTextureId(key, "tile"), tileTextureId(key, "ground")
			);
			created.receivedAtMs = nowMs;
			tiles.put(key, created);
			evictExcess();
		}
		return true;
	}

	/**
	 * Uploads or refreshes the GPU texture for {@code key} on the Minecraft render thread ONLY when
	 * the cached tile revision is newer than the last uploaded revision.
	 */
	public Identifier ensureTileTexture(TileKey key) {
		Objects.requireNonNull(key, "key");
		flushPendingReleases();
		CachedTile entry = tiles.get(key);
		if (entry == null) {
			return null;
		}
		if (entry.uploadedRevision != entry.tile.revision()) {
			if (!uploadTileTexture(entry.textureId, entry.tile.sideCells(), entry.bakedPixels)) {
				return null;
			}
			entry.uploadedRevision = entry.tile.revision();
		}
		return entry.textureId;
	}

	/**
	 * Uploads or refreshes the flat NW-hillshaded ground layer texture (without 20 deg pre-baked lift)
	 * used beneath live 3D extruded prisms on the tilted artillery map.
	 */
	public Identifier ensureGroundTexture(TileKey key) {
		Objects.requireNonNull(key, "key");
		flushPendingReleases();
		CachedTile entry = tiles.get(key);
		if (entry == null) {
			return null;
		}
		if (entry.uploadedGroundRevision != entry.tile.revision()) {
			if (!uploadTileTexture(entry.groundTextureId, entry.tile.sideCells(), entry.columnData.shadedTopArgb())) {
				return null;
			}
			entry.uploadedGroundRevision = entry.tile.revision();
		}
		return entry.groundTextureId;
	}

	private static boolean uploadTileTexture(Identifier id, int side, int[] pixels) {
		Minecraft mc = Minecraft.getInstance();
		if (mc == null) {
			return false;
		}
		TextureManager manager = mc.getTextureManager();
		GpuSampler nearest = RenderSystem.getSamplerCache().getClampToEdge(FilterMode.NEAREST);
		try (NativeImage img = new NativeImage(Format.RGBA, side, side, true)) {
			for (int y = 0; y < side; y++) {
				int row = y * side;
				for (int x = 0; x < side; x++) {
					img.setPixel(x, y, pixels[row + x]);
				}
			}
			manager.register(id, TextureResources.from2dImage(id::toString, img, nearest));
		}
		return true;
	}

	/**
	 * Queries cached tiles along the firing line {@code (x0, z0) -> (x1, z1)} for the live Elevation Slice
	 * profile, defaulting any unloaded cell to {@link #DEFAULT_UNLOADED_Y} ({@code -60}).
	 */
	public float[] sampleElevationSlice(double x0, double z0, double x1, double z1, int samples) {
		if (samples <= 0) {
			return new float[0];
		}
		float[] out = new float[samples];
		if (samples == 1 || !Double.isFinite(x0) || !Double.isFinite(z0)
			|| !Double.isFinite(x1) || !Double.isFinite(z1)) {
			out[0] = sampleTopY(x0, z0);
			for (int i = 1; i < samples; i++) {
				out[i] = out[0];
			}
			return out;
		}
		double inv = 1.0 / (samples - 1);
		for (int i = 0; i < samples; i++) {
			double t = i * inv;
			double wx = x0 + (x1 - x0) * t;
			double wz = z0 + (z1 - z0) * t;
			out[i] = sampleTopY(wx, wz);
		}
		return out;
	}

	/**
	 * Returns {@code [worldX, topY, worldZ]} at the exact column covering {@code (worldX, worldZ)},
	 * falling back to {@code -60.0} when the tile is not loaded.
	 */
	public double[] pickWorldPosition(double worldX, double worldZ) {
		double wx = Double.isFinite(worldX) ? worldX : 0.0;
		double wz = Double.isFinite(worldZ) ? worldZ : 0.0;
		return new double[] {wx, sampleTopY(wx, wz), wz};
	}

	/**
	 * Oblique-aware terrain pick for {@code 20 deg} tilted satellite map clicks: searches south along the
	 * projected column so clicking on an elevated roof selects the roof rather than the ground behind it.
	 */
	public double[] pickObliqueWorldPosition(double worldX, double worldZ) {
		double wx = Double.isFinite(worldX) ? worldX : 0.0;
		double wz = Double.isFinite(worldZ) ? worldZ : 0.0;
		CachedTile bestEntry = null;
		double bestY = Double.NEGATIVE_INFINITY;
		double bestZ = wz;
		int maxProbeM = MAX_OBLIQUE_LIFT_PX * Math.max(1, activeStepBlocks);
		int stepM = Math.max(1, activeStepBlocks);
		for (int dz = 0; dz <= maxProbeM; dz += stepM) {
			double probeZ = wz + dz;
			CachedTile entry = findContainingEntry(wx, probeZ);
			if (entry == null) {
				continue;
			}
			short y = sampleCellY(entry.tile, wx, probeZ);
			double liftMeters = Math.max(0.0, (y - entry.refY) * OBLIQUE_SIN);
			if (dz == 0 || liftMeters >= dz - 0.5) {
				if (y > bestY) {
					bestY = y;
					bestZ = probeZ;
					bestEntry = entry;
				}
			}
		}
		if (bestEntry == null) {
			return new double[] {wx, DEFAULT_UNLOADED_Y, wz};
		}
		return new double[] {wx, bestY, bestZ};
	}

	/**
	 * Builds a rate-limited list of missing or stale tile requests covering the visible viewport,
	 * strictly capped at {@link Sector0Limits#MAX_MAP_TILE_REQUESTS} ({@code 16}) with a minimum
	 * {@value #REQUEST_COOLDOWN_MS} ms cooldown between batches.
	 */
	public List<MapTileRequestEntry> buildMissingOrStaleRequests(
		double centerX,
		double centerZ,
		double viewRadiusM,
		int stepBlocks,
		long nowMs
	) {
		if (!Double.isFinite(centerX) || !Double.isFinite(centerZ)) {
			return List.of();
		}
		if (lastRequestBatchMs != Long.MIN_VALUE && nowMs >= lastRequestBatchMs
			&& (nowMs - lastRequestBatchMs) < REQUEST_COOLDOWN_MS) {
			return List.of();
		}
		int safeStep = Math.clamp(stepBlocks, 1, 16);
		int span = DEFAULT_SIDE_CELLS * safeStep;
		double safeRadius = Double.isFinite(viewRadiusM) && viewRadiusM > 0.0 ? viewRadiusM : span;

		int minTx = Math.floorDiv((int) Math.floor(centerX - safeRadius), span);
		int maxTx = Math.floorDiv((int) Math.floor(centerX + safeRadius), span);
		int minTz = Math.floorDiv((int) Math.floor(centerZ - safeRadius), span);
		int maxTz = Math.floorDiv((int) Math.floor(centerZ + safeRadius), span);

		// Guard extreme zoom-out / huge view radii against scanning millions of tiles.
		int centerTx = Math.floorDiv((int) Math.floor(centerX), span);
		int centerTz = Math.floorDiv((int) Math.floor(centerZ), span);
		minTx = Math.max(minTx, centerTx - 12);
		maxTx = Math.min(maxTx, centerTx + 12);
		minTz = Math.max(minTz, centerTz - 12);
		maxTz = Math.min(maxTz, centerTz + 12);

		record Candidate(TileKey key, int knownRevision, double distSq) {
		}
		List<Candidate> candidates = new ArrayList<>();
		for (int tz = minTz; tz <= maxTz; tz++) {
			double tileCenterZ = (tz + 0.5) * span;
			double dz = tileCenterZ - centerZ;
			for (int tx = minTx; tx <= maxTx; tx++) {
				TileKey key = new TileKey(tx, tz);
				CachedTile cached = tiles.get(key);
				int knownRev;
				if (cached != null) {
					if (cached.receivedAtMs < 0L) {
						cached.receivedAtMs = nowMs;
					}
					boolean expired = nowMs >= cached.receivedAtMs
						&& (nowMs - cached.receivedAtMs) >= STALE_REFRESH_MS;
					if (!cached.stale && !expired) {
						continue;
					}
					knownRev = cached.tile.revision();
				} else {
					knownRev = 0;
				}
				Long lastReq = lastRequestedByTile.get(key);
				if (lastReq != null && nowMs >= lastReq && (nowMs - lastReq) < INFLIGHT_RETRY_MS) {
					continue;
				}
				double tileCenterX = (tx + 0.5) * span;
				double dx = tileCenterX - centerX;
				candidates.add(new Candidate(key, knownRev, dx * dx + dz * dz));
			}
		}

		if (candidates.isEmpty()) {
			return List.of();
		}
		candidates.sort(Comparator.comparingDouble(Candidate::distSq));
		int limit = Math.min(candidates.size(), Sector0Limits.MAX_MAP_TILE_REQUESTS);
		List<MapTileRequestEntry> result = new ArrayList<>(limit);
		for (int i = 0; i < limit; i++) {
			Candidate c = candidates.get(i);
			result.add(new MapTileRequestEntry(c.key().tileX(), c.key().tileZ(), c.knownRevision()));
			lastRequestedByTile.put(c.key(), nowMs);
		}
		lastRequestBatchMs = nowMs;
		return result;
	}

	/**
	 * Pure static zlib inflater with strict uncompressed size cap ({@code sideCells * sideCells * 9},
	 * max {@value #MAX_UNCOMPRESSED_BYTES} bytes) to prevent zip-bomb memory exhaustion.
	 */
	public static byte[] inflatePayload(byte[] zlibPayload, int sideCells) {
		Objects.requireNonNull(zlibPayload, "zlibPayload");
		if (sideCells < 1 || sideCells > MAX_SIDE_CELLS) {
			throw new IllegalArgumentException("invalid sideCells: " + sideCells);
		}
		int expected = sideCells * sideCells * BYTES_PER_CELL;
		if (expected > MAX_UNCOMPRESSED_BYTES) {
			throw new IllegalArgumentException("expected uncompressed bytes exceed cap: " + expected);
		}
		byte[] out = new byte[expected];
		byte[] probe = new byte[1];
		Inflater inflater = new Inflater();
		try {
			inflater.setInput(zlibPayload);
			int offset = 0;
			while (offset < expected && !inflater.finished()) {
				int n = inflater.inflate(out, offset, expected - offset);
				if (n == 0) {
					if (inflater.needsDictionary() || inflater.needsInput()) {
						break;
					}
				} else {
					offset += n;
				}
			}
			if (offset != expected) {
				throw new IllegalArgumentException(
					"unexpected map tile uncompressed length: got " + offset + ", expected " + expected
				);
			}
			// Verify the stream finishes here with zero trailing uncompressed bytes (zip-bomb guard).
			while (!inflater.finished()) {
				int extra = inflater.inflate(probe);
				if (extra > 0) {
					throw new IllegalArgumentException(
						"map tile payload exceeds maximum uncompressed size (" + expected + " bytes)"
					);
				}
				if (inflater.needsDictionary() || inflater.needsInput()) {
					throw new IllegalArgumentException("truncated zlib trailer in map tile payload");
				}
			}
			return out;
		} catch (DataFormatException ex) {
			throw new IllegalArgumentException("corrupt zlib map tile payload", ex);
		} finally {
			inflater.end();
		}
	}

	/**
	 * Decodes a wire {@link MapTileChunk} into unpacked typed height, color, and flag arrays.
	 */
	public static DecodedTile decodeChunk(MapTileChunk chunk) {
		Objects.requireNonNull(chunk, "chunk");
		int side = chunk.sideCells();
		byte[] raw = inflatePayload(chunk.zlibPayload(), side);
		int count = side * side;
		short[] topY = new short[count];
		int[] topRgb24 = new int[count];
		int[] sideRgb24 = new int[count];
		byte[] surfaceFlags = new byte[count];
		for (int i = 0; i < count; i++) {
			int off = i * BYTES_PER_CELL;
			topY[i] = (short) (((raw[off] & 0xFF) << 8) | (raw[off + 1] & 0xFF));
			topRgb24[i] = ((raw[off + 2] & 0xFF) << 16)
				| ((raw[off + 3] & 0xFF) << 8)
				| (raw[off + 4] & 0xFF);
			sideRgb24[i] = ((raw[off + 5] & 0xFF) << 16)
				| ((raw[off + 6] & 0xFF) << 8)
				| (raw[off + 7] & 0xFF);
			surfaceFlags[i] = raw[off + 8];
		}
		return new DecodedTile(
			chunk.tileX(), chunk.tileZ(), chunk.revision(), chunk.stepBlocks(), side,
			topY, topRgb24, sideRgb24, surfaceFlags
		);
	}

	/**
	 * Headless pure pixel baker producing {@code sideCells x sideCells} ARGB pixels in {@code 20 deg}
	 * oblique top-down satellite projection with south-facing facades, NW hillshading, 14-step cast shadows,
	 * topographic elevation contours, and crater/road contrast.
	 */
	public static int[] bakeObliqueTilePixels(DecodedTile tile) {
		Objects.requireNonNull(tile, "tile");
		return bakeObliqueTilePixels(tile, computeReferenceGroundY(tile.topY()));
	}

	private static int[] bakeObliqueTilePixels(DecodedTile tile, short refY) {
		return bakeObliqueFromShadedTop(tile, refY, computeShadedTop(tile));
	}

	private static int[] computeShadedTop(DecodedTile tile) {
		int side = tile.sideCells();
		int stepBlocks = tile.stepBlocks();
		short[] topY = tile.topY();
		int[] topRgb = tile.topRgb24();
		byte[] flags = tile.surfaceFlags();

		int count = side * side;
		int[] shadedTop = new int[count];

		// Pass 1: NW hillshading, 14-step cast shadows, contour lines, surface-flag & military grading.
		for (int iz = 0; iz < side; iz++) {
			int row = iz * side;
			int rowUp = Math.max(0, iz - 1) * side;
			int rowDown = Math.min(side - 1, iz + 1) * side;
			for (int ix = 0; ix < side; ix++) {
				int idx = row + ix;
				int y = topY[idx];
				int yL = topY[row + Math.max(0, ix - 1)];
				int yR = topY[row + Math.min(side - 1, ix + 1)];
				int yU = topY[rowUp + ix];
				int yD = topY[rowDown + ix];

				double nx = yL - yR;
				double ny = 2.0 * stepBlocks;
				double nz = yU - yD;
				double nLen = Math.sqrt(nx * nx + ny * ny + nz * nz);
				double ndotl = nLen > 1e-6
					? Math.max(0.0, (nx * SUN_X + ny * SUN_Y + nz * SUN_Z) / nLen)
					: SUN_Y;
				double light = Math.clamp(0.62 + 0.48 * ndotl, 0.55, 1.12);

				// Cast shadow stepping up to 14 cells toward the NW sun.
				boolean inShadow = false;
				for (int k = 1; k <= MAX_SHADOW_STEPS; k++) {
					int sx = (int) Math.round(ix + SUN_STEP_X * k);
					int sz = (int) Math.round(iz + SUN_STEP_Z * k);
					if (sx < 0 || sx >= side || sz < 0 || sz >= side) {
						break;
					}
					double rayY = y + k * stepBlocks * SUN_SLOPE_PER_BLOCK;
					if (topY[sz * side + sx] > rayY + 0.35) {
						inShadow = true;
						break;
					}
				}
				if (inShadow) {
					light *= 0.72;
				}

				int f = flags[idx] & 0xFF;
				int rgb = topRgb[idx];
				if ((f & SURFACE_FLAG_WATER) != 0) {
					light *= 0.92;
				}
				if ((f & SURFACE_FLAG_ROAD_OR_CONCRETE) != 0) {
					light *= 1.07;
				}
				if ((f & SURFACE_FLAG_CRATER_SCORCH) != 0) {
					light *= 0.52;
					rgb = blendRgb(rgb, 0x1A1816, 0.28);
				}

				int graded = gradeMilitaryColor(rgb, light);

				// Subtle elevation contour lines every 8 blocks on gentle terrain slopes (skip vertical walls).
				int band = Math.floorDiv(y, 8);
				boolean contour = false;
				if (ix + 1 < side) {
					int yEast = topY[row + ix + 1];
					if (Math.floorDiv(yEast, 8) != band && Math.abs(y - yEast) <= 3) {
						contour = true;
					}
				}
				if (!contour && iz + 1 < side) {
					int ySouth = topY[rowDown + ix];
					if (Math.floorDiv(ySouth, 8) != band && Math.abs(y - ySouth) <= 3) {
						contour = true;
					}
				}
				if (contour) {
					graded = blendRgb(graded, 0x141C20, 0.16);
				}

				shadedTop[idx] = 0xFF000000 | graded;
			}
		}
		return shadedTop;
	}

	private static int[] computeShadedSide(DecodedTile tile) {
		int[] sideRgb = tile.sideRgb24();
		byte[] flags = tile.surfaceFlags();
		int[] out = new int[sideRgb.length];
		for (int i = 0; i < sideRgb.length; i++) {
			int rgb = sideRgb[i];
			if ((flags[i] & SURFACE_FLAG_CRATER_SCORCH) != 0) {
				rgb = blendRgb(rgb, 0x1A1816, 0.30);
			}
			out[i] = 0xFF000000 | gradeMilitaryColor(rgb, 0.74);
		}
		return out;
	}

	private static int[] bakeObliqueFromShadedTop(DecodedTile tile, short refY, int[] shadedTop) {
		int side = tile.sideCells();
		int stepBlocks = tile.stepBlocks();
		short[] topY = tile.topY();
		int[] sideRgb = tile.sideRgb24();
		byte[] flags = tile.surfaceFlags();

		// Pass 2: Back-to-front (north -Z -> south +Z) 20 deg oblique relief & south-facing building facades.
		int[] out = shadedTop.clone();
		for (int iz = 0; iz < side; iz++) {
			int row = iz * side;
			for (int ix = 0; ix < side; ix++) {
				int idx = row + ix;
				int y = topY[idx];
				int southY = (iz + 1 < side) ? topY[(iz + 1) * side + ix] : y;
				int dh = y - southY;

				double rawLift = (y - refY) * OBLIQUE_SIN / stepBlocks;
				int lift = rawLift >= 0.30
					? Math.clamp((int) Math.ceil(rawLift), 1, MAX_OBLIQUE_LIFT_PX)
					: 0;
				if (lift == 0 && dh <= 0) {
					out[idx] = shadedTop[idx];
					continue;
				}

				int roofPy = Math.max(0, iz - lift);
				int facadeBottomPy = iz;
				if (facadeBottomPy > roofPy) {
					int facadeSpan = facadeBottomPy - roofPy;
					int wallRgb = sideRgb[idx];
					if ((flags[idx] & SURFACE_FLAG_CRATER_SCORCH) != 0) {
						wallRgb = blendRgb(wallRgb, 0x1A1816, 0.30);
					}
					for (int py = roofPy + 1; py <= facadeBottomPy; py++) {
						double aoT = (double) (py - roofPy) / facadeSpan;
						// Vertical facade shaded 0.72 at roofline down to 0.62 ambient occlusion at wall base.
						double wallShade = 0.72 - 0.10 * aoT;
						out[py * side + ix] = 0xFF000000 | gradeMilitaryColor(wallRgb, wallShade);
					}
				}
				out[roofPy * side + ix] = shadedTop[idx];
			}
		}

		return out;
	}

	public void clear() {
		releaseAllUploadedTextures();
		tiles.clear();
		lastRequestedByTile.clear();
		lastRequestBatchMs = Long.MIN_VALUE;
	}

	@Override
	public void close() {
		clear();
	}

	private float sampleTopY(double worldX, double worldZ) {
		if (!Double.isFinite(worldX) || !Double.isFinite(worldZ)) {
			return DEFAULT_UNLOADED_Y;
		}
		CachedTile entry = findContainingEntry(worldX, worldZ);
		return entry == null ? DEFAULT_UNLOADED_Y : sampleCellY(entry.tile, worldX, worldZ);
	}

	private CachedTile findContainingEntry(double worldX, double worldZ) {
		int fastSpan = activeSideCells * activeStepBlocks;
		int tx = Math.floorDiv((int) Math.floor(worldX), fastSpan);
		int tz = Math.floorDiv((int) Math.floor(worldZ), fastSpan);
		CachedTile direct = tiles.get(new TileKey(tx, tz));
		if (direct != null && containsWorld(direct.tile, worldX, worldZ)) {
			return direct;
		}
		CachedTile best = null;
		for (CachedTile entry : tiles.values()) {
			if (containsWorld(entry.tile, worldX, worldZ)) {
				if (best == null || entry.tile.stepBlocks() < best.tile.stepBlocks()) {
					best = entry;
				}
			}
		}
		return best;
	}

	private static boolean containsWorld(DecodedTile tile, double worldX, double worldZ) {
		int ox = tile.worldOriginX();
		int oz = tile.worldOriginZ();
		int span = tile.spanBlocks();
		return worldX >= ox && worldX < ox + span && worldZ >= oz && worldZ < oz + span;
	}

	private static short sampleCellY(DecodedTile tile, double worldX, double worldZ) {
		int ix = Math.clamp(
			Math.floorDiv((int) Math.floor(worldX) - tile.worldOriginX(), tile.stepBlocks()),
			0, tile.sideCells() - 1
		);
		int iz = Math.clamp(
			Math.floorDiv((int) Math.floor(worldZ) - tile.worldOriginZ(), tile.stepBlocks()),
			0, tile.sideCells() - 1
		);
		return tile.topYAt(ix, iz);
	}

	private void evictExcess() {
		if (tiles.size() <= maxTiles) {
			return;
		}
		Iterator<Map.Entry<TileKey, CachedTile>> it = tiles.entrySet().iterator();
		while (tiles.size() > maxTiles && it.hasNext()) {
			Map.Entry<TileKey, CachedTile> eldest = it.next();
			CachedTile evicted = eldest.getValue();
			if (evicted.uploadedRevision >= 0) {
				pendingTextureReleases.addLast(evicted.textureId);
			}
			if (evicted.uploadedGroundRevision >= 0) {
				pendingTextureReleases.addLast(evicted.groundTextureId);
			}
			it.remove();
		}
	}

	private void flushPendingReleases() {
		if (pendingTextureReleases.isEmpty()) {
			return;
		}
		TextureManager manager = tryTextureManager();
		if (manager == null) {
			pendingTextureReleases.clear();
			return;
		}
		while (!pendingTextureReleases.isEmpty()) {
			manager.release(pendingTextureReleases.pollFirst());
		}
	}

	private void releaseAllUploadedTextures() {
		TextureManager manager = tryTextureManager();
		if (manager != null) {
			while (!pendingTextureReleases.isEmpty()) {
				manager.release(pendingTextureReleases.pollFirst());
			}
			for (CachedTile entry : tiles.values()) {
				if (entry.uploadedRevision >= 0) {
					manager.release(entry.textureId);
					entry.uploadedRevision = -1;
				}
				if (entry.uploadedGroundRevision >= 0) {
					manager.release(entry.groundTextureId);
					entry.uploadedGroundRevision = -1;
				}
			}
		} else {
			pendingTextureReleases.clear();
		}
	}

	private static TextureManager tryTextureManager() {
		try {
			Minecraft mc = Minecraft.getInstance();
			return mc == null ? null : mc.getTextureManager();
		} catch (Throwable ignored) {
			// Headless JUnit test environment has no Minecraft client singleton.
			return null;
		}
	}

	private static Identifier tileTextureId(TileKey key, String kind) {
		String xs = key.tileX() < 0 ? "n" + (-(long) key.tileX()) : Integer.toString(key.tileX());
		String zs = key.tileZ() < 0 ? "n" + (-(long) key.tileZ()) : Integer.toString(key.tileZ());
		return Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "map/" + kind + "_" + xs + "_" + zs);
	}

	private static short computeReferenceGroundY(short[] topY) {
		short[] sorted = topY.clone();
		Arrays.sort(sorted);
		return sorted[sorted.length / 4];
	}

	private static int gradeMilitaryColor(int rgb24, double shade) {
		double r = ((rgb24 >>> 16) & 0xFF) * shade;
		double g = ((rgb24 >>> 8) & 0xFF) * shade;
		double b = (rgb24 & 0xFF) * shade;
		// Military color grading: -18% saturation and +8% contrast so tactical overlays pop on any biome.
		double luma = 0.299 * r + 0.587 * g + 0.114 * b;
		r = luma + (r - luma) * 0.82;
		g = luma + (g - luma) * 0.82;
		b = luma + (b - luma) * 0.82;
		int ri = Math.clamp((int) Math.round(128.0 + (r - 128.0) * 1.08), 0, 255);
		int gi = Math.clamp((int) Math.round(128.0 + (g - 128.0) * 1.08), 0, 255);
		int bi = Math.clamp((int) Math.round(128.0 + (b - 128.0) * 1.08), 0, 255);
		return (ri << 16) | (gi << 8) | bi;
	}

	private static int blendRgb(int baseRgb, int overlayRgb, double alpha) {
		double inv = 1.0 - alpha;
		int r = Math.clamp((int) Math.round(((baseRgb >>> 16) & 0xFF) * inv + ((overlayRgb >>> 16) & 0xFF) * alpha), 0, 255);
		int g = Math.clamp((int) Math.round(((baseRgb >>> 8) & 0xFF) * inv + ((overlayRgb >>> 8) & 0xFF) * alpha), 0, 255);
		int b = Math.clamp((int) Math.round((baseRgb & 0xFF) * inv + (overlayRgb & 0xFF) * alpha), 0, 255);
		return (r << 16) | (g << 8) | b;
	}
}
