package com.jarvis.tts

import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTrack
import android.os.SystemClock
import kotlin.math.PI
import kotlin.math.min
import kotlin.math.sin

/**
 * Вывод аудио. [play] — одна непрерывная реплика (MODE_STATIC).
 * [playContinuous] — несколько PCM-блоков в один MODE_STREAM без пауз между ними.
 */
class TtsPlayer {

    /** Куда идёт голос и насколько громко. Меняется из настроек «Голос и слух». */
    object Output {
        /** true: поток «Медиа», громкость кнопками телефона; false: поток «Ассистент». */
        @Volatile var followMedia: Boolean = true

        /** Громкость голоса внутри потока, 0..1. */
        @Volatile var gain: Float = 1f

        fun attributes(): AudioAttributes = AudioAttributes.Builder()
            .setUsage(if (followMedia) AudioAttributes.USAGE_MEDIA else AudioAttributes.USAGE_ASSISTANT)
            .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
            .build()
    }

    @Volatile
    private var playing: AudioTrack? = null

    @Volatile
    private var stopRequested = false

    val isPlaying: Boolean get() = playing != null

    fun play(samples: FloatArray, sampleRate: Int) {
        if (samples.isEmpty()) return
        stop()
        val track = createStaticTrack(samples, sampleRate) ?: return
        stopRequested = false
        playing = track
        try {
            track.play()
            waitUntilDone(track, samples.size.toLong(), sampleRate)
            if (bluetooth(track)) waitForBluetoothTail(track)
        } finally {
            finishTrack(track)
        }
    }

    /**
     * Пишет последовательность float-PCM в один STREAM-трек (16-bit).
     * Без stop/start между блоками — речь не «рубцуется».
     */
    fun playContinuous(
        sampleRate: Int,
        onFirstWrite: (() -> Unit)? = null,
        blocks: Sequence<FloatArray>,
    ) {
        stop()
        val minBuf = AudioTrack.getMinBufferSize(
            sampleRate,
            AudioFormat.CHANNEL_OUT_MONO,
            AudioFormat.ENCODING_PCM_16BIT,
        ).let { if (it > 0) it else sampleRate * 2 }

        // ~1.5–2 с буфера, чтобы успеть синтезировать следующее предложение
        val bufSize = (minBuf * 8).coerceAtLeast(sampleRate * 4)

        val attr = Output.attributes()
        val format = AudioFormat.Builder()
            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
            .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
            .setSampleRate(sampleRate)
            .build()

        val track = AudioTrack(
            attr,
            format,
            bufSize,
            AudioTrack.MODE_STREAM,
            AudioManager.AUDIO_SESSION_ID_GENERATE,
        )
        if (track.state == AudioTrack.STATE_INITIALIZED) track.setVolume(Output.gain.coerceIn(0f, 1f))
        if (track.state != AudioTrack.STATE_INITIALIZED) {
            track.release()
            // Fallback: склеить всё и сыграть статикой
            val all = blocks.flatMap { it.asIterable() }.toList().toFloatArray()
            play(all, sampleRate)
            onFirstWrite?.invoke()
            return
        }

        stopRequested = false
        playing = track
        try {
            track.play()
            var first = true
            var frames = 0L
            val shortBuf = ShortArray(4096)

            for (block in blocks) {
                if (stopRequested || playing !== track) break
                if (block.isEmpty()) continue
                if (first) {
                    first = false
                    onFirstWrite?.invoke()
                }
                var offset = 0
                while (offset < block.size && !stopRequested && playing === track) {
                    val n = min(shortBuf.size, block.size - offset)
                    for (i in 0 until n) {
                        val v = block[offset + i].coerceIn(-1f, 1f)
                        shortBuf[i] = (v * 32767f).toInt().toShort()
                    }
                    var written = 0
                    while (written < n && !stopRequested && playing === track) {
                        val w = track.write(shortBuf, written, n - written, AudioTrack.WRITE_BLOCKING)
                        if (w <= 0) {
                            check(stopRequested || playing !== track) { "AudioTrack write failed: $w" }
                            break
                        }
                        written += w
                        frames += w
                    }
                    offset += written
                }
            }

            if (frames > 0 && !stopRequested && playing === track) {
                // Fill the start threshold for short speech and play the Bluetooth tail in full.
                val tail = if (bluetooth(track)) sampleRate * 350L / 1000 else 0L
                var pad = maxOf(tail, track.bufferSizeInFrames - frames).coerceAtLeast(0)
                val silence = ShortArray(4096)
                while (pad > 0 && !stopRequested && playing === track) {
                    val w = track.write(silence, 0, minOf(silence.size.toLong(), pad).toInt(), AudioTrack.WRITE_BLOCKING)
                    if (w <= 0) {
                        check(stopRequested || playing !== track) { "AudioTrack tail write failed: $w" }
                        break
                    }
                    pad -= w
                    frames += w
                }
                waitUntilDone(track, frames, sampleRate)
            }
        } finally {
            finishTrack(track)
        }
    }

    /**
     * Сигнал активации. Всегда USAGE_ASSISTANCE_SONIFICATION — не зависит от
     * followMedia; у сигнала отдельный поток и отдельная громкость.
     */
    fun playChime() {
        val sampleRate = 22050
        val nA = (sampleRate * 0.08).toInt()
        val nB = (sampleRate * 0.16).toInt()
        val amp = 0.45f
        val samples = FloatArray(nA + nB)
        var i = 0
        while (i < nA) {
            val env = min(1f, min(i, nA - i) / 220f)
            samples[i] = amp * env * sin(2.0 * PI * 880.0 * i / sampleRate).toFloat()
            i++
        }
        while (i < samples.size) {
            val j = i - nA
            val env = min(1f, min(j, nB - j) / 220f)
            samples[i] = amp * env * sin(2.0 * PI * 1174.0 * j / sampleRate).toFloat()
            i++
        }
        playSonification(samples, sampleRate)
    }

    /** Короткий «слышаю, но не ваш голос» — тот же канал sonification, ниже тон. */
    fun playRejectChime() {
        val sampleRate = 22050
        val n = (sampleRate * 0.12).toInt()
        val amp = 0.28f
        val samples = FloatArray(n) { i ->
            val env = min(1f, min(i, n - i) / 180f)
            amp * env * sin(2.0 * PI * 520.0 * i / sampleRate).toFloat()
        }
        playSonification(samples, sampleRate)
    }

    private fun playSonification(samples: FloatArray, sampleRate: Int) {
        if (samples.isEmpty()) return
        val bufSize = AudioTrack.getMinBufferSize(
            sampleRate,
            AudioFormat.CHANNEL_OUT_MONO,
            AudioFormat.ENCODING_PCM_FLOAT,
        ).coerceAtLeast(samples.size * 4)
        val attr = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_ASSISTANCE_SONIFICATION)
            .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
            .build()
        val format = AudioFormat.Builder()
            .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
            .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
            .setSampleRate(sampleRate)
            .build()
        val track = AudioTrack(attr, format, bufSize, AudioTrack.MODE_STATIC, AudioManager.AUDIO_SESSION_ID_GENERATE)
        try {
            track.write(samples, 0, samples.size, AudioTrack.WRITE_BLOCKING)
            track.setVolume(1f)
            track.play()
            val deadline = System.currentTimeMillis() + 400
            while (track.playState == AudioTrack.PLAYSTATE_PLAYING &&
                track.playbackHeadPosition < samples.size &&
                System.currentTimeMillis() < deadline
            ) {
                try {
                    Thread.sleep(10)
                } catch (_: InterruptedException) {
                    break
                }
            }
        } finally {
            runCatching { track.pause(); track.flush(); track.stop() }
            track.release()
        }
    }

    fun stop() {
        stopRequested = true
        val t = playing ?: return
        playing = null
        runCatching { t.pause(); t.flush(); t.stop() }
        // The playback owner releases in finally, after any blocking write returns.
    }

    fun release() = stop()

    private fun createStaticTrack(samples: FloatArray, sampleRate: Int): AudioTrack? {
        val bufSize = AudioTrack.getMinBufferSize(
            sampleRate,
            AudioFormat.CHANNEL_OUT_MONO,
            AudioFormat.ENCODING_PCM_FLOAT,
        ).coerceAtLeast(samples.size * 4)
        val attr = Output.attributes()
        val format = AudioFormat.Builder()
            .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
            .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
            .setSampleRate(sampleRate)
            .build()
        return AudioTrack(attr, format, bufSize, AudioTrack.MODE_STATIC, AudioManager.AUDIO_SESSION_ID_GENERATE)
            .apply {
                write(samples, 0, samples.size, AudioTrack.WRITE_BLOCKING)
                setVolume(Output.gain.coerceIn(0f, 1f))
            }
    }

    private fun waitUntilDone(track: AudioTrack, totalFrames: Long, sampleRate: Int) {
        val head = track.playbackHeadPosition.toLong() and 0xffffffffL
        val deadline = SystemClock.elapsedRealtime() + (totalFrames - head).coerceAtLeast(0) * 1000 / sampleRate + 2_000
        while (!stopRequested && playing === track && track.playState == AudioTrack.PLAYSTATE_PLAYING &&
            SystemClock.elapsedRealtime() < deadline) {
            if ((track.playbackHeadPosition.toLong() and 0xffffffffL) >= totalFrames) break
            try {
                Thread.sleep(10)
            } catch (_: InterruptedException) {
                stop()
                return
            }
        }
    }

    private fun bluetooth(track: AudioTrack): Boolean = track.routedDevice?.type in setOf(
        AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_BLUETOOTH_A2DP,
        AudioDeviceInfo.TYPE_BLE_HEADSET, AudioDeviceInfo.TYPE_BLE_SPEAKER,
    )

    private fun waitForBluetoothTail(track: AudioTrack) {
        val until = SystemClock.elapsedRealtime() + 350
        while (!stopRequested && playing === track && SystemClock.elapsedRealtime() < until) {
            try { Thread.sleep(10) } catch (_: InterruptedException) { break }
        }
    }

    private fun finishTrack(track: AudioTrack) {
        if (playing === track) playing = null
        runCatching { track.stop() }
        track.release()
    }
}
