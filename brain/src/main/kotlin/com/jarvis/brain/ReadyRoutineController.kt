package com.jarvis.brain

import com.jarvis.core.common.model.AssistantResponse
import com.jarvis.core.common.model.AssistantResponseStatus
import com.jarvis.core.common.model.ToolCall
import com.jarvis.core.common.model.ToolResultStatus
import com.jarvis.core.common.model.UserRequest
import com.jarvis.core.nlp.Routines
import com.jarvis.core.routines.CommandBuilder
import com.jarvis.core.routines.ReadyApp
import com.jarvis.core.routines.ReadyMode
import com.jarvis.core.routines.ReadyRoutine
import com.jarvis.core.routines.ReadyRoutineParser
import com.jarvis.core.routines.ReadyRoutineResult
import com.jarvis.core.routines.ReadyRoutineStore
import com.jarvis.core.routines.ReadyStep
import com.jarvis.core.routines.ReadyStepStatus

/** Выбор приложения и короткий контекст «назови это». Действия идут через обычный executor Free. */
class ReadyRoutineController(
    private val store: ReadyRoutineStore,
    private val resolveApp: (String) -> ReadyApp?,
    private val available: (ReadyApp) -> Boolean,
    private val home: () -> String?,
    private val nameTaken: (String) -> Boolean = { false },
    private val onResult: (ReadyRoutineResult) -> Unit = {},
    private val clock: () -> Long = { System.nanoTime() / 1_000_000 },
) {
    private data class Recent(val routine: ReadyRoutine, val at: Long)
    private var pending: Recent? = null
    private var lastSuccess: Recent? = null

    fun resetContext() { pending = null; lastSuccess = null }

    fun accepts(text: String): Boolean = ReadyRoutineParser.parse(text) != null ||
        store.aliases().containsKey(CommandBuilder.key(text)) ||
        pending?.let { clock() - it.at < CONTEXT_MS } == true || deletion(text) != null

    fun handle(request: UserRequest, execute: (ToolCall) -> AssistantResponse): AssistantResponse? {
        val key = CommandBuilder.key(request.text)
        if (pending?.let { clock() - it.at >= CONTEXT_MS } == true) pending = null
        if (lastSuccess?.let { clock() - it.at >= CONTEXT_MS } == true) lastSuccess = null
        deletion(key)?.let { name ->
            pending = null
            lastSuccess = null
            val removed = store.removeAlias(name)
            return reply(request, if (removed) "Удалил команду «$name»." else "Не удалось удалить команду.",
                if (removed) AssistantResponseStatus.PROCESSED else AssistantResponseStatus.FAILED)
        }
        val parsed = ReadyRoutineParser.parse(request.text)
        if (parsed is ReadyRoutineParser.Request.Name) {
            val recent = lastSuccess ?: return reply(request, "Сначала запустите «Учёбу» или «В дорогу», затем скажите: «назови это сессия».")
            val name = CommandBuilder.key(parsed.name)
            if (name.length !in 2..64 || name.split(' ').size > 8 || name.any { !it.isLetterOrDigit() && it !in " -" }) {
                return reply(request, "Придумайте название от двух букв до восьми слов. Скажите: «назови это сессия».")
            }
            if (reserved(name) || nameTaken(name) || store.aliases().containsKey(name)) {
                return reply(request, "Команда «$name» уже занята. Выберите другое название.")
            }
            return if (store.saveAlias(name, recent.routine)) reply(request, "Запомнил. Скажите: «Джарвис, $name».")
            else reply(request, "Не удалось сохранить название. Попробуйте ещё раз.", AssistantResponseStatus.FAILED)
        }
        if (parsed is ReadyRoutineParser.Request.Invalid) {
            pending = null
            lastSuccess = null
            return reply(request, parsed.message)
        }
        val routine = (parsed as? ReadyRoutineParser.Request.Run)?.routine ?: store.aliases()[key]
        if (routine != null) {
            pending = null
            lastSuccess = null
            val app = store.app(routine.mode)?.takeIf(available)
            if (app == null) {
                pending = Recent(routine, clock())
                return reply(request, routine.mode.question, AssistantResponseStatus.NEEDS_CLARIFICATION)
            }
            return run(request, routine, app, execute)
        }
        val awaiting = pending
        if (awaiting != null) {
            if (key in CANCEL) {
                pending = null
                return reply(request, "Выбор приложения отменён.")
            }
            val query = key.replace(Regex("^(?:открой|открывай|запусти|приложение)\\s+"), "")
            // Новая команда прерывает выбор; её выполнит обычный маршрут.
            if (!reserved(query) && !CompoundCommandSplitter.isCompound(query) && query.length <= 80) {
                val app = resolveApp(query)?.takeIf(available)
                if (app == null) return reply(request, "Не нашёл приложение «$query». ${awaiting.routine.mode.question}", AssistantResponseStatus.NEEDS_CLARIFICATION)
                if (!store.setApp(awaiting.routine.mode, app)) {
                    return reply(request, "Не удалось запомнить приложение. Попробуйте ещё раз.", AssistantResponseStatus.FAILED)
                }
                pending = null
                return run(request, awaiting.routine, app, execute)
            }
        }
        pending = null
        lastSuccess = null
        return null
    }

    private fun run(request: UserRequest, routine: ReadyRoutine, app: ReadyApp, execute: (ToolCall) -> AssistantResponse): AssistantResponse {
        val destination = home()?.trim()?.takeIf { it.isNotBlank() }
        val actions = if (routine.mode == ReadyMode.STUDY) listOf(
            ReadyStep("Таймер · ${routine.minutes} мин") to ToolCall(requestId = request.requestId, toolId = "timer", arguments = mapOf("minutes" to routine.minutes)),
            ReadyStep(app.label) to ToolCall(requestId = request.requestId, toolId = "launcher", arguments = mapOf("action" to "open", "app" to app.packageName)),
        ) else listOf(
            ReadyStep(if (destination == null) app.label else "Маршрут домой · ${app.label}") to
                ToolCall(requestId = request.requestId, toolId = if (destination == null) "launcher" else "navigate",
                    arguments = if (destination == null) mapOf("action" to "open", "app" to app.packageName)
                    else mapOf("destination" to destination, "package" to app.packageName)),
        )
        val steps = actions.map { it.first }.toMutableList()
        fun publish() = onResult(ReadyRoutineResult(request.requestId, routine.mode.title, steps.toList()))
        publish()
        val replies = mutableListOf<String>()
        var routeRequested = false
        for ((index, action) in actions.withIndex()) {
            steps[index] = steps[index].copy(status = ReadyStepStatus.RUNNING)
            publish()
            val result = execute(action.second)
            if (action.second.toolId == "navigate") routeRequested = result.toolResult?.data?.get("route_requested") == true
            val success = result.status == AssistantResponseStatus.PROCESSED && result.toolResult?.status == ToolResultStatus.SUCCESS
            val detail = if (success && action.second.toolId == "launcher") "Открываю ${app.label}" else result.replyText
            steps[index] = steps[index].copy(status = if (success) ReadyStepStatus.SUCCESS else ReadyStepStatus.FAILED, detail = detail)
            replies += detail
            if (!success) {
                for (next in index + 1 until steps.size) steps[next] = steps[next].copy(status = ReadyStepStatus.SKIPPED, detail = "Не выполнялось")
                publish()
                return reply(request, replies.joinToString(" "), result.status.takeUnless { it == AssistantResponseStatus.PROCESSED } ?: AssistantResponseStatus.FAILED)
            }
            publish()
        }
        lastSuccess = Recent(routine, clock())
        val text = if (routine.mode == ReadyMode.STUDY) "У тебя ${routine.minutes} мин. Открываю ${app.label}."
            else if (destination != null && routeRequested) "Открываю маршрут домой."
            else if (destination != null) "Открываю адрес дома в ${app.label}. Выберите маршрут."
            else "Открываю ${app.label}."
        return reply(request, text).copy(routeReason = ReadyRoutine.COMPLETED_REASON)
    }

    private fun deletion(text: String): String? = Regex("^(?:удали|убери|забудь) (?:сценарий|команду) (.+)$")
        .matchEntire(CommandBuilder.key(text))?.groupValues?.get(1)?.takeIf { store.aliases().containsKey(it) }

    private fun reserved(name: String): Boolean = name in CANCEL || name in CONTROL_PHRASES || name in Routines.builtInNames.map(CommandBuilder::key) ||
        ReadyRoutineParser.parse(name) != null || name.substringBefore(' ') in RESERVED

    private fun reply(request: UserRequest, text: String, status: AssistantResponseStatus = AssistantResponseStatus.PROCESSED) =
        AssistantResponse(request.requestId, text, status, route = "FAST_SKILL", routeReason = "ready_routine")

    private companion object {
        const val CONTEXT_MS = 90_000L
        val CANCEL = setOf("нет", "отмена", "отмени", "не надо", "стоп")
        val CONTROL_PHRASES = setOf("еще раз", "то же самое", "тоже самое", "то же", "повтори еще раз")
        val RESERVED = setOf("да", "повтори", "повторить", "снова", "открой", "запусти", "включи", "выключи", "поставь", "засеки",
            "скажи", "расскажи", "напомни", "запомни", "сохрани", "удали", "забудь", "позвони", "напиши", "отправь", "сделай",
            "найди", "покажи", "закрой", "сверни", "останови", "отключи", "прочитай", "скопируй", "вставь", "нажми", "введи", "переведи",
            "не", "таймер", "будильник", "фонарик", "погода", "время", "дата", "громче", "тише", "пауза", "продолжи", "который", "сколько", "какой", "какая", "кто", "что", "как")
    }
}
