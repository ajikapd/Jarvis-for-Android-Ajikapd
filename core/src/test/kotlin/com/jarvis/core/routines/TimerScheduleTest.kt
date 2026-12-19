package com.jarvis.core.routines

import org.junit.Assert.*
import org.junit.Test

class TimerScheduleTest {
    private val timer = TimerSchedule("one", 1000, 721000, 1_721_000, 7)
    @Test fun `recreated process uses same deadline and ignores clock changes in same boot`() {
        val recreated = timer.copy()
        assertEquals(600_000, recreated.remaining(121000, 88_000_000, 7))
        assertEquals(0, recreated.remaining(800000, 1, 7))
    }
    @Test fun `add extends remaining time but correction changes original duration`() {
        assertEquals(1_021_000, timer.add(300000, 121000, 1_121_000, 7).endElapsed)
        val corrected = timer.correct(2_400_000, 31000, 1_031_000, 7)
        assertEquals(2_401_000, corrected.endElapsed)
        assertEquals(2_370_000, corrected.remaining(31000, 1_031_000, 7))
        assertEquals(721000, timer.endElapsed)
    }
    @Test fun `after reboot wall time restores remaining duration`() {
        assertEquals(600000, timer.remaining(5, 1_121_000, 8))
    }
    @Test fun `fired timer cannot ring from reconstructed state`() { assertEquals(0, timer.copy(fired = true).remaining(1000, 1_001_000, 7)) }
    @Test fun `expired timer cannot be extended and late corrections are rejected`() {
        assertThrows(IllegalArgumentException::class.java) { timer.add(300000, 800000, 1_800_000, 7) }
        assertThrows(IllegalArgumentException::class.java) { timer.correct(2400000, 121000, 1_121_000, 7) }
        assertThrows(IllegalArgumentException::class.java) { timer.add(86_400_000, 1000, 1_001_000, 7) }
    }
}
