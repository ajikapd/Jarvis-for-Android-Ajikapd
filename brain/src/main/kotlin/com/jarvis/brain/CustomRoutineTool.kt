package com.jarvis.brain

import com.jarvis.core.common.Tool
import com.jarvis.core.common.model.OnlineRequirement
import com.jarvis.core.common.model.ParameterType
import com.jarvis.core.common.model.RiskLevel
import com.jarvis.core.common.model.ToolCall
import com.jarvis.core.common.model.ToolDefinition
import com.jarvis.core.common.model.ToolParameter
import com.jarvis.core.common.model.ToolResult
import com.jarvis.core.common.model.ToolResultStatus
import com.jarvis.core.notes.CustomRoutines
import com.jarvis.core.routines.EventRoutines

/** Создать, удалить или перечислить сценарии, заданные голосом. */
class CustomRoutineTool(
    private val routines: CustomRoutines,
    private val events: EventRoutines,
    private val reservedName: (String) -> Boolean = { false },
    /** Добавить синоним приложения; вернёт название найденного приложения или null. */
    private val addAlias: (alias: String, app: String) -> String? = { _, _ -> null },
) : Tool {
    override val definition = ToolDefinition(
        id = "routine.custom", name = "Сценарии", description = "Создать, удалить или перечислить свои сценарии",
        parameters = listOf(ToolParameter("phrase", "просьба словами пользователя", ParameterType.STRING, required = true)),
        riskLevel = RiskLevel.SAFE, onlineRequirement = OnlineRequirement.LOCAL_ONLY,
    )

    override fun execute(call: ToolCall): ToolResult {
        val request = CustomRoutineParser.parse(call.arguments["phrase"]?.toString().orEmpty())
        val reply = when (request) {
            is CustomRoutineParser.Request.Define -> {
                if (reservedName(com.jarvis.core.routines.CommandBuilder.key(request.name))) {
                    return ToolResult(call.requestId, definition.id, ToolResultStatus.AMBIGUOUS, "Это название уже занято готовым сценарием. Выберите другое.")
                }
                routines.put(request.name, request.steps)
                if (request.steps.size == 1 && request.steps.first().startsWith("сделай сам: ")) "Запомнил команду «${request.name}», сэр. Её выполнит агент."
                else "Запомнил команду «${request.name}», сэр. Шагов: ${request.steps.size}."
            }
            is CustomRoutineParser.Request.DefineEvent -> {
                routines.put(request.rule.name, request.steps)
                events.put(request.rule)
                "Хорошо, сэр. Сработает, когда: ${request.rule.name}. Шагов: ${request.steps.size}."
            }
            is CustomRoutineParser.Request.Delete ->
                if (routines.remove(request.name)) "Удалил «${request.name}», сэр." else "Такой команды нет, сэр."
            is CustomRoutineParser.Request.Alias -> addAlias(request.alias, request.app)
                ?.let { "Запомнил, сэр: «${request.spoken}» — это $it." }
                ?: "Не нашёл приложение «${request.app}», сэр."
            CustomRoutineParser.Request.Names -> routines.names().let { names ->
                if (names.isEmpty()) "Своих сценариев пока нет, сэр." else "Ваши сценарии: ${names.joinToString(", ")}."
            }
            null -> return ToolResult(call.requestId, definition.id, ToolResultStatus.AMBIGUOUS, "Что должен делать сценарий, сэр?")
        }
        return ToolResult(call.requestId, definition.id, ToolResultStatus.SUCCESS, reply)
    }
}
