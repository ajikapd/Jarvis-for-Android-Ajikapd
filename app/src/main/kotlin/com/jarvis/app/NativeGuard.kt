package com.jarvis.app

import android.content.Context
import android.util.Log

/**
 * Защита от вылетов по кругу на чужих устройствах.
 *
 * Перед опасным нативным шагом (загрузка локальной модели, генерация) ставится метка,
 * после шага она снимается. Если процесс погиб посреди шага (нативный вылет, нехватка памяти),
 * метка остаётся, и при следующем запуске шаг отключается, а не роняет приложение снова.
 */
object NativeGuard {
    private const val TAG = "Jarvis.Guard"
    const val LLAMA = "llama"
    const val VOICE_AUTOSTART = "voice_autostart"
    /** Загрузка Rust-ядра слуха: упало — дальше старый конвейер (до обновления приложения). */
    const val CORE_HEARING = "core_hearing"
    private val STEPS = listOf(LLAMA, VOICE_AUTOSTART, CORE_HEARING)

    private fun running(step: String) = "guard_running_$step"
    private fun off(step: String) = "guard_off_$step"

    fun <T> run(context: Context, step: String, block: () -> T): T {
        begin(context, step)
        try {
            return block()
        } finally {
            end(context, step)
        }
    }

    fun begin(context: Context, step: String) {
        JarvisSettings.prefs(context).edit().putBoolean(running(step), true).commit()
    }

    fun end(context: Context, step: String) {
        JarvisSettings.prefs(context).edit().remove(running(step)).commit()
    }

    fun isOff(context: Context, step: String): Boolean =
        JarvisSettings.prefs(context).getBoolean(off(step), false)

    private fun offAt(step: String) = "guard_off_at_$step"

    /** Когда приложение установлено или обновлено: новая версия может уже не падать. */
    private fun installedAt(context: Context): Long = runCatching {
        context.packageManager.getPackageInfo(context.packageName, 0).lastUpdateTime
    }.getOrDefault(0L)

    /** Человек решил попробовать снова. */
    fun reset(context: Context, step: String) {
        JarvisSettings.prefs(context).edit().remove(off(step)).remove(offAt(step)).remove(running(step)).commit()
    }

    /** При запуске: шаги, на которых прошлый процесс погиб, отключаются и попадают в отчёт. */
    fun checkAfterStart(context: Context) {
        val prefs = JarvisSettings.prefs(context)
        // Обновили приложение после отключения: даём шагу ещё один шанс.
        val updated = installedAt(context)
        STEPS.filter { prefs.getBoolean(off(it), false) && prefs.getLong(offAt(it), 0L) < updated }.forEach {
            Log.i(TAG, "step $it turned back on after an app update")
            prefs.edit().remove(off(it)).remove(offAt(it)).commit()
        }
        // Автозапуск голоса держит метку дольше: на Android 11+ считаем это вылетом,
        // только если система подтвердила падение, а не человек закрыл приложение.
        val confirmed = CrashReports.lastExitWasCrash
        // Обычный вылет Kotlin (пойман и записан CrashReports) — не вина нативного шага.
        val javaCrash = CrashReports.lastExitWasJavaCrash
        val died = STEPS.filter { prefs.getBoolean(running(it), false) }
            .filter { it != VOICE_AUTOSTART || confirmed != false }
            .filter { (it != LLAMA && it != CORE_HEARING) || !javaCrash }
            .filter { (it != LLAMA && it != CORE_HEARING) || nativeCouldKill(CrashReports.lastExitReasons) }
        prefs.edit().remove(running(VOICE_AUTOSTART)).apply {
            // Неподтверждённые метки нативных шагов снимаем, иначе шаг отключится при следующем запуске.
            remove(running(LLAMA)); remove(running(CORE_HEARING))
        }.commit()
        if (died.isEmpty()) return
        val edit = prefs.edit()
        died.forEach { step ->
            edit.remove(running(step)).putBoolean(off(step), true).putLong(offAt(step), System.currentTimeMillis())
            Log.w(TAG, "step $step killed the process last time, turned off")
            CrashReports.record(context, "шаг «$step» уронил приложение и отключён", IllegalStateException("guard:$step"))
        }
        edit.commit()
    }

    /**
     * Модель грузится в фоне долго, и процесс часто гибнет в это время по чужой вине:
     * служба голоса не успела выйти на передний план (Java-вылет), зависание окна,
     * система выгрузила фон. Модель виновата, только если был нативный вылет
     * или нехватка памяти. На Android ниже 11 причина неизвестна — по-старому.
     */
    private fun llamaCouldKill(reasons: Set<Int>?): Boolean {
        if (reasons == null || android.os.Build.VERSION.SDK_INT < android.os.Build.VERSION_CODES.R) return true
        return reasons.any {
            it == android.app.ApplicationExitInfo.REASON_CRASH_NATIVE ||
                it == android.app.ApplicationExitInfo.REASON_LOW_MEMORY ||
                it == android.app.ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE
        }
    }

    /**
     * Нативный шаг (модель, ядро слуха) виноват, только если система записала нативный вылет или
     * нехватку памяти. Процесс часто гибнет в это время по чужой вине: зависание, заморозка фона,
     * выгрузка системой. На Android ниже 11 причина неизвестна — считаем по-старому.
     * (Из исправлений второго разработчика для Pro.)
     */
    private fun nativeCouldKill(reasons: Set<Int>?): Boolean {
        if (reasons == null || android.os.Build.VERSION.SDK_INT < android.os.Build.VERSION_CODES.R) return true
        return reasons.any {
            it == android.app.ApplicationExitInfo.REASON_CRASH_NATIVE ||
                it == android.app.ApplicationExitInfo.REASON_LOW_MEMORY ||
                it == android.app.ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE
        }
    }
}
