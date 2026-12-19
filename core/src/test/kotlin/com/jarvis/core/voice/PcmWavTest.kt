package com.jarvis.core.voice

import java.nio.ByteBuffer
import java.nio.ByteOrder
import org.junit.Assert.*
import org.junit.Test

class PcmWavTest {
    private fun wav(rate: Int, channels: Int = 1): ByteArray = ByteBuffer.allocate(52).order(ByteOrder.LITTLE_ENDIAN).apply {
        put("RIFF".toByteArray()); putInt(44); put("WAVEfmt ".toByteArray()); putInt(16)
        putShort(1); putShort(channels.toShort()); putInt(rate); putInt(rate * channels * 2)
        putShort((channels * 2).toShort()); putShort(16); put("data".toByteArray()); putInt(8)
        putShort(16384); putShort(-16384); putShort(32767); putShort(0)
    }.array()

    @Test fun sileroWavePreservesItsActualRateAndPcm() {
        val audio = PcmWav.decode(wav(24000))
        assertEquals(24000, audio.sampleRateHz)
        assertEquals(4, audio.samples.size)
        assertEquals(0.5f, audio.samples[0], 0.00001f)
        assertEquals(-0.5f, audio.samples[1], 0.00001f)
    }

    @Test fun stereoIsMixedToMono() {
        val audio = PcmWav.decode(wav(44100, 2))
        assertEquals(2, audio.samples.size)
        assertEquals(0f, audio.samples[0], 0.00001f)
    }

    @Test fun badOrTruncatedAudioIsRejectedBeforePlayback() {
        for (bytes in listOf(ByteArray(50), wav(24000).copyOf(49))) {
            try { PcmWav.decode(bytes); fail("must reject invalid WAV") } catch (_: IllegalArgumentException) { }
        }
    }
}
