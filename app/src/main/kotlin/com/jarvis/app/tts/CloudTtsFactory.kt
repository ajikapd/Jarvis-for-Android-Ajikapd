package com.jarvis.app.tts

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import com.jarvis.app.JarvisSettings
import com.jarvis.app.VoiceCatalog
import com.jarvis.core.voice.HybridTtsSynthesizer
import com.jarvis.core.voice.StreamingTtsBackend
import com.jarvis.core.voice.StreamingTtsRouter
import com.jarvis.core.voice.TtsPreference
import com.jarvis.core.voice.TtsRouteContext
import com.jarvis.core.voice.TtsTelemetry
import com.jarvis.core.voice.TtsVoiceConfig
import com.jarvis.core.voice.VoiceProviderAvailability
import com.jarvis.tts.JarvisTts
import com.jarvis.tts.LocalPiperTtsBackend

object CloudTtsFactory {
    fun isOnline(context: Context): Boolean {
        val cm = context.getSystemService(ConnectivityManager::class.java) ?: return false
        val net = cm.activeNetwork ?: return false
        val caps = cm.getNetworkCapabilities(net) ?: return false
        return caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) &&
            caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
    }

    fun localBackend(voiceDir: String, engine: () -> JarvisTts?): StreamingTtsBackend =
        LocalPiperTtsBackend(engine = engine, model = voiceDir, defaultVoice = voiceDir.substringBefore("-medium"))

    /**
     * One cloud backend: OpenAI speech when URL+key set, else Android TextToSpeech.
     */
    fun cloudBackend(context: Context): StreamingTtsBackend {
        val app = context.applicationContext
        val url = JarvisSettings.ttsCloudBaseUrl(app)
        if (VoiceCatalog.selectedId(app) == "xenia") {
            val key = com.jarvis.app.SecureKeyStore(app).getKey("custom_tts").orEmpty()
            val safeUrl = runCatching { java.net.URI(url) }.getOrNull()?.let {
                it.host != null && it.userInfo == null && it.query == null && it.fragment == null &&
                    it.scheme in setOf("http", "https") && (key.isBlank() || it.scheme == "https")
            } == true
            return OpenAiSpeechTtsBackend(
                baseUrlProvider = { if (safeUrl) url else "" },
                apiKeyProvider = { key },
                modelProvider = { "silero" },
                voiceProvider = { "xenia" },
                online = { safeUrl },
                requireApiKey = false,
                responseFormat = "wav",
                connectTimeoutMs = 2_500,
                readTimeoutMs = 5_000,
            )
        }
        val key = JarvisSettings.ttsCloudApiKey(app)
        if (url.isNotBlank() && key.isNotBlank()) {
            return OpenAiSpeechTtsBackend(
                baseUrlProvider = { JarvisSettings.ttsCloudBaseUrl(app) },
                apiKeyProvider = { JarvisSettings.ttsCloudApiKey(app) },
                modelProvider = { JarvisSettings.ttsCloudModel(app) },
                voiceProvider = { JarvisSettings.ttsCloudVoice(app) },
                online = { isOnline(app) },
            )
        }
        return AndroidSystemTtsBackend(app, online = { isOnline(app) })
    }

    fun cloudConfiguredLabel(context: Context): String {
        val c = cloudBackend(context)
        return when (c.availability()) {
            VoiceProviderAvailability.AVAILABLE -> "${c.id}/${c.model}/${c.defaultVoice}"
            VoiceProviderAvailability.DEGRADED -> "${c.id}/degraded"
            VoiceProviderAvailability.UNAVAILABLE -> "${c.id}/unavailable"
        }
    }
}

/**
 * Glue for JarvisSpeaker — single hybrid synthesizer, one playback owner stays TtsPlayer.
 */
class HybridTtsBridge(
    private val app: Context,
    voiceDir: String,
    private val localEngine: () -> JarvisTts?,
) {
    private val local = VoiceCatalog.selectedCoreVoice(app)?.let { CoreVoiceTtsBackend(app, it) }
        ?: CloudTtsFactory.localBackend(voiceDir, localEngine)
    @Volatile private var cloud = CloudTtsFactory.cloudBackend(app)
    @Volatile private var router = StreamingTtsRouter(local, cloud)
    @Volatile private var synth = HybridTtsSynthesizer(router, local, cloud)

    @Volatile var lastTelemetry: TtsTelemetry = TtsTelemetry()
        private set

    fun refresh() {
        cloud = CloudTtsFactory.cloudBackend(app)
        router = StreamingTtsRouter(local, cloud)
        synth = HybridTtsSynthesizer(router, local, cloud)
    }

    fun preference(): TtsPreference =
        when (JarvisSettings.ttsMode(app)) {
            "CLOUD_PREFERRED" -> TtsPreference.CLOUD_PREFERRED
            "LOCAL_ONLY" -> TtsPreference.LOCAL_ONLY
            else -> TtsPreference.AUTO
        }

    fun routeContext(): TtsRouteContext =
        TtsRouteContext(
            isOnline = CloudTtsFactory.isOnline(app) || (VoiceCatalog.selectedId(app) == "xenia" && cloud.availability() == VoiceProviderAvailability.AVAILABLE),
            preference = preference(),
            privacyRestricted = preference() == TtsPreference.LOCAL_ONLY,
            cloudHealthy = cloud.availability() == VoiceProviderAvailability.AVAILABLE,
            localHealthy = local.availability() == VoiceProviderAvailability.AVAILABLE,
            preferLowLatency = true,
            language = "ru",
        )

    fun decisionLabel(): String {
        val d = router.decide(routeContext())
        return "selected=${d.kind.name.lowercase()} provider=${d.providerId} " +
            "model=${d.model} voice=${d.voice} reason=${d.reason}"
    }

    fun voiceConfig(): TtsVoiceConfig =
        TtsVoiceConfig(
            language = "ru-RU",
            voice = if (VoiceCatalog.selectedId(app) == "xenia") "xenia" else JarvisSettings.ttsCloudVoice(app).ifBlank { "default" },
            model = if (VoiceCatalog.selectedId(app) == "xenia") "silero" else JarvisSettings.ttsCloudModel(app),
            speakingRate = 1.0f,
            pitch = 1.0f,
            sampleRateHz = 22_050,
        )

    fun synthesize(
        text: String,
        cancelFlag: () -> Boolean,
        queueDepth: Int = 0,
    ): com.jarvis.core.voice.TtsAudioResult {
        refresh()
        val tel = TtsTelemetry(ttsSessionId = "tts-${System.nanoTime()}", ttsQueueDepth = queueDepth)
        val result = synth.synthesizeChunk(
            text = text,
            routeCtx = routeContext(),
            voice = voiceConfig(),
            cancelFlag = cancelFlag,
            telemetry = tel,
        )
        lastTelemetry = tel
        android.util.Log.i("Jarvis.Tts", tel.summary())
        return result
    }
}
