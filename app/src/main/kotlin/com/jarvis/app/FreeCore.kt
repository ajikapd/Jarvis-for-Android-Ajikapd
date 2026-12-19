package com.jarvis.app

import android.content.Context
import android.util.Log
import com.jarvis.core.rust.CoreListener
import com.jarvis.core.rust.JarvisCore
import com.jarvis.core.platform.MicRouting
import com.jarvis.core.platform.CaptureArbitration
import org.json.JSONObject
import java.io.File
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * Rust-ядро во Free — слух, понимание и дополнительные голоса:
 *  - слух: «Джарвис», конец фразы, распознавание, голос владельца (быстрее и точнее старого конвейера);
 *  - понимание: [understand] разбирает фразу каталогом ядра, а выполняет её сам Free ([CoreBrainRouter]).
 * Женские голоса и своё слово активации также доступны Free.
 */
object FreeCore {
    private const val TAG = "Jarvis.FreeCore"
    private const val MODELS = "models"
    /** Модели слуха ядра в assets (собирает build-android.sh). У Free свои — рядом, не трогаем. */
    // Vosk и OWW упаковываются, но ядро запускает OWW, если wake_backend явно не задан.
    private val CORE_MODELS = listOf("openwakeword", "vosk", "silero", "voice", "asr", "gigaam", "tts-april", "tts-sova", "g2p")

    /** События слуха — движку Free. */
    interface Ear {
        fun onWake()
        /** Слово услышано, но отсечено проверкой владельца — нужен пик «слышал». */
        fun onWakeRejected(score: Double, voice: Double) = Unit
        fun onPartial(text: String)
        fun onPhrase(text: String)
        fun onNoCommand()
        /** Ядро снова ждёт «Джарвис» (после фразы, тишины или ошибки). */
        fun onIdle() = Unit
    }

    @Volatile private var core: JarvisCore? = null
    @Volatile private var appContext: Context? = null
    @Volatile private var micRouting: MicRouting? = null
    @Volatile private var captureArbitration: CaptureArbitration? = null
    @Volatile var captureSuspended = false
        private set
    @Volatile var captureEpoch = 0L
        private set
    @Volatile var ear: Ear? = null

    /** Запись образца голоса в ядре: идёт ли, сколько «Джарвис» записано, чем кончилось. */
    data class Enroll(val recording: Boolean = false, val got: Int = 0, val need: Int = 5, val done: Boolean = false, val timeout: Boolean = false)
    @Volatile var enroll = Enroll()
        private set
    /** Экран «Только мой голос» перерисовывается по ходу записи. */
    @Volatile var onEnroll: (() -> Unit)? = null

    data class WakeEnrollment(
        val recording: Boolean = false,
        val text: String = "",
        val got: Int = 0,
        val need: Int = 5,
        val message: String = "",
    )
    private val _wakeEnrollment = MutableStateFlow(WakeEnrollment())
    val wakeEnrollment = _wakeEnrollment.asStateFlow()

    private val listener = object : CoreListener {
        override fun onState(state: String) {
            Log.i(TAG, "state $state")
            if (state == "ERROR") micRouting?.stop()
            if (state in setOf("OFFLINE", "ERROR") && _wakeEnrollment.value.recording) {
                _wakeEnrollment.value = _wakeEnrollment.value.copy(recording = false, message = "Запись прервана. Включите ассистента и повторите.")
            }
            // Страховка: ядро вернулось к ожиданию «Джарвис», а фразы не прислало — для Free это «команды нет»,
            // иначе экран остался бы в «слушаю», а музыка — приглушённой.
            if (state == "READY" || state == "OFFLINE" || state == "ERROR") ear?.onIdle()
        }

        override fun onEvent(json: String) {
            val e = runCatching { JSONObject(json) }.getOrNull() ?: return
            val t = e.optString("t")
            if (captureSuspended && t in setOf("wake", "partial", "request")) return
            if (t == "mic_route") micRouting?.captured(json)
            if (t == "capture_state") captureArbitration?.captured(json)
            if (t in setOf("engines", "wake", "wake_rejected", "wake_dismissed", "utterance", "no_command", "mic_route", "speech")) Log.i(TAG, "event $json")
            if (BuildConfig.DEBUG && t == "request") MicRouting.logFixedTestPhrase(e.optLong("attempt_id"), e.optString("text"))
            when (t) {
                "enroll" -> setEnroll(Enroll(recording = e.optBoolean("ok"), need = e.optInt("need", 5)))
                "enroll_progress" -> setEnroll(Enroll(recording = true, got = e.optInt("got"), need = e.optInt("need", 5)))
                "enrolled" -> setEnroll(Enroll(done = true, got = e.optInt("samples"), need = e.optInt("samples")))
                "enroll_timeout" -> setEnroll(Enroll(timeout = true, got = e.optInt("got"), need = e.optInt("need", 5)))
            }
            updateWakeEnrollment(e)
            val ear = ear ?: return
            when (t) {
                "wake" -> ear.onWake()
                "wake_rejected" -> ear.onWakeRejected(e.optDouble("score"), e.optDouble("voice"))
                "partial" -> ear.onPartial(e.optString("text"))
                "request" -> ear.onPhrase(e.optString("text"))
                "no_command" -> ear.onNoCommand()
            }
        }
    }

    /**
     * Ядро можно включить: модели слуха есть в APK. Быстро — без загрузки (её делает [get] в фоне:
     * при первом запуске копируются модели, на главном потоке это было бы долго).
     */
    fun available(ctx: Context): Boolean =
        runCatching { ctx.assets.list("$MODELS/asr")?.isNotEmpty() == true && ctx.assets.list("$MODELS/openwakeword")?.isNotEmpty() == true }.getOrDefault(false)

    /** Ядро не загрузилось в этом процессе: не пытаемся на каждой фразе заново. */
    @Volatile private var loadError: Throwable? = null

    @Synchronized
    fun get(ctx: Context): JarvisCore {
        core?.let { return it }
        loadError?.let { throw IllegalStateException("ядро недоступно: ${it.message}", it) }
        val app = ctx.applicationContext
        val t = System.nanoTime()
        val c = try {
            runCatching {
                System.loadLibrary("vosk")
                android.system.Os.setenv("VOSK_LIB_DIR", app.applicationInfo.nativeLibraryDir, true)
            }
            runCatching {
                android.system.Os.setenv("JARVIS_GIGAAM_LIB_DIR", app.applicationInfo.nativeLibraryDir, true)
                System.loadLibrary("onnxruntime")
            }.onFailure { Log.i(TAG, "GigaAM runtime unavailable: ${it.javaClass.simpleName}") }
            installModels(app)
            JarvisCore.hearingOnly(app.filesDir.absolutePath, listener)
        } catch (e: Throwable) {
            loadError = e
            Log.e(TAG, "ядро не загрузилось", e)
            throw e
        }
        core = c
        appContext = app
        JarvisSettings.syncWakeWord(app, c.wakeWord())
        micRouting = MicRouting(app) { device, phone, bt -> c.setMicRoute(device, phone, bt) }
        captureArbitration = CaptureArbitration(app, micRouting!!, {
            if (captureSuspended != it) captureEpoch++
            captureSuspended = it
            c.setCaptureSuspended(it)
        })
        Log.i(TAG, "ядро ${runCatching { com.jarvis.core.rust.coreVersion() }.getOrDefault("?")} за ${(System.nanoTime() - t) / 1_000_000} мс")
        return c
    }

    fun power(ctx: Context, on: Boolean) {
        val c = get(ctx)
        if (on) { captureArbitration?.start(); micRouting?.start() }
        try { c.power(on) } finally { if (!on) { micRouting?.stop(); captureArbitration?.stop() } }
    }
    fun listenNow() = core?.listenNow()
    fun status(): String = core?.state() ?: "OFFLINE"
    /** Продолжение разговора и Live: без «Джарвис», но только голос владельца (если записан образец). */
    fun listenVerified() = core?.listenVerified()
    fun listenWindow(ms: Long) = core?.listenWindow(ms.coerceIn(1_000, 30_000).toUInt())
    /** Чувствительность слова из настроек: 0 — низкая, 1 — средняя, 2 — высокая. */
    fun wakeSensitivity(level: Int) = core?.setWakeSensitivity(level.coerceIn(0, 2).toUByte())
    fun cancelListen() = core?.cancelListen()
    fun setSpeaking(on: Boolean) = core?.setSpeaking(on)

    private fun setEnroll(e: Enroll) {
        enroll = e
        onEnroll?.invoke()
    }

    /** Образец голоса владельца записан в ядре. */
    fun enrolled(ctx: Context): Boolean = File(ctx.applicationContext.filesDir, "voiceprint.bin").exists()

    /** Записать образец: следующие `n` раз «Джарвис». false — слух ядра не включён. */
    fun startEnroll(n: Int = 5): Boolean {
        if (_wakeEnrollment.value.recording) return false
        val ok = core?.enrollVoice(n.toUInt()) ?: false
        if (ok) setEnroll(Enroll(recording = true, need = n))
        return ok
    }

    fun clearVoice() {
        core?.clearVoice()
        setEnroll(Enroll())
    }

    /** Слух ядра сейчас включён (запись образца возможна). */
    fun running(): Boolean = core?.state()?.let { it != "OFFLINE" && it != "ERROR" } ?: false

    /** Начинаем только на готовом слухе: legacy-конвейер не записывает произвольные слова. */
    fun enrollWakeWord(text: String): Boolean {
        val word = text.trim()
        if (!com.jarvis.core.nlp.AssistantIdentity.validWakeWord(word) || status() != "READY" || enroll.recording || _wakeEnrollment.value.recording) return false
        val previous = _wakeEnrollment.value
        _wakeEnrollment.value = WakeEnrollment(recording = true, text = word)
        if (core?.enrollWakeWord(word, 5u) == true) return true
        _wakeEnrollment.value = previous
        return false
    }

    fun cancelWakeWordEnrollment() = core?.cancelWakeWordEnrollment()

    /** Вызывается в фоне: при выключенном слухе файл удаляется синхронно. */
    fun clearWakeWord(context: Context): Boolean {
        val c = get(context)
        c.clearWakeWord()
        if (c.state() in setOf("OFFLINE", "ERROR")) {
            val word = c.wakeWord()
            JarvisSettings.syncWakeWord(context, word)
            _wakeEnrollment.value = WakeEnrollment(message = if (word == null) "Снова отзываюсь на «Джарвис»." else "Не удалось сбросить слово.")
            return word == null
        }
        return true // результат действующего слуха приходит событием word_cleared/word_clear_failed
    }

    private fun updateWakeEnrollment(event: JSONObject) {
        val old = _wakeEnrollment.value
        val next = when (event.optString("t")) {
            "word_enroll" -> old.copy(recording = event.optBoolean("ok"), message = if (event.optBoolean("ok")) "" else "Слух пока не готов к записи.")
            "word_enroll_progress" -> old.copy(got = event.optInt("got"), need = event.optInt("need", 5), message = "")
            "word_enroll_rejected" -> old.copy(message = event.optString("reason"))
            "word_enroll_timeout" -> old.copy(recording = false, message = "Время записи истекло. Повторите в тихом месте.")
            "word_enroll_cancelled" -> old.copy(recording = false, message = "Запись отменена. Прежнее слово сохранено.")
            "word_enrolled" -> old.copy(recording = false, message = if (event.optBoolean("saved")) "Слово сохранено." else "Не удалось сохранить слово.")
            "word_cleared" -> WakeEnrollment(message = "Снова отзываюсь на «Джарвис».")
            "word_clear_failed" -> old.copy(message = "Не удалось сбросить слово.")
            else -> return
        }
        appContext?.let { JarvisSettings.syncWakeWord(it, core?.wakeWord()) }
        _wakeEnrollment.value = next
    }

    /** Локальный синтез теми же моделями и обработкой, что в Pro. Звать с потока TTS. */
    fun synthesizeVoice(context: Context, voice: String, text: String, cancelled: () -> Boolean): FloatArray {
        val c = get(context)
        val chunks = ArrayList<ShortArray>()
        val sink = object : com.jarvis.core.rust.AudioSink {
            override fun pcm(samples: List<Short>): Boolean {
                if (cancelled()) return false
                chunks.add(samples.toShortArray())
                return true
            }
        }
        if (cancelled()) return FloatArray(0)
        val ok = when (voice) {
            "april" -> c.speakApril(text, sink)
            "sova" -> c.speakSova(text, sink)
            else -> false
        }
        if (!ok || cancelled()) return FloatArray(0)
        val pcm = FloatArray(chunks.sumOf { it.size })
        var offset = 0
        for (chunk in chunks) for (sample in chunk) pcm[offset++] = sample / 32768f
        return pcm
    }

    fun stopSpeech() = core?.stopSpeech()

    /** «Отзываться только на владельца» в ядре — по настройке Free. */
    fun voiceLock(on: Boolean) = core?.setOwner("", false, emptyList(), on)

    /** Понять фразу без выполнения: JSON-массив решений ядра; "[]" — ядра нет. */
    fun understand(ctx: Context, text: String): String = runCatching { get(ctx).understand(text) }.getOrDefault("[]")
    fun resetUnderstanding() = core?.resetUnderstanding()

    /**
     * Модели слуха из assets → files/models (tract читает файлы). Один раз на установку APK
     * (метка — время обновления), обычный запуск ничего не копирует.
     */
    private fun installModels(ctx: Context) {
        val stamp = File(ctx.filesDir, "$MODELS/.core_installed")
        val version = runCatching { ctx.packageManager.getPackageInfo(ctx.packageName, 0).lastUpdateTime.toString() }.getOrDefault("")
        if (stamp.exists() && stamp.readText() == version) return
        var copied = 0
        fun walk(dir: String) {
            val names = ctx.assets.list(dir) ?: return
            if (names.isEmpty()) {
                val out = File(ctx.filesDir, dir)
                out.parentFile?.mkdirs()
                // Через временный файл: прерванное копирование (мало места, убили процесс) не оставит
                // обрезанную модель, которую ядро потом не прочтёт.
                val tmp = File(out.path + ".part")
                ctx.assets.open(dir).use { input -> tmp.outputStream().use { input.copyTo(it) } }
                if (!tmp.renameTo(out)) { out.delete(); check(tmp.renameTo(out)) { "не удалось сохранить $dir" } }
                copied++
                return
            }
            names.forEach { walk("$dir/$it") }
        }
        CORE_MODELS.forEach { walk("$MODELS/$it") }
        stamp.parentFile?.mkdirs()
        stamp.writeText(version)
        Log.i(TAG, "модели слуха ядра: скопировано файлов $copied")
    }
}
