package com.jarvis.app

import android.content.ComponentName
import android.content.Context
import android.content.pm.PackageManager
import com.jarvis.core.startup.UiStyle

/**
 * Значок приложения следует за выбранным интерфейсом.
 * В манифесте три псевдонима главного окна с разными значками; включён ровно один.
 */
object AppIcon {
    private const val PACKAGE = "com.jarvis.app"

    private fun alias(style: UiStyle) = when (style) {
        UiStyle.PREMIUM -> "$PACKAGE.LauncherPremium"
        UiStyle.CLASSIC -> "$PACKAGE.LauncherClassic"
        UiStyle.MODERN -> "$PACKAGE.LauncherModern"
    }

    @Volatile private var pending: UiStyle? = null
    @Volatile private var hasPending = false
    private var started = 0

    /**
     * Следить за окнами приложения: значок меняется только когда все окна ушли в фон.
     * Выключение псевдонима, через который открыто окно, закрывает это окно — раньше после смены
     * интерфейса приложение «не открывалось» (жалобы тестеров на классический интерфейс).
     */
    fun install(app: android.app.Application) {
        app.registerActivityLifecycleCallbacks(object : android.app.Application.ActivityLifecycleCallbacks {
            override fun onActivityStarted(a: android.app.Activity) { started++ }
            override fun onActivityStopped(a: android.app.Activity) {
                started = (started - 1).coerceAtLeast(0)
                if (started == 0 && hasPending) {
                    hasPending = false
                    applyNow(app, pending)
                }
            }
            override fun onActivityCreated(a: android.app.Activity, b: android.os.Bundle?) = Unit
            override fun onActivityResumed(a: android.app.Activity) = Unit
            override fun onActivityPaused(a: android.app.Activity) = Unit
            override fun onActivitySaveInstanceState(a: android.app.Activity, b: android.os.Bundle) = Unit
            override fun onActivityDestroyed(a: android.app.Activity) = Unit
        })
    }

    /** При запуске процесса: окно, ради которого он запущен, ещё не открылось — только в фоне. */
    fun applyLater(style: UiStyle?) {
        pending = style
        hasPending = true
    }

    /** Значок нужного интерфейса: сразу, если окон нет, иначе — когда приложение уйдёт в фон. */
    fun apply(context: Context, style: UiStyle?) {
        if (started > 0) {
            pending = style
            hasPending = true
            return
        }
        applyNow(context.applicationContext, style)
    }

    /** Включить значок нужного интерфейса и выключить остальные. Повторный вызов ничего не меняет. */
    private fun applyNow(context: Context, style: UiStyle?) {
        val wanted = style ?: UiStyle.MODERN
        val pm = context.packageManager
        // Сначала включаем нужный: у приложения ни на миг не пропадает значок.
        val order = listOf(wanted) + UiStyle.entries.filter { it != wanted }
        order.forEach { s ->
            val component = ComponentName(context.packageName, alias(s))
            val state = if (s == wanted) PackageManager.COMPONENT_ENABLED_STATE_ENABLED else PackageManager.COMPONENT_ENABLED_STATE_DISABLED
            runCatching {
                if (pm.getComponentEnabledSetting(component) != state) {
                    pm.setComponentEnabledSetting(component, state, PackageManager.DONT_KILL_APP)
                }
            }
        }
    }
}
