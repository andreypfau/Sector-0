package com.sector0.client.protocol;

import static org.junit.jupiter.api.Assertions.*;
import org.junit.jupiter.api.Test;

class PlayerFallCueTest {
	@Test
	void sameBytesAsRust() throws Exception {
		var cue = new Sector0Messages.PlayerFallCue(42, Sector0Messages.BodyZone.THORAX, 1, 128, 77, true);
		var wire = Sector0Codec.encodeServer(cue);
		assertArrayEquals(new byte[]{0, 2, 0x40, 0, 0, 0, 42, 1, 1, (byte)128, 77, 1}, wire);
		assertEquals(cue, Sector0Codec.decodeServer(wire));
		var hit = new Sector0Messages.PlayerImpactCue(42, 19, 258, Sector0Messages.BodyZone.LEFT_ARM, 2);
		var hitWire = Sector0Codec.encodeServer(hit);
		assertArrayEquals(new byte[]{0, 2, 0x41, 0, 0, 0, 42, 0, 0, 0, 19, 1, 2, 3, 2}, hitWire);
		assertEquals(hit, Sector0Codec.decodeServer(hitWire));
	}
}
