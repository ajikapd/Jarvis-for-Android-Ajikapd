package com.jarvis.core.voice

import java.nio.ByteBuffer
import java.nio.ByteOrder

/** PCM16 WAV от собственного Silero-сервера; частоту читаем из заголовка. */
object PcmWav {
    data class Audio(val samples: FloatArray, val sampleRateHz: Int)

    fun decode(bytes: ByteArray): Audio {
        require(bytes.size >= 12 && String(bytes, 0, 4, Charsets.US_ASCII) == "RIFF" &&
            String(bytes, 8, 4, Charsets.US_ASCII) == "WAVE") { "Not a WAV file" }
        val buffer = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        var rate = 0
        var channels = 0
        var bits = 0
        var format = 0
        var offset = 12
        var dataOffset = 0
        var dataSize = 0
        while (offset <= bytes.size - 8) {
            val id = String(bytes, offset, 4, Charsets.US_ASCII)
            val size = buffer.getInt(offset + 4).toLong() and 0xffffffffL
            val start = offset + 8
            require(size <= bytes.size - start) { "Truncated WAV chunk" }
            if (id == "fmt ") {
                require(size >= 16)
                format = buffer.getShort(start).toInt() and 0xffff
                channels = buffer.getShort(start + 2).toInt() and 0xffff
                rate = buffer.getInt(start + 4)
                bits = buffer.getShort(start + 14).toInt() and 0xffff
            } else if (id == "data") {
                dataOffset = start
                dataSize = size.toInt()
            }
            offset = (start.toLong() + size + (size and 1)).coerceAtMost(bytes.size.toLong()).toInt()
        }
        require(format == 1 && bits == 16 && channels in 1..2 && rate in 8_000..96_000 && dataSize > 0)
        require(dataSize % (2 * channels) == 0)
        val samples = FloatArray(dataSize / (2 * channels)) { frame ->
            var sum = 0f
            repeat(channels) { channel -> sum += buffer.getShort(dataOffset + (frame * channels + channel) * 2) / 32768f }
            sum / channels
        }
        return Audio(samples, rate)
    }
}
