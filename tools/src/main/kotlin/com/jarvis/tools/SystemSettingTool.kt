package com.jarvis.tools

import com.jarvis.screencontrol.launchActivity

import android.content.Context
import android.app.NotificationManager
import android.content.Intent
import android.media.AudioManager
import android.net.wifi.WifiManager
import android.os.Build
import android.provider.Settings
import com.jarvis.core.common.Tool
import com.jarvis.core.common.model.OnlineRequirement
import com.jarvis.core.common.model.ParameterType
import com.jarvis.core.common.model.RiskLevel
import com.jarvis.core.common.model.ToolCall
import com.jarvis.core.common.model.ToolDefinition
import com.jarvis.core.common.model.ToolParameter
import com.jarvis.core.common.model.ToolResult
import com.jarvis.core.common.model.ToolResultStatus
import com.jarvis.screencontrol.ActionCoordinator
import com.jarvis.screencontrol.ScreenController

/**
 * Системные настройки: wifi / bluetooth / airplane.
 * Где публичный API ограничен (Android 10+), открываем панель настроек
 * и при возможности кликаем тумблер через Accessibility.
 */
class SystemSettingTool(private val context: Context) : Tool {
    private val coordinator = ActionCoordinator(context)

    override val definition = ToolDefinition(
        id = "system.setting",
        name = "Системная настройка",
        description = "Включает или выключает Wi‑Fi, Bluetooth или режим полёта; либо открывает соответствующий экран настроек",
        parameters = listOf(
            ToolParameter(
                "name",
                "wifi, bluetooth или airplane",
                ParameterType.ENUM,
                required = true,
                allowedValues = listOf(
                    "wifi", "bluetooth", "airplane", "silent", "vibrate", "dnd", "auto_brightness",
                    "auto_rotate", "dark_mode", "battery_saver", "hotspot", "mobile_data", "vpn",
                ),
            ),
            ToolParameter(
                "value",
                "on, off или open",
                ParameterType.ENUM,
                required = false,
                allowedValues = listOf("on", "off", "open"),
            ),
        ),
        riskLevel = RiskLevel.LOW,
        onlineRequirement = OnlineRequirement.LOCAL_ONLY,
    )

    override fun execute(call: ToolCall): ToolResult {
        val name = call.arguments["name"]?.toString()?.lowercase().orEmpty()
        val value = call.arguments["value"]?.toString()?.lowercase() ?: "open"
        return when (name) {
            "wifi" -> handleWifi(call.requestId, value)
            "bluetooth" -> handleBluetooth(call.requestId, value)
            "airplane", "flight", "aero" -> handleAirplane(call.requestId, value)
            "silent", "vibrate" -> ringer(call.requestId, name, value)
            "dnd" -> doNotDisturb(call.requestId, value)
            "auto_brightness" -> systemSwitch(call.requestId, Settings.System.SCREEN_BRIGHTNESS_MODE, value, "Автояркость")
            "auto_rotate" -> systemSwitch(call.requestId, Settings.System.ACCELEROMETER_ROTATION, value, "Автоповорот")
            "vpn" -> openVpn(call.requestId, value)
            in PANELS -> openPanel(call.requestId, PANELS.getValue(name))
            in SECTIONS -> openSection(call.requestId, SECTIONS.getValue(name))
            else -> ToolResult(
                call.requestId,
                definition.id,
                ToolResultStatus.AMBIGUOUS,
                "Неизвестная настройка «$name». Доступны: wifi, bluetooth, airplane.",
            )
        }
    }

    private fun ringer(requestId: String, name: String, value: String): ToolResult {
        val audio = context.getSystemService(AudioManager::class.java)
        val wanted = when {
            value == "off" -> AudioManager.RINGER_MODE_NORMAL
            name == "vibrate" -> AudioManager.RINGER_MODE_VIBRATE
            else -> AudioManager.RINGER_MODE_SILENT
        }
        return try {
            audio.ringerMode = wanted
            if (audio.ringerMode != wanted) {
                return ToolResult(requestId, definition.id, ToolResultStatus.FAILED, "Система не изменила режим звука, сэр.")
            }
            val reply = when (wanted) {
                AudioManager.RINGER_MODE_NORMAL -> "Обычный режим, сэр."
                AudioManager.RINGER_MODE_VIBRATE -> "Только вибрация, сэр."
                else -> "Беззвучный режим, сэр."
            }
            ToolResult(requestId, definition.id, ToolResultStatus.SUCCESS, reply)
        } catch (e: SecurityException) {
            needDndAccess(requestId)
        }
    }

    private fun doNotDisturb(requestId: String, value: String): ToolResult {
        val manager = context.getSystemService(NotificationManager::class.java)
        if (!manager.isNotificationPolicyAccessGranted) return needDndAccess(requestId)
        val wanted = if (value == "off") NotificationManager.INTERRUPTION_FILTER_ALL
        else NotificationManager.INTERRUPTION_FILTER_PRIORITY
        manager.setInterruptionFilter(wanted)
        if (manager.currentInterruptionFilter != wanted) {
            return ToolResult(requestId, definition.id, ToolResultStatus.FAILED, "Система не изменила режим «Не беспокоить», сэр.")
        }
        val reply = if (value == "off") "Режим «Не беспокоить» выключен, сэр." else "Режим «Не беспокоить» включён, сэр."
        return ToolResult(requestId, definition.id, ToolResultStatus.SUCCESS, reply)
    }

    private fun needDndAccess(requestId: String): ToolResult {
        runCatching {
            context.launchActivity(
                Intent(Settings.ACTION_NOTIFICATION_POLICY_ACCESS_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            )
        }
        return ToolResult(
            requestId, definition.id, ToolResultStatus.DENIED,
            "Нужен доступ к режиму «Не беспокоить», сэр. Открыл настройки.",
        )
    }

    private fun systemSwitch(requestId: String, key: String, value: String, label: String): ToolResult {
        if (!Settings.System.canWrite(context)) {
            return ToolResult(requestId, definition.id, ToolResultStatus.DENIED, "Нет разрешения менять настройки, сэр.")
        }
        val on = value != "off"
        Settings.System.putInt(context.contentResolver, key, if (on) 1 else 0)
        val actual = Settings.System.getInt(context.contentResolver, key, -1) == if (on) 1 else 0
        if (!actual) return ToolResult(requestId, definition.id, ToolResultStatus.FAILED, "$label не удалось изменить, сэр.")
        return ToolResult(requestId, definition.id, ToolResultStatus.SUCCESS, "$label ${if (on) "включён" else "выключен"}, сэр.")
    }

    /** Эти переключатели Android приложениям не отдаёт: открываем нужную панель. */
    private fun openPanel(requestId: String, action: String): ToolResult = try {
        context.launchActivity(Intent(action).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        ToolResult(requestId, definition.id, ToolResultStatus.SUCCESS, "Открыл настройку, сэр. Переключатель за вами.")
    } catch (t: Throwable) {
        ToolResult(requestId, definition.id, ToolResultStatus.FAILED, "Не удалось открыть настройку, сэр.")
    }

    private fun openSection(requestId: String, action: String): ToolResult = try {
        context.launchActivity(Intent(action).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        ToolResult(requestId, definition.id, ToolResultStatus.SUCCESS, "Открыл настройки.")
    } catch (t: Throwable) {
        ToolResult(requestId, definition.id, ToolResultStatus.FAILED, t.message)
    }

    /**
     * Wi‑Fi: Android 10+ не даёт приложениям переключать его. Раньше открывали настройки и
     * «вслепую» жали несколько надписей подряд — тумблер мог щёлкнуть дважды (вкл → выкл),
     * а ответ всегда был «если не сработало, включите сами». Теперь: смотрим состояние,
     * открываем панель Wi‑Fi, жмём переключатель один раз и проверяем, что вышло.
     */
    private fun handleWifi(requestId: String, value: String): ToolResult {
        @Suppress("DEPRECATION")
        val wm = context.applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
        val want = when (value) { "on" -> true; "off" -> false; else -> null }
        if (want != null && wm.isWifiEnabled == want) {
            return ok(requestId, if (want) "Wi‑Fi уже включён, сэр." else "Wi‑Fi уже выключен, сэр.")
        }
        if (want != null && Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            @Suppress("DEPRECATION")
            val done = wm.setWifiEnabled(want)
            return if (done) ok(requestId, "Wi‑Fi ${if (want) "включён" else "выключен"}, сэр.")
            else ToolResult(requestId, definition.id, ToolResultStatus.FAILED, "Не удалось переключить Wi‑Fi, сэр.")
        }
        val opened = runCatching {
            context.launchActivity(Intent(Settings.Panel.ACTION_WIFI).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        }.isSuccess || coordinator.openWifiSettings().success
        if (want == null) {
            return if (opened) ok(requestId, "Открыл настройки Wi-Fi, сэр.")
            else ToolResult(requestId, definition.id, ToolResultStatus.FAILED, "Не удалось открыть настройки Wi‑Fi, сэр.")
        }
        val switched = tapSwitchAndCheck(listOf("Wi‑Fi", "Wi-Fi", "Использовать Wi‑Fi")) { wm.isWifiEnabled == want }
        return when {
            switched -> ok(requestId, "Wi‑Fi ${if (want) "включён" else "выключен"}, сэр.")
            else -> ToolResult(requestId, definition.id, ToolResultStatus.AMBIGUOUS,
                "Открыл Wi‑Fi, сэр. Переключатель нужно нажать вручную.")
        }
    }

    /**
     * Bluetooth: включить можно системным запросом (одна кнопка «Разрешить»), выключить —
     * только вручную или через спецвозможности. Сначала проверяем, может, уже как надо.
     */
    @Suppress("MissingPermission")
    private fun handleBluetooth(requestId: String, value: String): ToolResult {
        val adapter = runCatching {
            context.getSystemService(android.bluetooth.BluetoothManager::class.java)?.adapter
        }.getOrNull()
        val enabled = runCatching { adapter?.isEnabled }.getOrNull()
        val want = when (value) { "on" -> true; "off" -> false; else -> null }
        if (want != null && enabled == want) {
            return ok(requestId, if (want) "Bluetooth уже включён, сэр." else "Bluetooth уже выключен, сэр.")
        }
        if (want == true && adapter != null) {
            val asked = runCatching {
                context.launchActivity(
                    Intent(android.bluetooth.BluetoothAdapter.ACTION_REQUEST_ENABLE).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                )
            }.isSuccess
            if (asked) return ok(requestId, "Нажмите «Разрешить», сэр, — и Bluetooth включится.")
        }
        return try {
            context.launchActivity(Intent(Settings.ACTION_BLUETOOTH_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            if (want == null) return ok(requestId, "Открыл настройки Bluetooth, сэр.")
            val switched = tapSwitchAndCheck(listOf("Bluetooth", "Использовать Bluetooth")) {
                runCatching { adapter?.isEnabled }.getOrNull() == want
            }
            if (switched) ok(requestId, "Bluetooth ${if (want) "включён" else "выключен"}, сэр.")
            else ToolResult(requestId, definition.id, ToolResultStatus.AMBIGUOUS, "Открыл Bluetooth, сэр. Переключатель нужно нажать вручную.")
        } catch (t: Throwable) {
            ToolResult(requestId, definition.id, ToolResultStatus.FAILED, t.message)
        }
    }

    /**
     * VPN включает только само VPN-приложение (Android не даёт чужим нажимать «подключить»).
     * Поэтому открываем установленный VPN-клиент; если их нет — системные настройки VPN.
     * Раньше «включи впн» уходило в музыку и искало трек «впн».
     */
    private fun openVpn(requestId: String, value: String): ToolResult {
        val pm = context.packageManager
        val clients = runCatching {
            pm.queryIntentServices(Intent(android.net.VpnService.SERVICE_INTERFACE), 0)
                .map { it.serviceInfo.packageName }
                .filter { it != context.packageName }
                .distinct()
        }.getOrDefault(emptyList())
        val pkg = PREFERRED_VPN.firstOrNull { it in clients } ?: clients.firstOrNull()
        val launch = pkg?.let { pm.getLaunchIntentForPackage(it) }
        if (launch != null) {
            val label = runCatching { pm.getApplicationLabel(pm.getApplicationInfo(pkg, 0)).toString() }.getOrDefault("VPN")
            return try {
                context.launchActivity(launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                ok(
                    requestId,
                    if (value == "off") "Открыл $label, сэр. Нажмите «Отключить»."
                    else "Открыл $label, сэр. Нажмите «Подключить».",
                )
            } catch (t: Throwable) {
                ToolResult(requestId, definition.id, ToolResultStatus.FAILED, "Не удалось открыть $label, сэр.")
            }
        }
        return try {
            context.launchActivity(Intent(Settings.ACTION_VPN_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            ok(requestId, "VPN-приложение не нашёл, сэр. Открыл настройки VPN.")
        } catch (t: Throwable) {
            ToolResult(requestId, definition.id, ToolResultStatus.FAILED, "Не удалось открыть настройки VPN, сэр.")
        }
    }

    /** Один клик по первой найденной надписи (без прокрутки и долгого ожидания) и проверка результата. */
    private fun tapSwitchAndCheck(labels: List<String>, done: () -> Boolean): Boolean {
        if (!ScreenController.isAvailable()) return false
        Thread.sleep(SETTLE_MS)
        for (label in labels) {
            val r = coordinator.findAndClick(label, scrollAttempts = 0, waitTimeoutMs = 1_200L)
            if (r.success) break
        }
        repeat(CHECK_TRIES) {
            Thread.sleep(CHECK_STEP_MS)
            if (done()) return true
        }
        return false
    }

    private fun ok(requestId: String, reply: String) =
        ToolResult(requestId, definition.id, ToolResultStatus.SUCCESS, reply)

    private fun handleAirplane(requestId: String, value: String): ToolResult {
        val intent = Intent(Settings.ACTION_AIRPLANE_MODE_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return try {
            context.launchActivity(intent)
            ToolResult(
                requestId,
                definition.id,
                ToolResultStatus.AMBIGUOUS,
                "Открыл настройки режима полёта" +
                    if (value == "on" || value == "off") " — переключи тумблер." else ".",
            )
        } catch (t: Throwable) {
            ToolResult(requestId, definition.id, ToolResultStatus.FAILED, t.message)
        }
    }

    private companion object {
        /** Популярные в России клиенты — их предпочитаем, если стоят несколько VPN. */
        private val PREFERRED_VPN = listOf(
            "com.happproxy", "com.v2ray.ang", "app.hiddify.com", "org.amnezia.vpn",
            "org.outline.android.client", "com.github.dyhkwong.sagernet", "io.nekohasekai.sfa",
        )
        private const val SETTLE_MS = 900L
        private const val CHECK_TRIES = 6
        private const val CHECK_STEP_MS = 250L
        private val PANELS = mapOf(
            "dark_mode" to Settings.ACTION_DISPLAY_SETTINGS,
            "battery_saver" to Settings.ACTION_BATTERY_SAVER_SETTINGS,
            "hotspot" to Settings.ACTION_WIRELESS_SETTINGS,
            "mobile_data" to Settings.Panel.ACTION_INTERNET_CONNECTIVITY,
        )
        val SECTIONS = mapOf(
            "battery" to Intent.ACTION_POWER_USAGE_SUMMARY,
            "display" to Settings.ACTION_DISPLAY_SETTINGS,
            "sound" to Settings.ACTION_SOUND_SETTINGS,
            "storage" to Settings.ACTION_INTERNAL_STORAGE_SETTINGS,
            "apps" to Settings.ACTION_APPLICATION_SETTINGS,
            "location" to Settings.ACTION_LOCATION_SOURCE_SETTINGS,
            "notifications" to Settings.ACTION_NOTIFICATION_ASSISTANT_SETTINGS,
            "security" to Settings.ACTION_SECURITY_SETTINGS,
        )
    }
}
