package com.jarvis.app

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings

/**
 * Android 13+ для приложений не из магазина прячет специальные возможности и доступ
 * к уведомлениям за окном «Настройки с ограниченным доступом». Снять его можно только вручную:
 * «О приложении» → ⋮ → «Разрешить ограниченные настройки». Объясняем это до перехода.
 */
object RestrictedSettingsHelp {
    const val TEXT =
        "Если Android покажет «Настройки с ограниченным доступом» или переключатель будет серым:\n\n" +
            "1. Попробуйте включить доступ один раз: так телефон «разблокирует» пункт.\n" +
            "2. Откройте «О приложении» Jarvis (кнопка ниже).\n" +
            "3. Нажмите ⋮ вверху справа → «Разрешить ограниченные настройки». " +
            "На Realme и OPPO он называется «Разрешить запрещённые настройки», на некоторых телефонах — «Разрешить доступ к настройкам».\n" +
            "4. Вернитесь сюда и включите доступ снова.\n\n" +
            "Если пункта ⋮ нет, подождите 1–2 минуты после установки и повторите."

    fun thenOpen(activity: Activity, open: () -> Unit) {
        // Подсказка нужна, только если блокировка действует (Android 13+, не из магазина, ещё не снята).
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            !com.jarvis.onboarding.PermissionsHelper.restrictedSettingsBlocked(activity)
        ) {
            open()
            return
        }
        AlertDialog.Builder(activity)
            .setTitle("Если доступ заблокирован")
            .setMessage(TEXT)
            .setPositiveButton("Продолжить") { _, _ -> open() }
            .setNeutralButton("О приложении") { _, _ -> openAppInfo(activity) }
            .show()
    }

    fun openAppInfo(activity: Activity) {
        com.jarvis.onboarding.PermissionsHelper.openAppDetailSettings(activity)
    }
}
