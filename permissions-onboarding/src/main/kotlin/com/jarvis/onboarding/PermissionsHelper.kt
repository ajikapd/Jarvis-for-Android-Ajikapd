package com.jarvis.onboarding

import android.Manifest
import android.app.AppOpsManager
import android.app.role.RoleManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import androidx.core.content.ContextCompat

/**
 * Утилиты для проверки и запроса разрешений/настроек, критичных
 * для фоновой работы на HyperOS 3.0 (Android 16).
 *
 * Онбординг-экран вызывает эти методы последовательно, а если
 * разрешение не выдано — открывает нужный экран System Settings
 * через explicit Intent.
 */
object PermissionsHelper {

    // ── Доступные runtime-разрешения ──────────────────────────────────

    fun isAudioRecordGranted(context: Context): Boolean =
        ContextCompat.checkSelfPermission(
            context, Manifest.permission.RECORD_AUDIO
        ) == android.content.pm.PackageManager.PERMISSION_GRANTED

    /** Android 13+: нужно для показа уведомления Foreground Service. */
    fun isPostNotificationsGranted(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return true
        return ContextCompat.checkSelfPermission(
            context, Manifest.permission.POST_NOTIFICATIONS
        ) == android.content.pm.PackageManager.PERMISSION_GRANTED
    }

    fun audioRecordPermission() = Manifest.permission.RECORD_AUDIO

    fun postNotificationsPermission(): String? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU)
            Manifest.permission.POST_NOTIFICATIONS
        else null

    // ── Системные настройки (экраны) ─────────────────────────────────

    /** Draws overlay (SYSTEM_ALERT_WINDOW). */
    fun canDrawOverlays(context: Context): Boolean =
        Settings.canDrawOverlays(context)

    fun openOverlaySettings(context: Context) {
        openFirst(
            context,
            Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, pkgUri(context)),
            Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION),
        )
    }

    /** Battery optimization whitelisting. */
    fun isIgnoringBatteryOptimizations(context: Context): Boolean {
        val pm = context.getSystemService(Context.POWER_SERVICE) as PowerManager
        return pm.isIgnoringBatteryOptimizations(context.packageName)
    }

    /**
     * Сначала системный вопрос «Разрешить работу в фоне?» прямо для Джарвиса (одна кнопка),
     * если прошивка его не умеет — общий список оптимизации батареи.
     */
    fun openBatteryOptimizationSettings(context: Context) {
        @Suppress("BatteryLife")
        openFirst(
            context,
            Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, pkgUri(context)),
            Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS),
        )
    }

    /** Accessibility Service — ручная активация пользователем. */
    fun isAccessibilityServiceEnabled(context: Context, serviceClass: Class<*>): Boolean {
        val serviceName = "${context.packageName}/${serviceClass.name}"
        val enabledServices = Settings.Secure.getString(
            context.contentResolver,
            Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES
        ) ?: return false
        return enabledServices.split(":").any { it.equals(serviceName, ignoreCase = true) }
    }

    fun openAccessibilitySettings(context: Context) {
        openFirst(context, Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
    }

    // ── Автозапуск у разных фирм ──────────────────────────────────────

    /**
     * Экраны «Автозапуск» / «Запуск в фоне» оболочек. У чистого Android (Pixel, Motorola, Nokia…)
     * такого экрана нет и не нужен; у Xiaomi, Huawei, Honor, Oppo, Realme, OnePlus, Vivo, Samsung,
     * Tecno/Infinix и др. без него служба слуха может не подняться после перезагрузки.
     */
    private val AUTOSTART = listOf(
        "com.miui.securitycenter" to "com.miui.permcenter.autostart.AutoStartManagementActivity",
        "com.huawei.systemmanager" to "com.huawei.systemmanager.startupmgr.ui.StartupNormalAppListActivity",
        "com.huawei.systemmanager" to "com.huawei.systemmanager.optimize.process.ProtectActivity",
        "com.huawei.systemmanager" to "com.huawei.systemmanager.appcontrol.activity.StartupAppControlActivity",
        "com.hihonor.systemmanager" to "com.hihonor.systemmanager.startupmgr.ui.StartupNormalAppListActivity",
        "com.coloros.safecenter" to "com.coloros.safecenter.permission.startup.StartupAppListActivity",
        "com.coloros.safecenter" to "com.coloros.safecenter.startupapp.StartupAppListActivity",
        "com.oplus.safecenter" to "com.oplus.safecenter.permission.startup.StartupAppListActivity",
        "com.oppo.safe" to "com.oppo.safe.permission.startup.StartupAppListActivity",
        "com.oneplus.security" to "com.oneplus.security.chainlaunch.view.ChainLaunchAppListActivity",
        "com.vivo.permissionmanager" to "com.vivo.permissionmanager.activity.BgStartUpManagerActivity",
        "com.iqoo.secure" to "com.iqoo.secure.ui.phoneoptimize.BgStartUpManager",
        "com.iqoo.secure" to "com.iqoo.secure.ui.phoneoptimize.AddWhiteListActivity",
        "com.samsung.android.lool" to "com.samsung.android.sm.battery.ui.BatteryActivity",
        "com.samsung.android.sm" to "com.samsung.android.sm.battery.ui.BatteryActivity",
        "com.transsion.phonemaster" to "com.cyin.himgr.autostart.AutoStartActivity",
        "com.asus.mobilemanager" to "com.asus.mobilemanager.autostart.AutoStartActivity",
        "com.asus.mobilemanager" to "com.asus.mobilemanager.MainActivity",
        "com.letv.android.letvsafe" to "com.letv.android.letvsafe.AutobootManageActivity",
        "com.meizu.safe" to "com.meizu.safe.permission.SmartBGActivity",
        "com.evenwell.powersaving.g3" to "com.evenwell.powersaving.g3.exception.PowerSaverExceptionActivity",
    )

    private fun autoStartIntents(context: Context): List<Intent> =
        AUTOSTART.map { (pkg, cls) -> Intent().setClassName(pkg, cls) }
            .filter { resolves(context, it) }

    /** На этом телефоне есть отдельный экран автозапуска (иначе пункт в онбординге не нужен). */
    fun hasAutoStartSettings(context: Context): Boolean = autoStartIntents(context).isNotEmpty()

    /** Реально ли приложение подписано на boot-события (а не просто открывало экран настроек). */
    fun isBootReceiverSubscribed(context: Context, action: String = Intent.ACTION_BOOT_COMPLETED): Boolean {
        val pm = context.packageManager
        val receivers = runCatching { pm.queryBroadcastReceivers(Intent(action), 0) }.getOrDefault(emptyList())
        return receivers.any { it.activityInfo?.packageName == context.packageName && it.activityInfo?.enabled != false }
    }

    /** Состояние автозапуска без фиктивного «пользователь заходил». */
    data class AutoStartStatus(
        val oemScreenAvailable: Boolean,
        val bootSubscribed: Boolean,
        val oemVisited: Boolean,
        val ready: Boolean,
    )

    /**
     * Проверка автозапуска: подписка на boot-события + наличие OEM-настроек; OEM-экран считаем
     * пройденным только если пользователь его открывал И boot-подписка реально есть.
     */
    fun autoStartStatus(context: Context, oemVisited: Boolean): AutoStartStatus {
        val oem = hasAutoStartSettings(context)
        val boot = isBootReceiverSubscribed(context)
        return AutoStartStatus(oem, boot, oemVisited, boot && (!oem || oemVisited))
    }

    /** Название оболочки для подписи пункта: «MIUI», «EMUI», «ColorOS»… */
    fun vendorName(): String {
        val m = Build.MANUFACTURER.lowercase()
        return when {
            m.contains("xiaomi") || m.contains("redmi") || m.contains("poco") -> "Xiaomi"
            m.contains("huawei") -> "Huawei"
            m.contains("honor") -> "Honor"
            m.contains("oppo") || m.contains("realme") || m.contains("oneplus") -> Build.MANUFACTURER.replaceFirstChar { it.uppercase() }
            m.contains("vivo") -> "Vivo"
            m.contains("samsung") -> "Samsung"
            m.contains("tecno") || m.contains("infinix") || m.contains("itel") -> Build.MANUFACTURER.replaceFirstChar { it.uppercase() }
            else -> Build.MANUFACTURER.replaceFirstChar { it.uppercase() }
        }
    }

    /** Экран автозапуска оболочки; если его нет — «О приложении» (там «Батарея» / «Автозапуск»). */
    fun openAutoStartSettings(context: Context) {
        openFirst(context, *autoStartIntents(context).toTypedArray())
    }

    /** Fallback: opens app detail settings screen. */
    fun openAppDetailSettings(context: Context) {
        openFirst(context)
    }

    // ── Безопасный запуск системных экранов ───────────────────────────

    private fun pkgUri(context: Context): Uri = Uri.parse("package:${context.packageName}")

    private fun resolves(context: Context, intent: Intent): Boolean =
        runCatching { intent.resolveActivity(context.packageManager) != null }.getOrDefault(false)

    /**
     * Открыть первый экран, который есть на этой прошивке. Не нашлось или прошивка запретила —
     * «О приложении», затем общие настройки. Никогда не роняет приложение (у части оболочек
     * стандартных экранов нет: Android Go, планшеты, корпоративные профили).
     */
    fun openFirst(context: Context, vararg intents: Intent): Boolean {
        val all = intents.toList() + listOf(
            Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, pkgUri(context)),
            Intent(Settings.ACTION_SETTINGS),
        )
        for (intent in all) {
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            try {
                context.startActivity(intent)
                return true
            } catch (_: Exception) {
                // следующий вариант
            }
        }
        return false
    }

    // ── Xiaomi: «Отображать всплывающие окна, когда запущено в фоне» ──

    fun isXiaomi(): Boolean = Build.MANUFACTURER.lowercase().let {
        it.contains("xiaomi") || it.contains("redmi") || it.contains("poco")
    }

    /**
     * MIUI/HyperOS без этого разрешения молча не дают приложению из фона открыть окно:
     * «открой камеру» отвечает «открываю», а ничего не открывается. Проверка — по служебной
     * операции MIUI 10021; не удалось проверить — считаем, что разрешено (не пугаем зря).
     */
    fun canStartFromBackground(context: Context): Boolean {
        if (!isXiaomi()) return true
        return runCatching {
            val ops = context.getSystemService(Context.APP_OPS_SERVICE) as AppOpsManager
            val m = AppOpsManager::class.java.getMethod(
                "checkOpNoThrow", Int::class.javaPrimitiveType, Int::class.javaPrimitiveType, String::class.java,
            )
            (m.invoke(ops, MIUI_OP_BACKGROUND_START, android.os.Process.myUid(), context.packageName) as Int) ==
                AppOpsManager.MODE_ALLOWED
        }.getOrDefault(true)
    }

    /** Экран «Другие разрешения» MIUI для Джарвиса (там «Всплывающие окна в фоне»). */
    fun openBackgroundStartSettings(context: Context) {
        val pkg = context.packageName
        openFirst(
            context,
            Intent("miui.intent.action.APP_PERM_EDITOR")
                .setClassName("com.miui.securitycenter", "com.miui.permcenter.permissions.PermissionsEditorActivity")
                .putExtra("extra_pkgname", pkg),
            Intent("miui.intent.action.APP_PERM_EDITOR")
                .setClassName("com.miui.securitycenter", "com.miui.permcenter.permissions.AppPermissionsEditorActivity")
                .putExtra("extra_pkgname", pkg),
            Intent("miui.intent.action.APP_PERM_EDITOR").putExtra("extra_pkgname", pkg),
        )
    }

    private const val MIUI_OP_BACKGROUND_START = 10021

    /**
     * Android 13+: приложению, поставленному из файла (не из магазина), система не даёт включить
     * спец. возможности и доступ к уведомлениям, пока вручную не нажать «⋮ → Разрешить ограниченные
     * настройки». true — блокировка действует (подсказку показывать), false — не нужна.
     * (Перенесено из исправлений второго разработчика.)
     */
    fun restrictedSettingsBlocked(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return false
        val appOps = context.getSystemService(Context.APP_OPS_SERVICE) as? AppOpsManager
        val mode = runCatching {
            appOps?.unsafeCheckOpNoThrow("android:access_restricted_settings", context.applicationInfo.uid, context.packageName)
        }.getOrNull()
        if (mode != null) return mode != AppOpsManager.MODE_ALLOWED && mode != AppOpsManager.MODE_DEFAULT
        val installer = runCatching {
            context.packageManager.getInstallSourceInfo(context.packageName).installingPackageName
        }.getOrNull()
        return installer !in STORE_INSTALLERS
    }

    private val STORE_INSTALLERS = setOf(
        "com.android.vending", "com.xiaomi.market", "com.huawei.appmarket",
        "com.heytap.market", "com.sec.android.app.samsungapps", "ru.vk.store",
    )

    /**
     * После отказа без «спросить снова» Android больше не показывает окно запроса, и кнопка «молчит».
     * Тогда открываем настройки приложения. true — открыли.
     */
    fun openSettingsIfBlocked(activity: android.app.Activity, permission: String): Boolean {
        if (activity.checkSelfPermission(permission) == android.content.pm.PackageManager.PERMISSION_GRANTED) return false
        if (activity.shouldShowRequestPermissionRationale(permission)) return false
        return openFirst(activity)
    }

    /** Notification Listener Service. */
    fun isNotificationListenerEnabled(context: Context): Boolean {
        val flat = Settings.Secure.getString(
            context.contentResolver,
            "enabled_notification_listeners",
        ) ?: return false
        return flat.split(":").any { it.substringBefore('/') == context.packageName }
    }

    fun openNotificationListenerSettings(context: Context) {
        openFirst(context, Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
    }

    /** PACKAGE_USAGE_STATS (специальный AppOps, не runtime). */
    fun isUsageAccessGranted(context: Context): Boolean {
        val appOps = context.getSystemService(Context.APP_OPS_SERVICE) as? AppOpsManager
            ?: return false
        val mode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            appOps.unsafeCheckOpNoThrow(
                AppOpsManager.OPSTR_GET_USAGE_STATS,
                android.os.Process.myUid(),
                context.packageName,
            )
        } else {
            @Suppress("DEPRECATION")
            appOps.checkOpNoThrow(
                AppOpsManager.OPSTR_GET_USAGE_STATS,
                android.os.Process.myUid(),
                context.packageName,
            )
        }
        return mode == AppOpsManager.MODE_ALLOWED
    }

    fun openUsageAccessSettings(context: Context) {
        openFirst(context, Intent(Settings.ACTION_USAGE_ACCESS_SETTINGS))
    }

    /** ROLE_ASSISTANT / цифровой помощник (VoiceInteractionService или ACTION_ASSIST). */
    fun isAssistantRoleHeld(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return false
        val rm = context.getSystemService(RoleManager::class.java) ?: return false
        return runCatching { rm.isRoleHeld(RoleManager.ROLE_ASSISTANT) }.getOrDefault(false)
    }

    fun isAssistantRoleAvailable(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return false
        val rm = context.getSystemService(RoleManager::class.java) ?: return false
        return runCatching { rm.isRoleAvailable(RoleManager.ROLE_ASSISTANT) }.getOrDefault(false)
    }

    /** Открывает экран выбора голосового ввода / цифрового помощника. */
    fun openAssistantPickerSettings(context: Context) {
        val intents = listOf(
            Intent(Settings.ACTION_VOICE_INPUT_SETTINGS),
            Intent("android.settings.VOICE_INPUT_SETTINGS"),
            Intent(Settings.ACTION_MANAGE_DEFAULT_APPS_SETTINGS),
        )
        openFirst(context, *intents.toTypedArray())
    }

    /** WRITE_SETTINGS (яркость и др.). */
    fun canWriteSettings(context: Context): Boolean =
        Settings.System.canWrite(context)

    fun openWriteSettings(context: Context) {
        openFirst(context, Intent(Settings.ACTION_MANAGE_WRITE_SETTINGS, pkgUri(context)))
    }

    fun contactsPermission() = Manifest.permission.READ_CONTACTS
    fun callPermission() = Manifest.permission.CALL_PHONE
    fun smsPermission() = Manifest.permission.SEND_SMS
    fun calendarPermission() = Manifest.permission.WRITE_CALENDAR

    fun isPermissionGranted(context: Context, permission: String): Boolean =
        ContextCompat.checkSelfPermission(context, permission) ==
            android.content.pm.PackageManager.PERMISSION_GRANTED
}