package com.jarvis.tools

import android.content.Context
import android.media.AudioManager
import android.os.Looper
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.LooperMode
import java.time.Duration

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [29])
@LooperMode(LooperMode.Mode.PAUSED)
class MediaDuckTest {
    private val context: Context get() = RuntimeEnvironment.getApplication()
    private val audio get() = context.getSystemService(AudioManager::class.java)
    private fun volume() = audio.getStreamVolume(AudioManager.STREAM_MUSIC)
    private fun settle() = shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(4))

    @Before fun setup() {
        MediaDuck.resetForTests()
        audio.mode = AudioManager.MODE_NORMAL
        shadowOf(audio).setStreamMaxVolume(15)
        audio.setStreamVolume(AudioManager.STREAM_MUSIC, 6, 0)
    }
    @After fun cleanup() { MediaDuck.resetForTests(); settle() }

    @Test fun `repeated ordinary sessions and silence leave media volume untouched`() {
        for (music in listOf(false, true)) {
            shadowOf(audio).setIsMusicActive(music)
            repeat(5) {
                MediaDuck.onWake(context)
                assertEquals(6, volume())
                MediaDuck.onSpeaking(context)
                assertEquals(6, volume())
                MediaDuck.onAssistantIdle(context)
                settle()
                assertEquals(6, volume())
                assertNotNull(shadowOf(audio).lastAbandonedAudioFocusRequest)
            }
        }
        MediaDuck.onWake(context)
        MediaDuck.onAssistantIdle(context)
        assertTrue(MediaDuck.debugState(context).contains("focus=false"))
    }

    @Test fun `manual adjustment and explicit mute survive session completion`() {
        MediaDuck.onWake(context)
        audio.setStreamVolume(AudioManager.STREAM_MUSIC, 4, 0)
        MediaDuck.onSpeaking(context)
        MediaDuck.onAssistantIdle(context)
        assertEquals(4, volume())
        MediaDuck.onWake(context)
        assertEquals(0, MediaDuck.applyVolumeSet(context, 0.0))
        MediaDuck.onAssistantIdle(context)
        settle()
        assertEquals(0, volume())
        assertEquals(4, MediaDuck.restoreMutedVolume(context))
    }

    @Test fun `watch volume commands accumulate and commit after SCO before focus is released`() {
        MediaDuck.onWake(context)
        MediaDuck.beginCommunication(context)
        audio.mode = AudioManager.MODE_IN_COMMUNICATION
        audio.isBluetoothScoOn = true
        assertEquals(7, MediaDuck.applyVolumeStep(context, AudioManager.ADJUST_RAISE, 1))
        assertEquals(8, MediaDuck.applyVolumeStep(context, AudioManager.ADJUST_RAISE, 1))
        assertEquals(6, volume())
        MediaDuck.endCommunication()
        MediaDuck.onAssistantIdle(context)
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(500))
        assertTrue(MediaDuck.debugState(context).contains("focus=true"))
        audio.isBluetoothScoOn = false
        audio.mode = AudioManager.MODE_NORMAL
        settle()
        assertEquals(8, volume())
        assertTrue(MediaDuck.debugState(context).contains("focus=false"))
    }

    @Test fun `deferred watch command never overrides a newer manual adjustment`() {
        MediaDuck.beginCommunication(context)
        MediaDuck.applyVolumeSet(context, 80.0)
        MediaDuck.endCommunication()
        audio.setStreamVolume(AudioManager.STREAM_MUSIC, 3, 0)
        settle()
        assertEquals(3, volume())
    }

    @Test fun `stale pause callbacks cannot pause a subsequent play command`() {
        MediaDuck.onWake(context)
        MediaDuck.markPauseCommand(context)
        MediaDuck.onAssistantIdle(context)
        shadowOf(audio).clearDispatchedMediaKeyEvents()
        MediaDuck.markPlayCommand()
        settle()
        assertTrue(shadowOf(audio).dispatchedMediaKeyEvents.isEmpty())
    }

    @Test fun `failed focus request does not mute media or leak an owned request`() {
        shadowOf(audio).setNextFocusRequestResponse(AudioManager.AUDIOFOCUS_REQUEST_FAILED)
        MediaDuck.onWake(context)
        MediaDuck.onSpeaking(context)
        MediaDuck.onAssistantIdle(context)
        settle()
        assertEquals(6, volume())
        assertTrue(MediaDuck.debugState(context).contains("focus=false"))
    }

    @Test fun `SCO timeout releases focus without writing a volume on a call route`() {
        MediaDuck.onWake(context)
        MediaDuck.beginCommunication(context)
        audio.mode = AudioManager.MODE_IN_COMMUNICATION
        audio.isBluetoothScoOn = true
        MediaDuck.applyVolumeSet(context, 80.0)
        MediaDuck.endCommunication()
        MediaDuck.onAssistantIdle(context)
        settle()
        assertEquals(6, volume())
        assertTrue(MediaDuck.debugState(context).contains("focus=false"))
    }
}
