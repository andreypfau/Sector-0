package com.sector0.client.state;

import static org.junit.jupiter.api.Assertions.*;

import com.sector0.client.protocol.Sector0Messages.EnvironmentCloud;
import com.sector0.client.protocol.Sector0Messages.EnvironmentSnapshot;
import com.sector0.client.protocol.Sector0Messages.SmokeCloud;
import java.util.List;
import java.util.Optional;
import org.junit.jupiter.api.Test;

class EnvironmentJoinTest {
    @Test
    void appliesAgedSnapshotOnlyOnceAndRejectsLateFramesAcrossRejoin() {
        var world = new ClientWorldState();
        var event = new SmokeCloud(7, 0, new double[]{1,2,-3}, new float[]{0,0,0}, 3f, 10f, true);
        int gen = world.beginEnvironment();
        world.apply(event, 0);
        assertEquals(10f, world.smokeClouds().getFirst().remainingS());
        var first = new EnvironmentSnapshot(gen, -1, 123, List.of(new EnvironmentCloud(event, 50, Optional.empty())));
        assertTrue(world.applyEnvironment(first));
        assertEquals(7.5f, world.smokeClouds().getFirst().remainingS());
        world.apply(event, 10);
        assertEquals(7.5f, world.smokeClouds().getFirst().remainingS());
        assertFalse(world.applyEnvironment(first));
        assertTrue(world.applyEnvironment(new EnvironmentSnapshot(gen, 0, 123, List.of())));
        assertTrue(world.smokeClouds().isEmpty());
        assertFalse(world.applyEnvironment(first));
        int next = world.beginEnvironment();
        assertNotEquals(gen, next);
        assertFalse(world.applyEnvironment(first));
        assertTrue(world.applyEnvironment(new EnvironmentSnapshot(next, -1, 123, first.clouds())));
        world.clear();
        assertFalse(world.applyEnvironment(new EnvironmentSnapshot(next, 0, 123, first.clouds())));
        assertTrue(world.smokeClouds().isEmpty());
    }
}
