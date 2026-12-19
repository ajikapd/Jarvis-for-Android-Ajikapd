package com.jarvis.app

import android.content.Context
import android.util.Log
import kotlinx.coroutines.CoroutineExceptionHandler

/**
 * Страховка фоновых задач: необработанная ошибка в корутине (InterruptedException в очереди
 * озвучки, сбой модели, обрыв сети) раньше роняла всё приложение. Теперь она записывается
 * в журнал и в отчёт, а приложение продолжает работать. Отмена задачи сюда не попадает.
 */
object SafeCoroutines {
    @Volatile private var app: Context? = null

    fun install(context: Context) {
        app = context.applicationContext
    }

    fun handler(tag: String): CoroutineExceptionHandler = CoroutineExceptionHandler { _, e ->
        Log.e("Jarvis.Safe", "$tag: фоновая задача упала", e)
        app?.let { CrashReports.record(it, "фоновая задача «$tag» упала", e) }
    }
}
