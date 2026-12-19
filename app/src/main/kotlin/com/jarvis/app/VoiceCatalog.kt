package com.jarvis.app

import android.content.Context
import android.util.Log
import com.jarvis.tts.JarvisTtsConfig
import java.io.File

/**
 * Голоса Джарвиса на выбор. Фирменный голос вшит в приложение и при первом запуске
 * копируется в папку моделей; женские голоса ядра также вшиты, дополнительные мужские скачиваются.
 */
object VoiceCatalog {
    private const val TAG = "Jarvis.Voices"
    private const val PREF = "tts_voice"
    private const val ASSET_DIR = "voices/jarvis-voice-ru"

    data class Voice(
        val id: String,
        val title: String,
        val about: String,
        /** Папка внутри models/. */
        val dir: String,
        val onnx: String,
        val speed: Float,
        /** Запись каталога моделей для скачивания; null — голос вшит в приложение. */
        val downloadId: String?,
        val coreVoice: String? = null,
    )

    val ALL = listOf(
        Voice("jarvis", "Джарвис", "Фирменный голос, вшит в приложение", "jarvis-voice-ru", "jarvis.onnx", 1.12f, null),
        Voice("cinema", "Джарвис из фильма", "Фразы из фильма, остальное фирменным голосом", "jarvis-voice-ru", "jarvis.onnx", 1.12f, null),
        Voice("april", "Апрель", "Женский голос · на телефоне, без интернета", "tts-april", "piper_enc.onnx", 1f, null, "april"),
        Voice("sova", "Сова", "Женский голос · на телефоне, без интернета", "tts-sova", "piper_enc.onnx", 1f, null, "sova"),
        Voice("xenia", "Ксения", "Silero · свой сервер; без сервера используется Сова", "tts-sova", "piper_enc.onnx", 1f, null, "sova"),
        Voice("dmitri", "Дмитрий", "Спокойный мужской голос, ~63 МБ", "vits-piper-ru_RU-dmitri-medium", "ru_RU-dmitri-medium.onnx", 1.08f, "tts_dmitri"),
        Voice("denis", "Денис", "Мягкий мужской голос, ~21 МБ", "vits-piper-ru_RU-denis-medium-int8", "ru_RU-denis-medium.onnx", 1.05f, "tts_denis"),
        Voice("ruslan", "Руслан", "Низкий мужской голос, ~21 МБ", "vits-piper-ru_RU-ruslan-medium-int8", "ru_RU-ruslan-medium.onnx", 1.05f, "tts_ruslan"),
    )

    /** Голос «из фильма»: записи из саундпака там, где они подходят по смыслу. */
    fun cinema(context: Context): Boolean = selectedId(context) == "cinema"

    fun selectedId(context: Context): String = JarvisSettings.prefs(context).getString(PREF, "jarvis") ?: "jarvis"

    fun select(context: Context, id: String): Boolean {
        val voice = ALL.firstOrNull { it.id == id } ?: return false
        if (!isReady(context, voice) && id !in setOf("jarvis", "cinema")) return false
        val editor = JarvisSettings.prefs(context).edit().putString(PREF, id)
        if (voice.coreVoice != null) editor.putString("tts_mode", if (id == "xenia") "CLOUD_PREFERRED" else "LOCAL_ONLY")
        // Leaving Xenia also leaves its cloud preference, as in Pro.
        else if (selectedId(context) == "xenia") editor.putString("tts_mode", "LOCAL_ONLY")
        return editor.commit()
    }

    fun selectedCoreVoice(context: Context): String? = ALL.firstOrNull { it.id == selectedId(context) }?.coreVoice

    private fun root(context: Context) = File(context.getExternalFilesDir(null), "models")

    fun isReady(context: Context, voice: Voice): Boolean {
        if (voice.coreVoice != null) {
            fun exists(path: String): Boolean = File(context.filesDir, "models/$path").let { it.isFile && it.length() > 0 } ||
                runCatching { context.assets.open("models/$path").use { it.read() >= 0 } }.getOrDefault(false)
            return listOf("piper_enc.onnx", "piper_dec.onnx", "tokens.txt").all { exists("${voice.dir}/$it") } && exists("g2p/accentor.bin")
        }
        val dir = File(root(context), voice.dir)
        return File(dir, voice.onnx).isFile && File(dir, "tokens.txt").isFile && File(dir, "espeak-ng-data/ru_dict").isFile
    }

    /** Выбранный голос первым, затем фирменный и Дмитрий как запасные. Только готовые. */
    fun configs(context: Context): List<JarvisTtsConfig> {
        ensureBundled(context)
        val chosen = ALL.firstOrNull { it.id == selectedId(context) }
        val order = (listOfNotNull(chosen) + ALL).distinct()
        return order.filter { it.coreVoice == null && isReady(context, it) }
            .map { JarvisTtsConfig(File(root(context), it.dir), modelOnnx = it.onnx, numThreads = 4, speed = it.speed) }
    }

    /** Фирменный голос из APK в папку моделей. Копируется один раз, неполная копия перезаписывается. */
    @Synchronized
    fun ensureBundled(context: Context) {
        val voice = ALL.first()
        if (isReady(context, voice)) return
        val target = File(root(context), voice.dir)
        val started = System.currentTimeMillis()
        runCatching {
            copyAssetTree(context, ASSET_DIR, target)
            Log.i(TAG, "bundled voice copied in ${System.currentTimeMillis() - started} ms")
        }.onFailure { Log.w(TAG, "bundled voice copy failed: ${it.message}") }
    }

    private fun copyAssetTree(context: Context, asset: String, target: File) {
        val children = context.assets.list(asset).orEmpty()
        if (children.isEmpty()) {
            target.parentFile?.mkdirs()
            val tmp = File(target.path + ".part")
            context.assets.open(asset).use { input -> tmp.outputStream().use { input.copyTo(it, 1 shl 16) } }
            tmp.renameTo(target)
            return
        }
        target.mkdirs()
        children.forEach { copyAssetTree(context, "$asset/$it", File(target, it)) }
    }
}
