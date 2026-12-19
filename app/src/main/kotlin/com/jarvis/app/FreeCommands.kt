package com.jarvis.app

import android.content.Context
import android.content.Intent
import android.os.SystemClock
import com.jarvis.core.common.model.*
import com.jarvis.core.event.AssistantEvent
import com.jarvis.core.event.JarvisEvents
import com.jarvis.core.routines.*
import com.jarvis.screencontrol.DemonstratedTap
import com.jarvis.screencontrol.ScreenController
import com.jarvis.screencontrol.launchActivity
import com.jarvis.tools.DurableTimer
import com.jarvis.tools.LauncherTool
import org.json.JSONArray
import org.json.JSONObject

/** Android-адаптер: Rust владеет командами и запусками, здесь только привязка и вызов обычных tools. */
object FreeCommands {
    private val lock = Any()
    private var initialized = false
    @Volatile var learningSummary: String = ""
        private set
    @Volatile private var spokenProposal = ""
    @Volatile private var speakProposal = false
    @Volatile private var proposalKey = ""

    /** Cached after execution; rendering and TTS do not open the personal store. */
    fun suggestionForSpeech(): String = synchronized(lock) {
        if (!speakProposal || proposalKey.isBlank() || proposalKey == spokenProposal) return@synchronized ""
        spokenProposal = proposalKey
        "$learningSummary Предложение доступно в разделе «Чему я научился»."
    }

    private fun updateLearningSummary(snapshot: JSONObject) {
        val learning = snapshot.optJSONObject("learning") ?: return
        val proposal = learning.optJSONArray("proposals")?.optJSONObject(0)
        proposalKey = proposal?.let { it.optString("id") + ":" + it.optInt("evidence") }.orEmpty()
        speakProposal = learning.optBoolean("speak_suggestions") && learning.optString("mode") in setOf("suggest", "automatic")
        learningSummary = if (proposal == null || learning.optString("mode") !in setOf("suggest", "automatic")) "" else {
            val value = proposal.optJSONObject("value") ?: JSONObject()
            val scope = proposal.optString("scope")
            val commands = snapshot.optJSONArray("commands") ?: JSONArray()
            val name = (0 until commands.length()).map { commands.getJSONObject(it) }.firstOrNull { it.optString("id") == scope }?.optString("name") ?: "Сценарий"
            val title = when (proposal.optString("kind")) {
                "alias" -> "Запомнить: «${value.optString("phrase") }» открывает ${value.optJSONObject("app")?.optString("label") }."
                "duration" -> "$name: обычная длительность ${durationLabel(value.optInt("seconds"))}."
                else -> "Можно сохранить повторяющиеся действия как новую команду."
            }
            "$title ${proposal.optString("explanation") }"
        }
    }
    private data class Pending(val run: String, val index: Int, val step: JSONObject, val at: Long, val preflight: Boolean = false)
    @Volatile private var pending: Pending? = null
    @Volatile var windowUntil = 0L
        private set
    @Volatile var windowHint = ""
        private set
    private val generation = java.util.concurrent.atomic.AtomicLong()
    fun cancelExecution(clearPending: Boolean = false) { generation.incrementAndGet(); if (clearPending) pending = null; closeWindow() }

    private fun native(c: Context, v: JSONObject): JSONObject = JSONObject(com.jarvis.core.rust.freeCommands(c.filesDir.absolutePath, v.toString()))

    fun api(c: Context, v: JSONObject): JSONObject = synchronized(lock) {
        if (!initialized) {
            val old = PrefsReadyRoutines(c)
            val commands = JSONArray()
            old.aliases().forEach { (name, r) ->
                val steps = JSONArray()
                if (r.mode == ReadyMode.STUDY) steps.put(JSONObject().put("kind", "timer").put("seconds", r.minutes * 60))
                steps.put(if (r.mode == ReadyMode.STUDY) JSONObject().put("kind", "open").put("binding", "study")
                    else JSONObject().put("kind", "maps").put("binding", "home"))
                commands.put(JSONObject().put("id", "legacy-" + java.util.UUID.nameUUIDFromBytes(name.toByteArray()).toString())
                    .put("name", name).put("steps", steps).put("active", true).put("revision", 1))
            }
            val migration = native(c, JSONObject().put("op", "migrate").put("commands", commands))
            if (migration.has("error")) return@synchronized migration
            val aliases = JSONArray()
            com.jarvis.tools.AppAliases(c).all().forEach { (phrase, pkg) -> aliases.put(JSONObject().put("phrase", phrase).put("app", appJson(pkg, appLabel(c, pkg)))) }
            val aliasMigration = native(c, JSONObject().put("op", "migrate_aliases").put("aliases", aliases))
            if (aliasMigration.has("error")) return@synchronized aliasMigration
            native(c, JSONObject().put("op", "recover"))
            initialized = true
        }
        native(c, v)
    }
    fun state(c: Context): JSONObject = api(c, JSONObject().put("op", "state"))
    fun appJson(pkg: String, label: String) = JSONObject().put("package", pkg).put("label", label)
    fun selected(c: Context, step: JSONObject): JSONObject? {
        step.optJSONObject("app")?.let { return it }
        val mode = when (step.optString("binding")) { "study" -> ReadyMode.STUDY; "travel", "home" -> ReadyMode.TRAVEL; else -> return null }
        return PrefsReadyRoutines(c).app(mode)?.let { appJson(it.packageName, it.label) }
    }
    fun appLabel(c: Context, pkg: String): String = LauncherTool(c).launcherApps().firstOrNull { it.first == pkg }?.second ?: pkg
    fun durationLabel(seconds: Int): String = listOfNotNull(
        (seconds / 3600).takeIf { it > 0 }?.let { "$it ч" },
        (seconds % 3600 / 60).takeIf { it > 0 }?.let { "$it мин" },
        (seconds % 60).takeIf { it > 0 }?.let { "$it сек" },
    ).joinToString(" ").ifEmpty { "0 сек" }

    fun stepTitle(c: Context, s: JSONObject): String = when (s.optString("kind")) {
        "tap" -> s.optString("label").ifBlank { s.optString("view_id").substringAfterLast('/') }
            .let { if (it.isBlank()) "Нажать показанную кнопку" else "Нажать «$it»" }
        "timer" -> "Таймер · ${durationLabel(s.optInt("seconds"))}"
        "maps" -> "Карты · ${selected(c, s)?.optString("label") ?: "выберите навигатор"} · ${if (s.optString("binding") == "home") "Домой" else s.optString("address").ifBlank { "задайте адрес" }}"
        else -> "Открыть ${selected(c, s)?.optString("label") ?: s.optString("query").ifBlank { "выберите приложение" }}"
    }
    fun accepts(c: Context, request: UserRequest): Boolean = synchronized(lock) {
        if (request.personalOperation != null || pending != null) return@synchronized true
        val probe = api(c, JSONObject().put("op", "probe").put("text", request.text))
        if (!probe.optBoolean("handled")) return@synchronized false
        if (probe.optBoolean("exact_command") || probe.optBoolean("pending_alias")) return@synchronized true

        // Keep ordinary, already-resolvable app launches on the established
        // launcher path. Unknown personal wording and existing personal rules
        // stay in the Rust learning resolver; an ambiguous exact-rule conflict
        // also stays local so the user gets the targeted clarification.
        val normalized = request.text.trim().lowercase().replace('ё', 'е')
            .removePrefix("джарвис").trimStart(',', ' ')
        val query = when {
            normalized.startsWith("открой ") -> normalized.removePrefix("открой ")
            normalized.startsWith("запусти ") -> normalized.removePrefix("запусти ")
            else -> ""
        }.trim()
        if (query.isBlank() || query.contains(" и ") || query.contains(" потом ")) return@synchronized true
        val resolved = api(c, JSONObject().put("op", "resolve").put("action", "open")
            .put("text", request.text).put("context", PersonalLearning.context(c, request)))
        if (resolved.has("error") || resolved.optBoolean("matched") || resolved.optBoolean("known")) return@synchronized true
        LauncherTool(c).learningCandidates(query).size != 1
    }
    fun handle(c: Context, request: UserRequest, execute: (ToolCall) -> AssistantResponse): AssistantResponse? = synchronized(lock) {
        if (request.personalOperation == null && !accepts(c, request)) return@synchronized null
        fun answer(text: String, status: AssistantResponseStatus = AssistantResponseStatus.PROCESSED, reason: String = "personal") =
            AssistantResponse(request.requestId, text, status, route = "FAST_SKILL", routeReason = reason)
        if (request.personalOperation == null && pending != null) {
            val p = pending!!
            if (SystemClock.elapsedRealtime() - p.at >= 90_000) {
                api(c, JSONObject().put("op", "cancel_run").put("run_id", p.run))
                pending = null; changed(c)
            }
            else {
                val key = CommandBuilder.key(request.text)
                if (key in setOf("отмена", "отмени", "нет", "стоп", "не надо")) {
                    val cancelled = api(c, JSONObject().put("op", "cancel_run").put("run_id", p.run))
                    pending = null; closeWindow(); changed(c)
                    return@synchronized answer(cancelled.optString("reply"), if (cancelled.has("error")) AssistantResponseStatus.FAILED else AssistantResponseStatus.PROCESSED)
                }
                val query = key.replace(Regex("^(открой|запусти|приложение)\\s+"), "")
                val candidates = LauncherTool(c).learningCandidates(query)
                if (candidates.size == 1 && !request.ambiguousAsr) {
                    val pkg = candidates[0].first
                    val app = appJson(pkg, appLabel(c, pkg))
                    val binding = p.step.optString("binding")
                    if (binding in setOf("study", "travel", "home")) {
                        if (!PrefsReadyRoutines(c).setApp(if (binding == "study") ReadyMode.STUDY else ReadyMode.TRAVEL, ReadyApp(pkg, app.optString("label")))) {
                            return@synchronized answer("Не удалось сохранить выбранное приложение.", AssistantResponseStatus.FAILED)
                        }
                    }
                    val retried = api(c, JSONObject().put("op", if (p.preflight) "select" else "retry").put("run_id", p.run).put("index", p.index).put("app", app))
                    pending = null
                    if (retried.has("error")) return@synchronized answer(retried.getString("error"), AssistantResponseStatus.FAILED)
                    return@synchronized run(c, request, p.run, execute)
                }
                val fresh = api(c, JSONObject().put("op", "probe").put("text", request.text)).optBoolean("handled") ||
                    key.substringBefore(' ') in setOf("поставь", "таймер", "включи", "выключи", "позвони", "отправь", "напиши", "прочитай", "скажи", "расскажи", "какая", "какой", "как", "что", "сколько", "найди", "покажи")
                if (candidates.isNotEmpty() || !fresh) {
                    return@synchronized answer("Выберите нужное приложение в карточке сценария или назовите его точнее.", AssistantResponseStatus.NEEDS_CLARIFICATION, "personal_select")
                }
                api(c, JSONObject().put("op", "cancel_run").put("run_id", p.run))
                pending = null
                changed(c)
            }
        }
        val op = request.personalOperation?.let(::JSONObject) ?: JSONObject().put("op", "voice").put("text", request.text).apply {
            val runs = state(c).optJSONArray("runs")
            val last = runs?.optJSONObject(runs.length() - 1)?.optJSONArray("steps")
            if (last != null) for (i in last.length() - 1 downTo 0) {
                val row = last.optJSONObject(i) ?: continue
                if (row.optString("status") == "success") row.optJSONObject("step")?.let { selected(c, it) }?.let { put("app", it); break }
            }
        }
        if (op.optString("op") == "cancel_run" && pending?.run == op.optString("run_id")) pending = null
        if (op.optString("op") in setOf("select", "retry")) {
            val runs = state(c).optJSONArray("runs") ?: JSONArray()
            val rows = (0 until runs.length()).map { runs.getJSONObject(it) }.firstOrNull { it.optString("id") == op.optString("run_id") }?.optJSONArray("steps")
            val index = if (op.optString("op") == "select") op.optInt("index", -1)
                else rows?.let { (0 until it.length()).firstOrNull { i -> it.getJSONObject(i).optString("status") == "failed" } } ?: -1
            val row = rows?.optJSONObject(index)?.optJSONObject("step")
            val binding = row?.optString("binding")
            val app = op.optJSONObject("app")
            if (binding in setOf("study", "travel", "home") && app != null) {
                val saved = PrefsReadyRoutines(c).setApp(if (binding == "study") ReadyMode.STUDY else ReadyMode.TRAVEL, ReadyApp(app.getString("package"), app.getString("label")))
                if (!saved) return@synchronized answer("Не удалось сохранить выбранное приложение.", AssistantResponseStatus.FAILED)
            }
        }
        op.put("context", PersonalLearning.context(c, request))
        var result = api(c, op)
        if (result.has("resolve_app")) {
            val candidates = LauncherTool(c).learningCandidates(result.optString("resolve_app"))
            val next = if (candidates.size == 1) JSONObject().put("op", "app_choice")
                .put("app", appJson(candidates[0].first, candidates[0].second)).put("source", "resolved")
                else JSONObject().put("op", "app_unresolved")
            // The app list is only a technical disambiguation. It must not be
            // recorded as a user choice; the Rust store receives the same
            // interaction context but the `resolved` source explicitly keeps
            // it out of positive learning evidence.
            result = api(c, next.put("context", PersonalLearning.context(c, request)))
        }
        if (!result.optBoolean("handled") && request.personalOperation == null && !result.has("error")) return@synchronized null
        if (result.optBoolean("close_window")) closeWindow()
        if (result.has("timer")) {
            val args = result.getJSONObject("timer")
            val previous = DurableTimer.active(c)?.id
            val response = execute(ToolCall(requestId = request.requestId, toolId = "timer", arguments = buildMap {
                put("action", args.getString("action")); if (args.has("seconds")) put("seconds", args.getInt("seconds"))
            }))
            val outcome = response.toolResult
            if (previous != null && args.optString("action") in setOf("correct", "add", "cancel") &&
                response.status == AssistantResponseStatus.PROCESSED && outcome?.status == ToolResultStatus.SUCCESS) {
                api(c, JSONObject().put("op", "timer_feedback").put("action", args.getString("action"))
                    .put("previous_timer_id", previous).put("seconds", args.optInt("seconds"))
                    .put("ok", true).put("detail", response.replyText).put("data", JSONObject(outcome.data))
                    .put("context", PersonalLearning.context(c, request)))
                changed(c)
            }
            return@synchronized response
        }
        if (result.has("run_id")) { pending = null; return@synchronized run(c, request, result.getString("run_id"), execute) }
        changed(c)
        if (result.has("ui")) open(c, result.getString("ui"))
        answer(result.optString("reply").ifBlank { result.optString("error", "Готово.") },
            if (result.has("error")) AssistantResponseStatus.FAILED else AssistantResponseStatus.PROCESSED,
            if (result.optBoolean("listen")) "personal_listen" else "personal")
    }
    private fun run(c: Context, request: UserRequest, runId: String, execute: (ToolCall) -> AssistantResponse): AssistantResponse {
        val startedGeneration = generation.get()
        val preRuns = state(c).optJSONArray("runs") ?: JSONArray()
        val preRun = (0 until preRuns.length()).map { preRuns.getJSONObject(it) }.firstOrNull { it.optString("id") == runId }
        val preSteps = preRun?.optJSONArray("steps") ?: JSONArray()
        for (i in 0 until preSteps.length()) {
            val row = preSteps.getJSONObject(i); val s = row.getJSONObject("step")
            if (row.optString("status") !in setOf("waiting", "select") || s.optString("kind") in setOf("timer", "tap")) continue
            val app = selected(c, s)
            if (app == null || c.packageManager.getLaunchIntentForPackage(app.optString("package")) == null) {
                if (row.optString("status") == "waiting") api(c, JSONObject().put("op", "pause_for_app").put("run_id", runId).put("index", i))
                pending = Pending(runId, i, s, SystemClock.elapsedRealtime(), true)
                changed(c); open(c, "commands")
                return AssistantResponse(request.requestId, if (s.optString("binding") == "study") "Что открыть для учёбы?" else "Какое приложение открыть? Можно выбрать в карточке.", AssistantResponseStatus.NEEDS_CLARIFICATION, route = "FAST_SKILL", routeReason = "personal_select")
            }
        }
        while (true) {
            val next = api(c, JSONObject().put("op", "next").put("run_id", runId))
            if (next.has("error")) return AssistantResponse(request.requestId, next.getString("error"), AssistantResponseStatus.FAILED, route = "FAST_SKILL")
            if (next.optBoolean("done")) break
            val index = next.getInt("index")
            val step = next.getJSONObject("step")
            changed(c)
            val kind = step.getString("kind")
            if (generation.get() != startedGeneration) {
                api(c, JSONObject().put("op", "result").put("run_id", runId).put("index", index).put("ok", false).put("detail", "Запуск отменён"))
                changed(c); break
            }
            if (kind == "tap") {
                val tap = DemonstratedTap(step.getString("package"), step.getString("view_id"),
                    step.getString("label"), if (step.isNull("checked")) null else step.getBoolean("checked"), step.optString("position"))
                val ok = ScreenController.replayDemonstratedTap(tap) { generation.get() != startedGeneration }
                val detail = if (ok) stepTitle(c, step) else if (!ScreenController.isAvailable()) {
                    "Включите службу спецвозможностей Jarvis, затем запустите сценарий снова."
                } else {
                    "Не удалось выполнить шаг «${stepTitle(c, step)}». Проверьте экран приложения или запишите показ заново."
                }
                val saved = api(c, JSONObject().put("op", "result").put("run_id", runId).put("index", index)
                    .put("ok", ok).put("detail", detail))
                changed(c)
                if (saved.has("error")) return AssistantResponse(request.requestId, saved.getString("error"),
                    AssistantResponseStatus.FAILED, route = "FAST_SKILL")
                if (!ok) break
                continue
            }
            val app = selected(c, step)
            if (kind != "timer" && (app == null || c.packageManager.getLaunchIntentForPackage(app.optString("package")) == null)) {
                pending = Pending(runId, index, step, SystemClock.elapsedRealtime())
                api(c, JSONObject().put("op", "result").put("run_id", runId).put("index", index).put("ok", false).put("detail", "Выберите доступное приложение. Таймер повторять не нужно."))
                changed(c)
                open(c, "commands")
                return AssistantResponse(request.requestId, if (step.optString("binding") == "study") "Что открыть для учёбы?" else "Какое приложение открыть? Можно выбрать в карточке.",
                    AssistantResponseStatus.NEEDS_CLARIFICATION, route = "FAST_SKILL", routeReason = "personal_select")
            }
            if (app != null) {
                val bound = api(c, JSONObject().put("op", "bind").put("run_id", runId).put("index", index).put("app", app))
                if (bound.has("error")) return AssistantResponse(request.requestId, bound.getString("error"), AssistantResponseStatus.FAILED, route = "FAST_SKILL")
            }
            val address = if (step.optString("binding") == "home") PrefsPlaceBook(c).get(com.jarvis.core.notes.Places.HOME).orEmpty() else step.optString("address")
            val tool = when { kind == "timer" -> "timer"; kind == "maps" && address.isNotBlank() -> "navigate"; else -> "launcher" }
            val args: Map<String, Any> = when (tool) {
                "timer" -> mapOf("seconds" to step.getInt("seconds"))
                "navigate" -> mapOf("destination" to address, "package" to app!!.getString("package"))
                else -> mapOf("action" to "open", "app" to app!!.getString("package"))
            }
            val response = execute(ToolCall(requestId = request.requestId, toolId = tool, arguments = args))
            val ok = response.status == AssistantResponseStatus.PROCESSED && response.toolResult?.status == ToolResultStatus.SUCCESS
            val detail = if (ok && tool == "launcher") "${app!!.getString("label")} открыт" else if (ok && tool == "navigate") {
                if (response.toolResult?.data?.get("route_requested") == true) "Запрос маршрута передан навигатору" else "Открыт поиск адреса"
            } else response.replyText
            val saved = api(c, JSONObject().put("op", "result").put("run_id", runId).put("index", index).put("ok", ok)
                .put("detail", detail).put("data", JSONObject(response.toolResult?.data ?: emptyMap<String, Any>())))
            changed(c)
            if (saved.has("error")) return AssistantResponse(request.requestId, saved.getString("error"), AssistantResponseStatus.FAILED, route = "FAST_SKILL", routeReason = "personal")
            if (!ok) break
        }
        val runs = state(c).optJSONArray("runs") ?: JSONArray()
        val run = (0 until runs.length()).map { runs.getJSONObject(it) }.firstOrNull { it.optString("id") == runId }
        val steps = run?.optJSONArray("steps") ?: JSONArray()
        val complete = steps.length() > 0 && (0 until steps.length()).all { steps.getJSONObject(it).optString("status") == "success" }
        val reply = if (complete) "Готово." else {
            (0 until steps.length()).asSequence().map(steps::getJSONObject)
                .firstOrNull { it.optString("status") == "failed" }?.optString("detail").orEmpty()
                .ifBlank { "Не удалось завершить сценарий. Проверьте его карточку." }
        }
        return AssistantResponse(request.requestId, reply,
            if (complete) AssistantResponseStatus.PROCESSED else AssistantResponseStatus.FAILED,
            route = "FAST_SKILL", routeReason = if (complete) "personal_complete" else "personal_failed")
    }
    fun operation(c: Context, v: JSONObject): AssistantResponse = BrainGraph.build(c).process(UserRequest("Личная команда", personalOperation = v.toString()))
    fun observeTool(c: Context, request: UserRequest, call: ToolCall, result: ToolResult) {
        if (result.status != ToolResultStatus.SUCCESS || request.source !in setOf(RequestSource.VOICE, RequestSource.TEXT)) return
        val step = when (call.toolId) {
            "timer" -> {
                if (call.arguments["action"]?.toString() !in setOf(null, "set")) return
                val seconds = ((call.arguments["seconds"] as? Number)?.toInt() ?: 0) +
                    ((call.arguments["minutes"] as? Number)?.toInt() ?: 0) * 60
                if (seconds !in 1..86400) return
                JSONObject().put("kind", "timer").put("seconds", seconds)
            }
            "launcher" -> {
                if (call.arguments["action"]?.toString() !in setOf(null, "open")) return
                val pkg = result.data["app"]?.toString() ?: return
                JSONObject().put("kind", "open").put("app", appJson(pkg, appLabel(c, pkg)))
            }
            else -> return
        }
        api(c, JSONObject().put("op", "tool_observation").put("event", "${request.requestId}:${call.id}")
            .put("ok", true).put("step", step).put("context", PersonalLearning.context(c, request)))
        changed(c)
    }
    fun changed(c: Context) {
        refreshResult(c)
        JarvisEvents.publish(AssistantEvent.PersonalCommandsChanged)
    }
    fun refreshResult(c: Context) {
        val snapshot = state(c)
        updateDemonstrationRecording(c.applicationContext, snapshot)
        updateLearningSummary(snapshot)
        val runs = snapshot.optJSONArray("runs") ?: return
        val run = runs.optJSONObject(runs.length() - 1) ?: return
        val steps = run.optJSONArray("steps") ?: return
        ReadyRoutineResults.publish(ReadyRoutineResult(run.getString("id"), run.optString("name"), (0 until steps.length()).map {
            val row = steps.getJSONObject(it)
            ReadyStep(stepTitle(c, row.getJSONObject("step")), when (row.optString("status")) {
                "success" -> ReadyStepStatus.SUCCESS; "failed" -> ReadyStepStatus.FAILED; "skipped" -> ReadyStepStatus.SKIPPED
                "running" -> ReadyStepStatus.RUNNING; else -> ReadyStepStatus.WAITING
            }, row.optString("detail"))
        }))
    }
    private var demonstrationStartedAt = 0L

    private fun updateDemonstrationRecording(c: Context, snapshot: JSONObject) {
        val demo = snapshot.optJSONObject("learning")?.optJSONObject("demonstration")
        val startedAt = demo?.takeIf { it.optBoolean("recording") }?.optLong("started_at") ?: 0L
        if (startedAt == demonstrationStartedAt) return
        demonstrationStartedAt = startedAt
        ScreenController.demonstrationListener = if (startedAt == 0L) null else { tap ->
            synchronized(lock) {
                if (demonstrationStartedAt == startedAt &&
                    c.packageManager.getLaunchIntentForPackage(tap.packageName) != null) {
                    val result = api(c, JSONObject().put("op", "demo_tap")
                        .put("app", appJson(tap.packageName, appLabel(c, tap.packageName)))
                        .put("view_id", tap.viewId).put("label", tap.label).put("position", tap.position)
                        .put("checked", tap.checked ?: JSONObject.NULL))
                    val recorded = result.optBoolean("recorded")
                    if (recorded || result.optBoolean("expired")) changed(c)
                    recorded
                } else false
            }
        }
    }

    fun open(c: Context, page: String = "commands") {
        runCatching { c.launchActivity(Intent(c, FreeCommandsActivity::class.java).putExtra("page", page)) }
    }
    fun window(ms: Long, hint: String) { windowUntil = SystemClock.elapsedRealtime() + ms; windowHint = hint; JarvisEvents.publish(AssistantEvent.FollowUpWindow(windowUntil, hint)) }
    fun closeWindow() { windowUntil = 0; windowHint = ""; JarvisEvents.publish(AssistantEvent.FollowUpWindow(0, "")) }
}
