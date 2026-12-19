package com.jarvis.app.tts

import android.content.Context
import com.jarvis.app.FreeCore
import com.jarvis.app.VoiceCatalog
import com.jarvis.core.voice.*

/** Апрель и Сова: тот же локальный Piper и ударения, что в Pro, с плеером Free. */
class CoreVoiceTtsBackend(private val context: Context, private val voiceId: String) : StreamingTtsBackend {
    override val id = "tts.local.core"
    override val kind = VoiceProviderKind.LOCAL
    override val model = "piper-$voiceId"
    override val defaultVoice = voiceId
    override val supportsStreamingAudio = false

    override fun availability(): VoiceProviderAvailability =
        if (VoiceCatalog.ALL.firstOrNull { it.id == voiceId }?.let { VoiceCatalog.isReady(context, it) } == true)
            VoiceProviderAvailability.AVAILABLE else VoiceProviderAvailability.UNAVAILABLE

    override fun synthesize(text: String, voice: TtsVoiceConfig, cancelFlag: () -> Boolean): TtsAudioResult {
        val started = System.nanoTime()
        val samples = if (cancelFlag()) FloatArray(0) else FreeCore.synthesizeVoice(context, voiceId, text, cancelFlag)
        return TtsAudioResult(
            samples = samples,
            sampleRateHz = 22_050,
            provider = id,
            model = model,
            voice = voiceId,
            synthesisMs = (System.nanoTime() - started) / 1_000_000,
            errorKind = when {
                cancelFlag() -> TtsErrorKind.CANCELLED
                samples.isEmpty() -> TtsErrorKind.PROVIDER_UNAVAILABLE
                else -> null
            },
        )
    }
}
