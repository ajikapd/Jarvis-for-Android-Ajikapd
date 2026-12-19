package com.jarvis.tools

import org.junit.Assert.*
import org.junit.Test

class MediaDuckLogicTest {
    @Test fun `repeated sessions clear pause hold without keeping an old volume`() {
        var state = MediaDuckLogic.State()
        repeat(20) {
            state = MediaDuckLogic.onWake(state)
            assertTrue(state.active)
            assertFalse(state.holdForPause)
            val idle = MediaDuckLogic.onIdle(state.copy(holdForPause = true))
            assertTrue(idle.hadPauseHold)
            state = idle.state
            assertFalse(state.active)
            assertFalse(MediaDuckLogic.onIdle(state).hadPauseHold)
        }
    }

    @Test fun `explicit commands accumulate and clamp without integer overflow`() {
        var volume = 4
        for (expected in listOf(5, 6, 7)) {
            volume = MediaDuckLogic.applyStep(volume, 15, 1)
            assertEquals(expected, volume)
        }
        assertEquals(6, MediaDuckLogic.applyStep(volume, 15, -1))
        assertEquals(2, MediaDuckLogic.applyStep(0, 15, 2))
        assertEquals(15, MediaDuckLogic.applyStep(7, 15, Int.MAX_VALUE))
        assertEquals(0, MediaDuckLogic.applyStep(7, 15, Int.MIN_VALUE))
        assertEquals(7, MediaDuckLogic.applySet(50.0, 15))
        assertEquals(0, MediaDuckLogic.applySet(-10.0, 15))
        assertEquals(15, MediaDuckLogic.applySet(110.0, 15))
    }

    @Test fun `invalid percentage cannot silently mute media`() {
        for (value in listOf(Double.NaN, Double.NEGATIVE_INFINITY, Double.POSITIVE_INFINITY)) {
            assertThrows(IllegalArgumentException::class.java) { MediaDuckLogic.applySet(value, 15) }
        }
    }
}
