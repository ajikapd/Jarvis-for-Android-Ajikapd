package com.jarvis.tools

import com.jarvis.screencontrol.launchActivity

import android.app.ActivityManager
import android.content.Context
import android.content.Intent
import android.net.Uri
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
import com.jarvis.core.nlp.Transliterator
import com.jarvis.screencontrol.ActionCoordinator
import com.jarvis.screencontrol.ScreenController

/**
 * Управление приложениями:
 * - open / list
 * - minimize (Home) — «закрой/сверни»
 * - force_stop — killBackgroundProcesses + экран «О приложении» (CONFIRM в orchestrator)
 */
class LauncherTool(private val context: Context) : Tool {

    private val coordinator by lazy { ActionCoordinator(context) }

    override val definition = ToolDefinition(
        id = "launcher",
        name = "Приложения",
        description = "Открыть, свернуть (Home), принудительно остановить или перечислить приложения",
        parameters = listOf(
            ToolParameter(
                "action",
                "open, list, minimize/close или force_stop",
                ParameterType.ENUM,
                required = false,
                allowedValues = listOf("open", "list", "minimize", "close", "force_stop"),
            ),
            ToolParameter(
                name = "app",
                description = "Название приложения (для open/minimize/force_stop)",
                type = ParameterType.STRING,
                required = false,
            ),
        ),
        riskLevel = RiskLevel.SAFE,
        onlineRequirement = OnlineRequirement.LOCAL_ONLY,
        requiredPermissions = listOf("android.permission.KILL_BACKGROUND_PROCESSES"),
    )

    override fun execute(call: ToolCall): ToolResult {
        val action = call.arguments["action"]?.toString()?.lowercase()
            ?: if (call.arguments["app"] != null) "open" else "list"
        return when (action) {
            "list" -> listApps(call.requestId)
            "minimize", "close" -> minimizeApp(call.requestId, call.arguments["app"]?.toString())
            "force_stop", "forcestop", "kill" -> forceStopApp(call.requestId, call.arguments["app"]?.toString())
            else -> openApp(call.requestId, call.arguments["app"]?.toString())
        }
    }

    private fun openApp(requestId: String, queryRaw: String?): ToolResult {
        val query = queryRaw?.lowercase()?.trim()
            ?.removePrefix("в ")?.removePrefix("во ")?.removePrefix("на ")
            ?.takeUnless { it in OPEN_VERBS }
        if (query.isNullOrBlank()) {
            return ToolResult(requestId, definition.id, ToolResultStatus.AMBIGUOUS, "Что открыть, сэр?")
        }
        settingsSection(query)?.let { (action, name) ->
            return runCatching {
                context.launchActivity(Intent(action))
                ToolResult(requestId, definition.id, ToolResultStatus.SUCCESS, "Готово.")
            }.getOrElse { ToolResult(requestId, definition.id, ToolResultStatus.FAILED, "Не удалось открыть настройки: $name.") }
        }
        return try {
            val pm = context.packageManager
            val intent = resolvePackage(query)?.let { pm.getLaunchIntentForPackage(it) }
            if (intent == null) {
                ToolResult(requestId, definition.id, ToolResultStatus.FAILED, notFound(query))
            } else {
                val pkg = intent.component?.packageName ?: "приложение"
                intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                // Из фона окно открывает служба спец. возможностей (ей это разрешено), иначе — само приложение.
                if (!ScreenController.startActivity(Intent(intent))) context.startActivity(intent)
                if (ScreenController.isAvailable()) {
                    // Дождаться появления пакета на экране (HyperOS race); не появился — ещё раз напрямую.
                    if (!coordinator.waitForPackage(pkg, timeoutMs = 3_500L).success &&
                        ScreenController.activePackageName() != pkg
                    ) {
                        runCatching { context.startActivity(intent) }
                        if (!coordinator.waitForPackage(pkg, timeoutMs = 2_000L).success &&
                            ScreenController.activePackageName() != pkg
                        ) {
                            return ToolResult(requestId, definition.id, ToolResultStatus.FAILED, blockedHint())
                        }
                    }
                } else {
                    Thread.sleep(800)
                    // Без спец. возможностей проверить нечем; про известный запрет Xiaomi — честно.
                    if (!com.jarvis.onboarding.PermissionsHelper.canStartFromBackground(context) && !appInForeground()) {
                        return ToolResult(requestId, definition.id, ToolResultStatus.FAILED, blockedHint())
                    }
                }
                ToolResult(
                    requestId,
                    definition.id,
                    ToolResultStatus.SUCCESS,
                    "Готово.",
                    mapOf("app" to pkg),
                )
            }
        } catch (t: Throwable) {
            ToolResult(requestId, definition.id, ToolResultStatus.FAILED, t.message)
        }
    }

    /** «настройки батареи», «настройки звука»… — сразу нужный раздел системных настроек. */
    private fun settingsSection(query: String): Pair<String, String>? {
        // «настройки звука», «покажи мне настройки батареи»
        if (!query.contains("настройк")) return null
        val rest = query.substringAfter("настройк").substringAfter(' ', "")
        return when {
            rest.isBlank() -> null
            rest.contains("батар") || rest.contains("аккумулят") || rest.contains("заряд") -> Intent.ACTION_POWER_USAGE_SUMMARY to "батарея"
            rest.contains("звук") || rest.contains("громкост") -> android.provider.Settings.ACTION_SOUND_SETTINGS to "звук"
            rest.contains("экран") || rest.contains("дисплей") || rest.contains("яркост") -> android.provider.Settings.ACTION_DISPLAY_SETTINGS to "экран"
            rest.contains("памят") || rest.contains("хранилищ") -> android.provider.Settings.ACTION_INTERNAL_STORAGE_SETTINGS to "память"
            rest.contains("приложен") -> android.provider.Settings.ACTION_APPLICATION_SETTINGS to "приложения"
            rest.contains("геолокац") || rest.contains("местополож") || rest.contains("gps") -> android.provider.Settings.ACTION_LOCATION_SOURCE_SETTINGS to "местоположение"
            rest.contains("вайфа") || rest.contains("wi") || rest.contains("вай-фа") -> android.provider.Settings.ACTION_WIFI_SETTINGS to "Wi-Fi"
            rest.contains("блют") || rest.contains("bluetooth") -> android.provider.Settings.ACTION_BLUETOOTH_SETTINGS to "Bluetooth"
            rest.contains("безопасн") -> android.provider.Settings.ACTION_SECURITY_SETTINGS to "безопасность"
            rest.contains("язык") -> android.provider.Settings.ACTION_LOCALE_SETTINGS to "язык"
            rest.contains("дат") || rest.contains("врем") -> android.provider.Settings.ACTION_DATE_SETTINGS to "дата и время"
            rest.contains("спец") -> android.provider.Settings.ACTION_ACCESSIBILITY_SETTINGS to "спец. возможности"
            else -> null
        }
    }

    /** Окно Джарвиса сейчас на экране (тогда запрет «окон из фона» не мешает). */
    private fun appInForeground(): Boolean = runCatching {
        val am = context.getSystemService(android.app.ActivityManager::class.java)
        am.runningAppProcesses?.any {
            it.pid == android.os.Process.myPid() &&
                it.importance == android.app.ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND
        } == true
    }.getOrDefault(true)

    private fun blockedHint(): String =
        if (com.jarvis.onboarding.PermissionsHelper.isXiaomi()) {
            "Не получилось открыть, сэр: Xiaomi не даёт мне открывать окна из фона. " +
                "Разрешите «Отображать всплывающие окна в фоне»: Настройки → Приложения → Jarvis → Другие разрешения."
        } else {
            "Не получилось открыть, сэр: система не дала открыть окно из фона. " +
                "Включите Джарвису «Поверх других приложений» или спец. возможности."
        }

    private fun listApps(requestId: String): ToolResult {
        val pm = context.packageManager
        val main = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
        val labels = pm.queryIntentActivities(main, 0)
            .mapNotNull { it.loadLabel(pm)?.toString() }
            .distinct()
            .sorted()
        return ToolResult(
            requestId,
            definition.id,
            ToolResultStatus.SUCCESS,
            "Установлено приложений: ${labels.size}. Например: ${labels.take(12).joinToString(", ")}",
            mapOf("count" to labels.size),
        )
    }

    /** Свернуть на Home (не kill). */
    private fun minimizeApp(requestId: String, queryRaw: String?): ToolResult {
        val home = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_HOME)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        context.startActivity(home)
        if (ScreenController.isAvailable()) {
            ScreenController.globalAction("home")
        }
        val name = queryRaw?.takeIf { it.isNotBlank() } ?: "приложение"
        return ToolResult(
            requestId,
            definition.id,
            ToolResultStatus.SUCCESS,
            "Свернул.",
            mapOf("action" to "minimize"),
        )
    }

    /**
     * Best-effort force stop: killBackgroundProcesses + экран деталей приложения
     * (полный force-stop без system UID недоступен сторонним приложениям).
     */
    private fun forceStopApp(requestId: String, queryRaw: String?): ToolResult {
        val query = queryRaw?.lowercase()?.trim()
        if (query.isNullOrBlank()) {
            return ToolResult(
                requestId, definition.id, ToolResultStatus.AMBIGUOUS,
                "Какое приложение принудительно закрыть?",
            )
        }
        val pkg = resolvePackage(query)
            ?: return ToolResult(
                requestId, definition.id, ToolResultStatus.FAILED,
                notFound(query),
            )
        return try {
            val am = context.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
            @Suppress("DEPRECATION")
            am.killBackgroundProcesses(pkg)
            // Открыть «О приложении», чтобы пользователь/дальнейший UI мог нажать «Остановить»
            val details = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS).apply {
                data = Uri.parse("package:$pkg")
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            context.startActivity(details)
            if (ScreenController.isAvailable()) {
                coordinator.waitForPackage(pkg, timeoutMs = 2_500L)
            }
            ToolResult(
                requestId,
                definition.id,
                ToolResultStatus.SUCCESS,
                "Остановил фоновые процессы «$pkg» и открыл сведения о приложении. " +
                    "Полный force-stop — кнопкой «Остановить» в настройках (ограничение Android).",
                mapOf("action" to "force_stop", "app" to pkg),
            )
        } catch (t: Throwable) {
            ToolResult(requestId, definition.id, ToolResultStatus.FAILED, t.message)
        }
    }

    /**
     * Пакет по названию: точный пакет, затем синоним человека, затем название приложения
     * (сначала точное, потом по звучанию: «ватсапп бизнес» → WhatsApp Business).
     */
    fun resolvePackage(query: String): String? {
        resolveExact(query)?.let { return it }
        // «открой ютуб музыку» → «youtube музыка»: названия приложений — в именительном падеже.
        val nominative = AppNameCase.nominative(query)
        if (nominative != query) resolveExact(nominative)?.let { return it }
        return null
    }

    /** Обучение не превращает лучший нечёткий вариант в осознанный выбор человека. */
    fun learningCandidates(query: String): List<Pair<String, String>> {
        fun key(s: String) = s.lowercase().replace('ё', 'е').trim().replace(Regex("\\s+"), " ")
        val q = key(query)
        if (q.isBlank()) return emptyList()
        val forms = setOf(q, key(AppNameCase.nominative(q)))
        val apps = launcherApps()
        if (context.packageManager.getLaunchIntentForPackage(query) != null) {
            return listOf(query to (apps.firstOrNull { it.first == query }?.second ?: query))
        }
        val exact = apps.filter { key(it.second) in forms }
        if (exact.isNotEmpty()) return exact.distinctBy { it.first }
        val families = com.jarvis.core.common.AppFamilies.packagesFor(q).toSet()
        return apps.filter { it.first in families }.distinctBy { it.first }
    }

    private fun resolveExact(query: String): String? {
        val pm = context.packageManager
        if (runCatching { pm.getLaunchIntentForPackage(query) }.getOrNull() != null) return query
        AppAliases(context).resolve(query)?.let { pkg ->
            if (pm.getLaunchIntentForPackage(pkg) != null) return pkg
        }
        findByLabel(query)?.component?.packageName?.let { return it }
        com.jarvis.core.common.AppFamilies.packagesFor(query)
            .firstOrNull { pm.getLaunchIntentForPackage(it) != null }?.let { return it }
        val apps = launcherApps()
        // «Карты» от Яндекса находятся и по «яндекс карты»: бренд берётся из имени пакета.
        val branded = apps.mapNotNull { (pkg, label) -> AppMatcher.brandOf(pkg)?.let { pkg to "$it $label" } }
        return AppMatcher.best(query, apps + branded)
    }

    private fun notFound(query: String) =
        "Не нашёл приложение «$query». Если оно называется иначе, добавьте синоним: «Ещё → Приложения»."

    /**
     * Все приложения с иконкой: (пакет, название). Названия грузятся долго (сотни обращений
     * к системе), а звали это и с главного потока — окно висло. Поэтому список держим в памяти:
     * устаревший отдаём сразу, а свежий подгружаем в фоне. Ждать приходится только при самом
     * первом обращении, если прогрев при запуске ещё не успел.
     */
    fun launcherApps(): List<Pair<String, String>> {
        val cached = cachedApps ?: return loadApps(context)
        if (android.os.SystemClock.elapsedRealtime() - cachedAt >= APPS_TTL_MS) refreshInBackground(context)
        return cached
    }

    private fun findByLabel(query: String): Intent? = runCatching {
        val pm = context.packageManager
        val appName = query.replaceFirstChar { it.uppercase() }
        val q = normalizeName(query)

        // Из кэша: loadLabel() по всем приложениям на каждую команду — секунды на телефоне с сотней приложений.
        launcherApps()
            .asSequence()
            .map { (pkg, label) -> Triple(pkg, label, normalizeName(label)) }
            .map { (pkg, label, norm) ->
                val score = matchScore(query, appName, q, label, norm)
                Triple(pkg, label, score)
            }
            .filter { it.third >= STRONG_MATCH }
            .maxByOrNull { it.third }
            ?.let { (pkg, _, _) -> pm.getLaunchIntentForPackage(pkg) }
    }.getOrNull()

    private fun matchScore(
        rawQuery: String,
        capitalized: String,
        normalizedQuery: String,
        label: String,
        normalizedLabel: String,
    ): Int {
        if (label.isBlank()) return 0
        val lc = label.lowercase()
        val qlc = rawQuery.lowercase()
        return when {
            lc == qlc -> 100
            normalizedLabel == normalizedQuery && normalizedQuery.isNotEmpty() -> 95
            lc.startsWith(qlc) || lc.contains(qlc) -> 80
            normalizedLabel.contains(normalizedQuery) && normalizedQuery.isNotEmpty() -> 70
            label.startsWith(capitalized, ignoreCase = true) -> 60
            else -> 0
        }
    }

    private fun normalizeName(value: String): String = Transliterator.compareKey(value)

    companion object {
        private const val APPS_TTL_MS = 30_000L
        @Volatile private var cachedApps: List<Pair<String, String>>? = null
        @Volatile private var cachedAt = 0L

        private val refreshing = java.util.concurrent.atomic.AtomicBoolean(false)

        private fun loadApps(context: Context): List<Pair<String, String>> {
            val fresh = runCatching {
                val pm = context.packageManager
                val main = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
                pm.queryIntentActivities(main, 0)
                    .map { it.activityInfo.packageName to (it.loadLabel(pm)?.toString() ?: "") }
                    .filter { it.second.isNotBlank() }
                    .distinctBy { it.first }
            }.getOrDefault(emptyList())
            if (fresh.isNotEmpty()) {
                cachedApps = fresh
                cachedAt = android.os.SystemClock.elapsedRealtime()
            }
            return fresh
        }

        private fun refreshInBackground(context: Context) {
            if (!refreshing.compareAndSet(false, true)) return
            val app = context.applicationContext
            Thread({
                try { loadApps(app) } finally { refreshing.set(false) }
            }, "jarvis-apps").start()
        }

        /** Заранее, в фоне: чтобы первый «открой …» и экран синонимов не ждали. */
        fun warmUp(context: Context) = refreshInBackground(context)

        val OPEN_VERBS = setOf("открой", "запусти", "открыть", "запустить", "приложение")
        const val STRONG_MATCH = 80
    }
}
