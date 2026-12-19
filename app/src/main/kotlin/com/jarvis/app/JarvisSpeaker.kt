package com.jarvis.app

import android.content.Context
import android.os.Process
import android.os.SystemClock
import android.util.Log
import com.jarvis.app.tts.HybridTtsBridge
import com.jarvis.core.voice.TtsTelemetry
import com.jarvis.core.nlp.JarvisStyle
import com.jarvis.core.nlp.SpeechTextNormalizer
import com.jarvis.tts.JarvisTts
import com.jarvis.tts.JarvisVoiceFx
import com.jarvis.tts.JarvisTtsConfig
import com.jarvis.tts.TtsPlayer
import java.io.File
import java.util.concurrent.Executors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/**
 * Hybrid TTS playback owner (V2-09).
 * Local Piper + optional cloud via HybridTtsBridge; single [TtsPlayer].
 * V2-07 sentence queue preserved: beginStreamSpeak / enqueueSpeak / endStreamSpeak.
 */
class JarvisSpeaker(context: Context) {

    companion object {
        const val TTS_MODEL_DIR = "vits-piper-ru_RU-dmitri-medium"
        private const val TTS_MODEL_DIR_INT8 = "vits-piper-ru_RU-dmitri-medium-int8"
        /** Дообученный голос Джарвиса: своя папка, потому что его словарь eSpeak исправлен и Dmitri не подходит. */
        private const val JARVIS_VOICE_DIR = "jarvis-voice-ru"
        private const val JARVIS_VOICE_ONNX = "jarvis.onnx"
        private const val JARVIS_VOICE_SPEED = 1.12f
        private const val DMITRI_ONNX = "ru_RU-dmitri-medium.onnx"
        private const val DMITRI_SPEED = 1.08f
        private const val TAG = "Jarvis.Speaker"
        /** Большинство ответов целиком — один гладкий play. */
        private const val FULL_SYNTH_MAX_CHARS = 160
        /** Bound stream queue depth (sentence chunks). */
        private const val MAX_QUEUE_DEPTH = 12
        /** Сколько готовых фраз может ждать воспроизведения. */
        private const val READ_AHEAD_CHUNKS = 2
        /** Частота записей голоса «из фильма» и фирменного голоса. */
        private const val CINEMA_RATE = 22_050

        /** Голоса по порядку: выбранный в настройках, затем фирменный и Дмитрий как запасные. */
        fun voiceConfigs(context: Context): List<JarvisTtsConfig> = VoiceCatalog.configs(context)

        /** Сбой sherpa при неполной папке роняет процесс, поэтому полноту проверяем заранее. */
        private fun isVoiceComplete(dir: File, onnx: String): Boolean =
            File(dir, onnx).isFile && File(dir, "tokens.txt").isFile && File(dir, "espeak-ng-data/ru_dict").isFile
    }

    private val appCtx = context.applicationContext
    private val foreignVoice by lazy { com.jarvis.app.tts.AndroidSystemTtsBackend(appCtx) }
    private val player = TtsPlayer()
    /** Свой плеер: иначе остановка речи при активации обрывает и сам сигнал. */
    private val chimePlayer = TtsPlayer()
    private val ttsExecutor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "jarvis-tts").apply { priority = Thread.MAX_PRIORITY }
    }
    private val ttsDispatcher = ttsExecutor.asCoroutineDispatcher()
    private val chimeExecutor = Executors.newSingleThreadExecutor { r -> Thread(r, "jarvis-chime") }
    /** Звук играет отдельно от синтеза: следующая фраза готовится, пока звучит текущая. */
    private val playExecutor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "jarvis-play").apply { priority = Thread.MAX_PRIORITY }
    }
    private val readAhead = java.util.concurrent.Semaphore(READ_AHEAD_CHUNKS)
    private val scope = CoroutineScope(SupervisorJob() + ttsDispatcher + SafeCoroutines.handler("speaker"))
    private var tts: JarvisTts? = null
    private var hybrid: HybridTtsBridge? = null
    private var speakJob: Job? = null
    @Volatile private var speakGeneration: Int = 0
    @Volatile var lastTtsTelemetry: TtsTelemetry? = null
        private set

    val ttsAvailable: Boolean get() = tts != null || hybrid != null
    /** Любой вывод (речь или чим) — для UI. */
    val playing: Boolean get() = player.isPlaying
    /** Только TTS-речь: VoiceEngine глушит mic только под это (чим не режет команду после wake). */
    val speaking: Boolean get() = speechPlaying
    val lastPlayEndAtMs: Long get() = _lastPlayEndAtMs

    @Volatile private var _lastPlayEndAtMs = 0L
    @Volatile private var speechPlaying = false
    /** Джарвис сам произносит своё имя: перебивание должно быть строже, иначе услышит себя. */
    @Volatile var saysOwnName = false
        private set
    private var listeningTurn = 0

    private fun setPlayEnd() {
        _lastPlayEndAtMs = SystemClock.elapsedRealtime()
    }

    init {
        val config = (if (VoiceCatalog.selectedCoreVoice(appCtx) != null) emptyList() else voiceConfigs(context)).firstNotNullOfOrNull { candidate ->
            runCatching { tts = JarvisTts(candidate) }
                .onFailure { Log.e(TAG, "TTS init failed: ${candidate.modelDir.name}: ${it.message}") }
                .map { candidate }
                .getOrNull()
        }
        hybrid = HybridTtsBridge(appCtx, config?.modelDir?.name ?: TTS_MODEL_DIR) { tts }
        if (config != null) {
            Log.i(TAG, "TTS ready (${tts!!.sampleRate} Hz) dir=${config.modelDir.name} speed=${config.speed}")
            Log.i(TAG, "hybrid TTS ${hybrid!!.decisionLabel()}")
            scope.launch {
                runCatching {
                    Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
                    tts?.synthesize("ок")
                    Log.d(TAG, "TTS warm-up done")
                }.onFailure { Log.w(TAG, "TTS warm-up failed: ${it.message}") }
            }
        } else if (VoiceCatalog.selectedCoreVoice(appCtx) == null) {
            Log.w(TAG, "TTS: нет ни одного локального голоса")
        }
    }

    /** Сменить голос без перезапуска: новый загружается в потоке синтеза, старый освобождается. */
    fun reloadVoice(onReady: (() -> Unit)? = null) {
        stopSpeaking()
        scope.launch {
            if (VoiceCatalog.selectedCoreVoice(appCtx) != null) {
                FreeCore.get(appCtx)
                val old = tts
                tts = null
                hybrid = HybridTtsBridge(appCtx, VoiceCatalog.selectedId(appCtx)) { tts }
                runCatching { old?.release() }
                onReady?.invoke()
                return@launch
            }
            val config = voiceConfigs(appCtx).firstNotNullOfOrNull { candidate ->
                runCatching { JarvisTts(candidate) }
                    .onFailure { Log.e(TAG, "TTS reload failed: ${candidate.modelDir.name}: ${it.message}") }
                    .getOrNull()?.let { candidate to it }
            } ?: return@launch
            val old = tts
            tts = config.second
            hybrid = HybridTtsBridge(appCtx, config.first.modelDir.name) { tts }
            runCatching { old?.release() }
            Log.i(TAG, "voice switched to ${config.first.modelDir.name}")
            onReady?.invoke()
        }
    }

    /** @param chime false при перебивании: прервавшаяся речь сама показывает, что он услышал. */
    fun onWakeDetected(chime: Boolean = true) {
        stopSpeaking()
        if (!chime || !JarvisSettings.wakeChime(appCtx)) return
        // Чим асинхронно и без mic-gate / setPlayEnd — иначе ~0.4–0.6 с глухоты
        // поверх команды «джарвис, …» (частая жалоба тестеров).
        // Sonification-канал: не зависит от MediaDuck / followMedia.
        chimeExecutor.execute {
            runCatching { chimePlayer.playChime() }
                .onFailure { Log.w(TAG, "wake chime: ${it.message}") }
        }
    }

    /** Слово услышано, но голос не прошёл «только мой» — всё равно даём короткий пик. */
    fun onWakeRejectedHeard() {
        if (!JarvisSettings.wakeChime(appCtx)) return
        chimeExecutor.execute {
            runCatching { chimePlayer.playRejectChime() }
                .onFailure { Log.w(TAG, "reject chime: ${it.message}") }
        }
    }

    /** В голосе «из фильма» на «Джарвис» отвечают только записи из фильма. */
    fun sayListening() {
        if (VoiceCatalog.cinema(appCtx)) {
            playCinema(listOf(com.jarvis.core.nlp.CinemaPhrases.Part.Clip(com.jarvis.core.nlp.CinemaPhrases.listening())))
        } else {
            speak(JarvisStyle.listening(listeningTurn++))
        }
    }

    fun speakResponse(
        text: String,
        onComplete: () -> Unit = {},
        onFirstAudio: ((Long) -> Unit)? = null,
        hint: com.jarvis.core.nlp.CinemaPhrases.Hint? = null,
    ) = speak(text, onComplete, onFirstAudio, hint)

    fun stop() = stopSpeaking()

    /** true, пока проигрывается хоть один синтезированный фрагмент. */
    fun isSpeaking(): Boolean = speechPlaying

    /**
     * V2-07: queue sentence chunks for sequential TTS without canceling prior chunk mid-play.
     * [onFirstAudio] fires once for the first chunk of this stream generation.
     */
    fun enqueueSpeak(
        text: String,
        streamGeneration: Int,
        onFirstAudio: ((Long) -> Unit)? = null,
        onChunkDone: () -> Unit = {},
        hint: com.jarvis.core.nlp.CinemaPhrases.Hint? = null,
    ) {
        val cleaned = address.apply(text.trim().replace(Regex("\\s+"), " "))
        if (cleaned.isEmpty()) {
            onChunkDone()
            return
        }
        if (hybrid == null && tts == null) {
            onFirstAudio?.invoke(0L)
            onChunkDone()
            return
        }
        synchronized(utteranceQueue) {
            // Backpressure: drop oldest pending (not currently playing) when over capacity
            while (utteranceQueue.size >= MAX_QUEUE_DEPTH) {
                val dropped = utteranceQueue.removeFirst()
                dropped.onDone()
            }
            utteranceQueue.addLast(
                QueuedUtterance(cleaned, streamGeneration, onFirstAudio, onChunkDone, hint = hint),
            )
            if (!queuePumpRunning) {
                queuePumpRunning = true
                pumpUtteranceQueue()
            }
        }
    }

    fun beginStreamSpeak(): Int {
        stopSpeaking()
        // stopSpeaking already bumped speakGeneration
        streamSpeakGeneration = speakGeneration
        streamFirstAudioSent = false
        address.nextReply()
        return speakGeneration
    }

    fun endStreamSpeak(onComplete: () -> Unit = {}) {
        synchronized(utteranceQueue) {
            utteranceQueue.addLast(
                QueuedUtterance("", streamSpeakGeneration, null, onComplete, isEndMarker = true),
            )
            if (!queuePumpRunning) {
                queuePumpRunning = true
                pumpUtteranceQueue()
            }
        }
    }

    private data class QueuedUtterance(
        val text: String,
        val streamGen: Int,
        val onFirstAudio: ((Long) -> Unit)?,
        val onDone: () -> Unit,
        val isEndMarker: Boolean = false,
        val hint: com.jarvis.core.nlp.CinemaPhrases.Hint? = null,
    )

    private val utteranceQueue = ArrayDeque<QueuedUtterance>()
    private val address = com.jarvis.core.nlp.AddressRhythm()
    @Volatile private var queuePumpRunning = false
    @Volatile private var streamSpeakGeneration = 0
    @Volatile private var streamFirstAudioSent = false

    /** Иностранный текст читает системный голос: русская модель его не осилит. */
    private fun foreignPcm(raw: String, locale: String, gen: Int): Pair<FloatArray, Int>? {
        val result = foreignVoice.synthesize(
            raw, com.jarvis.core.voice.TtsVoiceConfig(language = locale), cancelFlag = { gen != speakGeneration },
        )
        return result.samples.takeIf { it.isNotEmpty() }?.let { JarvisVoiceFx.process(it, result.sampleRateHz) to result.sampleRateHz }
    }

    private val cinemaClips = HashMap<String, FloatArray>()

    /** Запись из assets/voices/cinema: моно 16 бит 22 050 Гц, см. tools/gen_cinema_voice.py. */
    private fun cinemaClip(id: String): FloatArray? = synchronized(cinemaClips) {
        cinemaClips[id] ?: runCatching {
            val bytes = appCtx.assets.open("voices/cinema/$id.wav").use { it.readBytes() }
            val buf = java.nio.ByteBuffer.wrap(bytes, 44, bytes.size - 44).order(java.nio.ByteOrder.LITTLE_ENDIAN)
            FloatArray((bytes.size - 44) / 2) { buf.short / 32768f }
        }.onFailure { Log.w(TAG, "cinema clip $id: ${it.message}") }.getOrNull()?.also { cinemaClips[id] = it }
    }

    /**
     * Голос «из фильма»: начала предложений, для которых есть запись, звучат ею,
     * остальное читает обычный голос. Куски склеиваются в одну дорожку 22 050 Гц.
     */
    private fun synthPcm(raw: String, gen: Int, queueDepth: Int, hint: com.jarvis.core.nlp.CinemaPhrases.Hint? = null): Pair<FloatArray, Int> {
        if (VoiceCatalog.cinema(appCtx)) {
            com.jarvis.core.nlp.CinemaPhrases.plan(raw, hint)?.let { parts ->
                val pieces = cinemaBlocks(parts, gen, queueDepth).toList()
                if (gen != speakGeneration) return FloatArray(0) to CINEMA_RATE
                return concat(pieces) to CINEMA_RATE
            }
        }
        return synthPlain(raw, gen, queueDepth)
    }

    /**
     * Куски голоса «из фильма» по порядку, все в 22 050 Гц, с короткой паузой между ними.
     * Текст читается по предложениям, чтобы длинный ответ начинал звучать сразу.
     */
    private fun cinemaBlocks(parts: List<com.jarvis.core.nlp.CinemaPhrases.Part>, gen: Int, queueDepth: Int) = sequence {
        saysOwnName = false
        val gap = FloatArray(CINEMA_RATE / 10)
        var first = true
        for (part in parts) {
            val pieces = when (part) {
                is com.jarvis.core.nlp.CinemaPhrases.Part.Clip -> listOfNotNull(cinemaClip(part.id)).asSequence()
                is com.jarvis.core.nlp.CinemaPhrases.Part.Text -> splitSentences(part.text).asSequence().map { s ->
                    val (pcm, rate) = synthPlain(s, gen, queueDepth)
                    resample(pcm, rate, CINEMA_RATE)
                }
            }
            for (pcm in pieces) {
                if (gen != speakGeneration) return@sequence
                if (pcm.isEmpty()) continue
                if (!first) yield(gap)
                first = false
                yield(pcm)
            }
        }
    }

    /** Только записи, без синтеза: слово активации. */
    private fun playCinema(parts: List<com.jarvis.core.nlp.CinemaPhrases.Part>) {
        speakJob?.cancel()
        player.stop()
        val gen = ++speakGeneration
        speakJob = scope.launch {
            speechPlaying = true
            try {
                val pcm = concat(cinemaBlocks(parts, gen, 0).toList())
                if (gen == speakGeneration && pcm.isNotEmpty()) player.play(pcm, CINEMA_RATE)
                if (gen == speakGeneration) setPlayEnd()
            } catch (e: Exception) {
                Log.e(TAG, "cinema clip failed: ${e.message}")
            } finally {
                speechPlaying = false
            }
        }
    }

    private fun concat(parts: List<FloatArray>): FloatArray {
        val out = FloatArray(parts.sumOf { it.size })
        var pos = 0
        for (p in parts) {
            p.copyInto(out, pos)
            pos += p.size
        }
        return out
    }

    private fun resample(pcm: FloatArray, from: Int, to: Int): FloatArray {
        if (from == to || pcm.isEmpty()) return pcm
        val n = (pcm.size.toLong() * to / from).toInt()
        val step = from.toDouble() / to
        return FloatArray(n) { i ->
            val x = i * step
            val a = x.toInt().coerceAtMost(pcm.size - 1)
            val b = (a + 1).coerceAtMost(pcm.size - 1)
            val f = (x - a).toFloat()
            pcm[a] * (1 - f) + pcm[b] * f
        }
    }

    private fun synthPlain(raw: String, gen: Int, queueDepth: Int): Pair<FloatArray, Int> {
        com.jarvis.core.nlp.Translator.speechLocale(raw)?.let { locale ->
            foreignPcm(raw, locale, gen)?.let { return it }
        }
        saysOwnName = raw.contains(JarvisSettings.wakeWord(appCtx), ignoreCase = true)
        val text = SpeechTextNormalizer.forSpeech(raw)
        if (text.isBlank()) return FloatArray(0) to 22_050
        val bridge = hybrid
        if (bridge != null) {
            val result = bridge.synthesize(
                text = text,
                cancelFlag = { gen != speakGeneration },
                queueDepth = queueDepth,
            )
            lastTtsTelemetry = bridge.lastTelemetry
            val pcm = if (VoiceCatalog.selectedCoreVoice(appCtx) != null) result.samples
                else JarvisVoiceFx.process(result.samples, result.sampleRateHz)
            return pcm to result.sampleRateHz
        }
        val engine = tts ?: return FloatArray(0) to 22_050
        if (gen != speakGeneration) return FloatArray(0) to engine.sampleRate
        return JarvisVoiceFx.process(engine.synthesize(text), engine.sampleRate) to engine.sampleRate
    }

    private fun playQueued(next: QueuedUtterance, samples: FloatArray, rate: Int, t0: Long, synthMs: Long) {
        if (next.streamGen != speakGeneration) {
            next.onDone()
            return
        }
        if (samples.isNotEmpty()) {
            if (!streamFirstAudioSent) {
                streamFirstAudioSent = true
                val audioMs = SystemClock.elapsedRealtime() - t0
                lastTtsTelemetry?.ttsFirstAudioMs = audioMs
                lastTtsTelemetry?.ttsFirstPlaybackMs = audioMs
                next.onFirstAudio?.invoke(audioMs)
            }
            val playStart = SystemClock.elapsedRealtime()
            val waited = playStart - t0 - synthMs
            player.play(samples, rate)
            val playMs = SystemClock.elapsedRealtime() - playStart
            lastTtsTelemetry?.ttsPlaybackMs = (lastTtsTelemetry?.ttsPlaybackMs ?: 0L) + playMs
            Log.d(TAG, "chunk chars=${next.text.length} audio=${samples.size * 1000L / rate}ms synth=${synthMs}ms wait=${waited}ms play=${playMs}ms")
        } else if (!streamFirstAudioSent) {
            streamFirstAudioSent = true
            next.onFirstAudio?.invoke(0L)
        }
        next.onDone()
    }

    private fun pumpUtteranceQueue() {
        speakJob = scope.launch {
            speechPlaying = true
            try {
                Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
                var lastPlay: java.util.concurrent.Future<*>? = null
                while (true) {
                    val (next, depth) = synchronized(utteranceQueue) {
                        if (utteranceQueue.isEmpty()) {
                            queuePumpRunning = false
                            null to 0
                        } else {
                            utteranceQueue.removeFirst() to utteranceQueue.size
                        }
                    }
                    if (next == null) break
                    if (next.streamGen != speakGeneration) {
                        next.onDone()
                        continue
                    }
                    if (next.isEndMarker) {
                        lastPlay = playExecutor.submit { next.onDone() }
                        continue
                    }
                    val t0 = SystemClock.elapsedRealtime()
                    val (samples, rate) = synthPcm(next.text, next.streamGen, depth, next.hint)
                    val synthMs = SystemClock.elapsedRealtime() - t0
                    if (next.streamGen != speakGeneration) {
                        next.onDone()
                        continue
                    }
                    readAhead.acquire()
                    lastPlay = playExecutor.submit {
                        try {
                            playQueued(next, samples, rate, t0, synthMs)
                        } finally {
                            readAhead.release()
                        }
                    }
                }
                lastPlay?.get()
            } finally {
                speechPlaying = false
                setPlayEnd()
                lastTtsTelemetry?.ttsTotalMs =
                    lastTtsTelemetry?.ttsFirstAudioMs
                synchronized(utteranceQueue) {
                    if (utteranceQueue.isEmpty()) queuePumpRunning = false
                    else {
                        queuePumpRunning = true
                        pumpUtteranceQueue()
                    }
                }
            }
        }
    }

    private fun stopSpeaking() {
        speakGeneration++
        FreeCore.stopSpeech()
        streamFirstAudioSent = false
        lastTtsTelemetry?.ttsCancelled = true
        synchronized(utteranceQueue) {
            utteranceQueue.clear()
            queuePumpRunning = false
        }
        speakJob?.cancel()
        speechPlaying = false
        player.stop()
    }

    private fun speak(
        text: String,
        onComplete: () -> Unit = {},
        onFirstAudio: ((Long) -> Unit)? = null,
        hint: com.jarvis.core.nlp.CinemaPhrases.Hint? = null,
    ) {
        if (hybrid == null && tts == null) {
            Log.w(TAG, "speak: TTS engine null")
            onFirstAudio?.invoke(0L)
            onComplete()
            return
        }
        speakJob?.cancel()
        player.stop()
        address.nextReply()
        val cleaned = address.apply(text.trim().replace(Regex("\\s+"), " "))
        if (cleaned.isEmpty()) {
            onFirstAudio?.invoke(0L)
            onComplete()
            return
        }
        val gen = ++speakGeneration
        val t0 = SystemClock.elapsedRealtime()
        speakJob = scope.launch {
            speechPlaying = true
            try {
                Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
                var firstAudioLogged = false
                fun noteFirst() {
                    if (firstAudioLogged || gen != speakGeneration) return
                    firstAudioLogged = true
                    val ms = SystemClock.elapsedRealtime() - t0
                    Log.d(TAG, "tts first-audio ${ms}ms")
                    lastTtsTelemetry?.ttsFirstAudioMs = ms
                    lastTtsTelemetry?.ttsFirstPlaybackMs = ms
                    onFirstAudio?.invoke(ms)
                }

                val cinemaParts = if (VoiceCatalog.cinema(appCtx)) {
                    com.jarvis.core.nlp.CinemaPhrases.plan(cleaned, hint)
                } else null
                if (cinemaParts != null) {
                    Log.d(TAG, "speak cinema parts=${cinemaParts.size}")
                    player.playContinuous(
                        sampleRate = CINEMA_RATE,
                        onFirstWrite = { noteFirst() },
                        blocks = cinemaBlocks(cinemaParts, gen, 0),
                    )
                    if (!firstAudioLogged) noteFirst()
                } else if (cleaned.length <= FULL_SYNTH_MAX_CHARS) {
                    Log.d(TAG, "speak full chars=${cleaned.length}")
                    val (samples, rate) = synthPcm(cleaned, gen, 0)
                    if (gen != speakGeneration) return@launch
                    if (samples.isNotEmpty()) {
                        noteFirst()
                        player.play(samples, rate)
                    } else {
                        noteFirst()
                    }
                } else {
                    val sentences = splitSentences(cleaned)
                    Log.d(TAG, "speak continuous sentences=${sentences.size} chars=${cleaned.length}")
                    val first = synthPcm(sentences.first(), gen, 0)
                    val rate = first.second
                    val blocks = sequence {
                        if (first.first.isNotEmpty() && gen == speakGeneration) yield(first.first)
                        for (s in sentences.drop(1)) {
                            if (gen != speakGeneration) break
                            val (pcm, r) = synthPcm(s, gen, 0)
                            if (pcm.isNotEmpty()) yield(resample(pcm, r, rate))
                        }
                    }
                    player.playContinuous(
                        sampleRate = rate,
                        onFirstWrite = { noteFirst() },
                        blocks = blocks,
                    )
                    if (!firstAudioLogged) noteFirst()
                }

                if (gen == speakGeneration) {
                    setPlayEnd()
                    Log.d(TAG, "tts done ${SystemClock.elapsedRealtime() - t0}ms")
                }
            } catch (e: Exception) {
                Log.e(TAG, "speak failed: ${e.message}")
                onFirstAudio?.invoke(0L)
            } finally {
                speechPlaying = false
                if (gen == speakGeneration) onComplete()
            }
        }
    }

    /** Только по концу предложения — естественные паузы, не рубка mid-phrase. */
    internal fun splitSentences(text: String): List<String> {
        val cleaned = text.trim().replace(Regex("\\s+"), " ")
        if (cleaned.isEmpty()) return listOf("")
        val parts = cleaned.split(Regex("(?<=[.!?…])\\s+"))
            .map { it.trim() }
            .filter { it.isNotEmpty() }
        return parts.ifEmpty { listOf(cleaned) }
    }

    fun release() {
        speakGeneration++
        scope.cancel()
        ttsExecutor.shutdownNow()
        player.release()
        tts?.release()
        tts = null
    }
}
