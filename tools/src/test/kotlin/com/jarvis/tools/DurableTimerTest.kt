package com.jarvis.tools

import android.app.AlarmManager
import android.content.Context
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowSystemClock
import java.time.Duration

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [29])
class DurableTimerTest {
    private val context: Context get() = RuntimeEnvironment.getApplication()
    @Before fun clear() { DurableTimer.cancel(context) }
    @After fun cleanup() { DurableTimer.cancel(context) }

    @Test fun `system alarm and persisted deadline survive reconstruction`() {
        val started = DurableTimer.change(context, null, 60)
        ShadowSystemClock.advanceBy(Duration.ofSeconds(15))
        val recreated = android.content.ContextWrapper(context)
        assertEquals(45000, DurableTimer.remaining(recreated))
        assertEquals(started.id, DurableTimer.active(recreated)?.id)
        assertEquals(1, shadowOf(recreated.getSystemService(AlarmManager::class.java)).scheduledAlarms.size)
        DurableTimer.rearm(context)
        assertEquals(started.endElapsed, DurableTimer.active(context)?.endElapsed)
        assertEquals(1, shadowOf(context.getSystemService(AlarmManager::class.java)).scheduledAlarms.size)
    }
    @Test fun `move and cancel invalidate every previous alarm token`() {
        val old = DurableTimer.change(context, null, 60)
        val extended = DurableTimer.change(context, "add", 300)
        assertNotEquals(old.id, extended.id)
        assertEquals(old.endElapsed + 300000, extended.endElapsed)
        assertFalse(DurableTimer.claim(context, old.id))
        assertEquals(1, shadowOf(context.getSystemService(AlarmManager::class.java)).scheduledAlarms.size)
        DurableTimer.cancel(context)
        assertFalse(DurableTimer.claim(context, extended.id))
        assertEquals(0, shadowOf(context.getSystemService(AlarmManager::class.java)).scheduledAlarms.size)
    }
    @Test fun `deadline may be claimed once even with duplicated broadcasts`() {
        val timer = DurableTimer.change(context, null, 2)
        assertFalse(DurableTimer.claim(context, timer.id))
        ShadowSystemClock.advanceBy(Duration.ofSeconds(3))
        assertTrue(DurableTimer.claim(context, timer.id))
        assertFalse(DurableTimer.claim(context, timer.id))
        assertTrue(DurableTimer.validSignal(context, timer.id))
        DurableTimer.rearm(context)
        assertNull(DurableTimer.active(context))
    }
    @Test fun `correction uses original start and retains only new alarm`() {
        val timer = DurableTimer.change(context, null, 720)
        ShadowSystemClock.advanceBy(Duration.ofSeconds(30))
        val corrected = DurableTimer.change(context, "correct", 2400)
        assertEquals(timer.started + 2_400_000, corrected.endElapsed)
        assertEquals(2_370_000, DurableTimer.remaining(context))
        assertFalse(DurableTimer.claim(context, timer.id))
        assertEquals(1, shadowOf(context.getSystemService(AlarmManager::class.java)).scheduledAlarms.size)
    }
    @Test fun `receiver starts signal service once and rejects an obsolete broadcast`() {
        val old = DurableTimer.change(context, null, 2)
        val current = DurableTimer.change(context, "add", 60)
        ShadowSystemClock.advanceBy(Duration.ofSeconds(63))
        val receiver = TimerSignalReceiver()
        val app = shadowOf(RuntimeEnvironment.getApplication() as android.app.Application)
        fun deliver(id: String) = receiver.onReceive(context, android.content.Intent("com.jarvis.TIMER_SIGNAL").putExtra("token", id))
        deliver(old.id)
        assertNull(app.nextStartedService)
        deliver(current.id)
        val service = app.nextStartedService
        assertEquals(TimerSignalService::class.java.name, service.component?.className)
        assertEquals(current.id, service.getStringExtra("token"))
        deliver(current.id)
        assertNull(app.nextStartedService)
    }
}
