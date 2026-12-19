package com.jarvis.tools

import com.jarvis.screencontrol.launchActivity

import android.content.Context
import android.content.Intent
import android.media.RingtoneManager
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.AlarmClock
import android.os.VibrationEffect
import android.os.Vibrator
import android.util.Log
import java.util.Calendar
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
 * Таймер. Запускает обратный отсчёт и вибрирует по истечении.
 * Таймер сохраняется и планируется AlarmManager; системные будильники передаются Часам.
 */
class TimerTool(private val context: Context) : Tool {

    private val handler = Handler(Looper.getMainLooper())
    private val vibrator = context.getSystemService(Context.VIBRATOR_SERVICE) as? Vibrator

    override val definition = ToolDefinition(
        id = "timer",
        name = "Таймер",
        description = "Запускает таймер обратного отсчёта на заданное количество минут/секунд",
        parameters = listOf(
            ToolParameter(
                name = "minutes",
                description = "минуты",
                type = ParameterType.INTEGER,
                required = false
            ),
            ToolParameter(
                name = "seconds",
                description = "секунды",
                type = ParameterType.INTEGER,
                required = false
            )
        ),
        riskLevel = RiskLevel.SAFE,
        onlineRequirement = OnlineRequirement.LOCAL_ONLY
    )

    @Volatile private var stopwatchStartedAt = 0L

    override fun execute(call: ToolCall): ToolResult {
        when (call.arguments["action"]?.toString()) {
            "cancel" -> return cancel(call)
            "status" -> return status(call)
            "alarm" -> return setAlarm(call)
            "alarm_cancel" -> return cancelAlarm(call)
            "alarm_status" -> return nextAlarm(call)
            "stopwatch" -> return stopwatch(call)
        }
        val minutes = (call.arguments["minutes"] as? Number)?.toInt() ?: 0
        val seconds = (call.arguments["seconds"] as? Number)?.toInt() ?: 0
        val totalMs = (minutes * 60L + seconds) * 1000L
        if (totalMs <= 0) {
            return ToolResult(
                requestId = call.requestId,
                toolId = definition.id,
                status = ToolResultStatus.AMBIGUOUS,
                message = "Не указано время таймера."
            )
        }

        val schedule = try { DurableTimer.change(context, call.arguments["action"]?.toString(), totalMs / 1000) }
        catch (e: Exception) { return ToolResult(call.requestId, definition.id, ToolResultStatus.FAILED, e.message ?: "Не удалось сохранить таймер.") }

        val label = if (minutes > 0) {
            if (seconds > 0) "$minutes мин $seconds сек" else "$minutes мин"
        } else {
            "$seconds сек"
        }
        return ToolResult(
            requestId = call.requestId,
            toolId = definition.id,
            status = ToolResultStatus.SUCCESS,
            message = when (call.arguments["action"]) { "add" -> "Добавил $label. Осталось ${(DurableTimer.remaining(context) + 999) / 1000} сек."; "correct" -> "Изменил длительность на $label."; else -> "Таймер: $label." },
            data = mapOf("timer_id" to schedule.id, "end_wall" to schedule.endWall, "end_elapsed" to schedule.endElapsed),
        )
    }

    private fun cancel(call: ToolCall): ToolResult {
        val had = DurableTimer.cancel(context)
        return done(call, if (had) "Таймер отменён." else "Таймер не запущен.")
    }

    private fun status(call: ToolCall): ToolResult {
        val left = DurableTimer.remaining(context)
        if (left <= 0) return done(call, "Таймер не запущен.")
        val seconds = (left + 999) / 1000
        val text = if (seconds >= 60) "${seconds / 60} мин ${seconds % 60} сек" else "$seconds сек"
        return done(call, "Осталось $text.")
    }

    /** Системный будильник: звонит и после смерти процесса, в отличие от таймера. */
    private fun setAlarm(call: ToolCall): ToolResult {
        val hour = (call.arguments["hour"] as? Number)?.toInt()
        val minute = (call.arguments["minute"] as? Number)?.toInt() ?: 0
        if (hour == null || hour !in 0..23 || minute !in 0..59) {
            return ToolResult(call.requestId, definition.id, ToolResultStatus.AMBIGUOUS, "На какое время?")
        }
        val days = (call.arguments["days"] as? Number)?.toInt() ?: 0
        val daily = call.arguments["daily"] as? Boolean ?: false
        val repeat = calendarDays(days, daily)
        return try {
            val intent = Intent(AlarmClock.ACTION_SET_ALARM)
                .putExtra(AlarmClock.EXTRA_HOUR, hour)
                .putExtra(AlarmClock.EXTRA_MINUTES, minute)
                .putExtra(AlarmClock.EXTRA_SKIP_UI, true)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            if (repeat.isNotEmpty()) intent.putIntegerArrayListExtra(AlarmClock.EXTRA_DAYS, ArrayList(repeat))
            context.launchActivity(intent)
            val tail = when {
                daily || days == 0b111_1111 -> " Каждый день."
                days == 0b001_1111 -> " По будням."
                days == 0b110_0000 -> " По выходным."
                days != 0 -> " По дням недели."
                else -> ""
            }
            done(call, "Будильник на %d:%02d.%s".format(hour, minute, tail))
        } catch (t: Throwable) {
            Log.w(TAG, "alarm failed: ${t.message}", t)
            ToolResult(call.requestId, definition.id, ToolResultStatus.FAILED, "Не удалось поставить будильник.")
        }
    }

    /** Маска дней (Пн = бит 0) → дни для системных «Часов» (Calendar.MONDAY = 2 … SUNDAY = 1). */
    private fun calendarDays(days: Int, daily: Boolean): List<Int> {
        if (daily) return listOf(
            Calendar.MONDAY, Calendar.TUESDAY, Calendar.WEDNESDAY, Calendar.THURSDAY,
            Calendar.FRIDAY, Calendar.SATURDAY, Calendar.SUNDAY,
        )
        return (0..6).filter { days and (1 shl it) != 0 }
            .map { if (it == 6) Calendar.SUNDAY else it + Calendar.MONDAY }
    }

    /** Системные часы сами спросят, какой будильник снять, если их несколько. */
    private fun nextAlarm(call: ToolCall): ToolResult {
        val next = context.getSystemService(android.app.AlarmManager::class.java)?.nextAlarmClock
            ?: return done(call, "Будильников нет, сэр.")
        val at = java.time.Instant.ofEpochMilli(next.triggerTime).atZone(java.time.ZoneId.systemDefault()).toLocalDateTime()
        return done(call, "Ближайший будильник ${com.jarvis.core.reminder.ReminderSpeech.whenPhrase(at, java.time.LocalDateTime.now())}, сэр.")
    }

    /**
     * Отмена будильника в Free (вариант «гибрид»): ставим в системные «Часы», а для отмены
     * открываем их список + честный статус. Android не даёт программно снять запланированный
     * системный будильник, поэтому НЕ обещаем авто-снятие.
     */
    private fun cancelAlarm(call: ToolCall): ToolResult = try {
        val alarms = context.getSystemService(android.app.AlarmManager::class.java)
        val before = alarms?.nextAlarmClock?.triggerTime
        // Best-effort: если будильник сейчас звонит, попытаемся его отключить (не отменяет запланированный).
        runCatching {
            context.launchActivity(
                Intent(AlarmClock.ACTION_DISMISS_ALARM)
                    .putExtra(AlarmClock.EXTRA_ALARM_SEARCH_MODE, AlarmClock.ALARM_SEARCH_MODE_NEXT)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            )
        }
        Thread.sleep(ALARM_SETTLE_MS)
        val after = alarms?.nextAlarmClock?.triggerTime
        val changed = before != null && before != after
        // Честно открываем список будильников системных «Часов»; пользователь снимает нужный вручную.
        val listOpened = runCatching {
            context.launchActivity(Intent(AlarmClock.ACTION_SHOW_ALARMS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        }.isSuccess
        done(call, buildString {
            if (before == null) append("Будильников нет, сэр. ")
            else if (changed) append("Ближайший будильник изменился, сэр. ") // не обещаем точное снятие
            if (listOpened) append("Открыл список будильников, сэр. Проверьте и снимите нужный вручную.")
            else append("Снимите будильник в системных Часах вручную, сэр.")
        })
    } catch (t: Throwable) {
        Log.w(TAG, "alarm cancel failed: ${t.message}", t)
        ToolResult(call.requestId, definition.id, ToolResultStatus.FAILED, "Не удалось открыть будильники, сэр. Снимите вручную.")
    }

    private fun stopwatch(call: ToolCall): ToolResult {
        val mode = call.arguments["mode"]?.toString()
        if (mode == "start") {
            stopwatchStartedAt = SystemClock.elapsedRealtime()
            return done(call, "Секундомер запущен, сэр.")
        }
        val started = stopwatchStartedAt
        if (started == 0L) return done(call, "Секундомер не запущен, сэр.")
        val seconds = (SystemClock.elapsedRealtime() - started) / 1000
        if (mode == "stop") stopwatchStartedAt = 0L
        val time = if (seconds >= 60) "${seconds / 60} мин ${seconds % 60} сек" else "$seconds сек"
        return done(call, if (mode == "stop") "Прошло $time, сэр." else "Идёт $time, сэр.")
    }

    private fun done(call: ToolCall, message: String) =
        ToolResult(call.requestId, definition.id, ToolResultStatus.SUCCESS, message)

    private fun ring() {
        val uri = RingtoneManager.getDefaultUri(RingtoneManager.TYPE_ALARM) ?: return
        val ringtone = runCatching { RingtoneManager.getRingtone(context, uri) }.getOrNull() ?: return
        runCatching { ringtone.play() }
        handler.postDelayed({ runCatching { ringtone.stop() } }, RING_MS)
    }

    private fun vibrate(durationMs: Long) {
        val v = vibrator ?: return
        val effect = VibrationEffect.createOneShot(durationMs, VibrationEffect.DEFAULT_AMPLITUDE)
        runCatching { v.vibrate(effect) }
            .onFailure { Log.w(TAG, "vibrate failed: ${it.message}", it) }
    }

    companion object {
        private const val ALARM_SETTLE_MS = 1_200L
        private const val TAG = "Jarvis.Tools"
        private const val RING_MS = 6_000L
    }
}
