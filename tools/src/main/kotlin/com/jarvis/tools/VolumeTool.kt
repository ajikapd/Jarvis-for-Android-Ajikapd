package com.jarvis.tools

import android.content.Context
import android.media.AudioManager
import com.jarvis.core.common.Tool
import com.jarvis.core.common.model.OnlineRequirement
import com.jarvis.core.common.model.ParameterType
import com.jarvis.core.common.model.RiskLevel
import com.jarvis.core.common.model.ToolCall
import com.jarvis.core.common.model.ToolDefinition
import com.jarvis.core.common.model.ToolParameter
import com.jarvis.core.common.model.ToolResult
import com.jarvis.core.common.model.ToolResultStatus

/**
 * Инструмент «Громкость»: меняет громкость мультимедиа.
 * SAFE, локально, без специальных разрешений (AudioManager не требует).
 */
class VolumeTool(private val context: Context) : Tool {

    override val definition = ToolDefinition(
        id = "volume",
        name = "Громкость",
        description = "Меняет громкость мультимедиа: громче, тише, без звука, на максимум или на заданный процент",
        parameters = listOf(
            ToolParameter(
                name = "direction",
                description = "up — громче, down — тише, mute — без звука, unmute — со звуком, max — максимум, set — заданный процент",
                type = ParameterType.ENUM,
                required = true,
                allowedValues = listOf("up", "down", "mute", "unmute", "max", "set")
            ),
            ToolParameter(
                name = "percent",
                description = "целевой уровень громкости 0-100",
                type = ParameterType.INTEGER,
                required = false
            )
        ),
        riskLevel = RiskLevel.SAFE,
        onlineRequirement = OnlineRequirement.LOCAL_ONLY
    )

    override fun execute(call: ToolCall): ToolResult {
        val direction = (call.arguments["direction"] ?: call.arguments["action"]) as? String
        return try {
            when (direction) {
                "up" -> {
                    MediaDuck.applyVolumeStep(context, AudioManager.ADJUST_RAISE, 1)
                    succes(call, "Громче.")
                }
                "down" -> {
                    MediaDuck.applyVolumeStep(context, AudioManager.ADJUST_LOWER, 1)
                    succes(call, "Тише.")
                }
                "mute" -> {
                    MediaDuck.applyVolumeSet(context, 0.0)
                    succes(call, "Без звука.")
                }
                "unmute" -> {
                    val target = MediaDuck.restoreMutedVolume(context)
                    succes(call, "Звук восстановлен: $target.")
                }
                "max" -> {
                    MediaDuck.applyVolumeSet(context, 100.0)
                    succes(call, "Максимум.")
                }
                "set" -> {
                    val percent = call.arguments["percent"] as? Number ?: return ToolResult(
                        requestId = call.requestId, toolId = definition.id,
                        status = ToolResultStatus.AMBIGUOUS,
                        message = "Какой процент громкости?"
                    )
                    MediaDuck.applyVolumeSet(context, percent.toDouble())
                    succes(call, "${percent.toInt()}%.")
                }
                else -> ToolResult(
                    requestId = call.requestId, toolId = definition.id,
                    status = ToolResultStatus.AMBIGUOUS,
                    message = "Неизвестное направление: $direction"
                )
            }
        } catch (t: Throwable) {
            ToolResult(
                requestId = call.requestId,
                toolId = definition.id,
                status = ToolResultStatus.FAILED,
                message = "Не удалось изменить громкость: ${t.message ?: t.javaClass.simpleName}"
            )
        }
    }

    private fun succes(call: ToolCall, message: String): ToolResult = ToolResult(
        requestId = call.requestId,
        toolId = definition.id,
        status = ToolResultStatus.SUCCESS,
        message = message
    )
}
