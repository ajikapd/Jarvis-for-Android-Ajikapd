package com.jarvis.app

import android.content.Context
import android.util.Log
import com.jarvis.brain.BrainResult
import com.jarvis.brain.BrainRouter
import com.jarvis.core.common.model.ConfidenceLevel
import com.jarvis.core.common.model.Intent
import com.jarvis.core.common.model.IntentType
import com.jarvis.core.common.model.Slot
import com.jarvis.core.common.model.UserRequest
import org.json.JSONObject
import java.time.DayOfWeek
import java.time.LocalDate

/**
 * Быстрое и точное понимание команд из Rust-ядра — первым; выполняет их сам Free (его инструменты,
 * подтверждения, ответы и голос). Ядро понимает нечёткие формулировки, числа словами, уточнения
 * («а завтра?»), а этот переходник переводит его решение в намерение Free со слотами в том виде,
 * в каком их делает [com.jarvis.brain.RuleBasedBrain].
 * Команды, которых во Free нет (траты, цены, режимы, экранное время… — это Pro), и всё, что ядро не
 * поняло, идут дальше по старому пути ([inner]: правила или модель).
 */
class CoreBrainRouter(private val ctx: Context, private val inner: BrainRouter) : BrainRouter {

    override fun route(request: UserRequest, history: List<String>, topSkills: List<BrainRouter.SkillInfo>): BrainResult {
        val t = System.nanoTime()
        val mapped = runCatching { understand(request) }.onFailure { Log.w(TAG, "ядро: ${it.message}") }.getOrNull()
        if (mapped != null) {
            Log.i(TAG, "ядро понял «${request.text}» за ${(System.nanoTime() - t) / 1000} мкс → $mapped")
            return mapped
        }
        return inner.route(request, history, topSkills)
    }

    override fun continueAfterTool(
        originalRequest: UserRequest, history: List<String>, topSkills: List<BrainRouter.SkillInfo>,
        lastToolId: String, lastToolMessage: String,
    ): BrainResult? = inner.continueAfterTool(originalRequest, history, topSkills, lastToolId, lastToolMessage)

    private fun understand(request: UserRequest): BrainResult? {
        val arr = org.json.JSONArray(FreeCore.understand(ctx, request.text))
        // Несколько команд в одной фразе («… и …») — составные Free разбирает сам.
        if (arr.length() != 1) {
            if (arr.length() > 1) FreeCore.resetUnderstanding()
            return null
        }
        val d = arr.getJSONObject(0)
        // «Через десять минут выключи фонарик» — отложенное действие: его ведёт планировщик Free,
        // ядро выполнило бы сразу.
        if (DELAYED.containsMatchIn(request.text.lowercase()) && d.optString("command") !in TIME_NATIVE) {
            FreeCore.resetUnderstanding()
            return null
        }
        return when (d.optString("decision")) {
            // Подтверждение звонков и отправки у Free своё — ядро вопрос не задаёт.
            "execute", "confirm" -> {
                FreeCore.resetUnderstanding()
                intent(d.optString("command"), d.optJSONObject("slots") ?: JSONObject(), request)
                    ?.let { BrainResult.SkillCall(it, 0.95f) }
            }
            // Не хватает параметра («поставь таймер» → «на сколько?»): вопрос ядра, ответ разберёт ядро же.
            "ask" -> if (supported(d.optString("command"))) BrainResult.Clarify(d.optString("question"), 0.6f) else { FreeCore.resetUnderstanding(); null }
            else -> null // chat, clarify, denied — старый путь (правила, модель, облако Free)
        }
    }

    private fun supported(cmd: String) = cmd in SUPPORTED

    /** Решение ядра → намерение Free (слоты — как у RuleBasedBrain). null — во Free такой команды нет. */
    private fun intent(cmd: String, s: JSONObject, request: UserRequest): Intent? {
        fun pct() = s.optJSONObject("percent")?.optDouble("value")?.toInt()
        fun dur() = s.optJSONObject("duration")?.optInt("value")
        fun text(k: String) = s.optJSONObject(k)?.opt("value")?.let { if (it is JSONObject) it.optString("raw") else it.toString() }
        fun make(type: IntentType, slots: Map<String, Any>) = Intent(
            type = type,
            normalizedText = request.text.lowercase(),
            slots = slots.mapValues { Slot(it.key, it.value) },
            confidence = 0.95f,
            confidenceLevel = ConfidenceLevel.HIGH,
        )
        return when (cmd) {
            "flashlight.on" -> make(IntentType.FLASHLIGHT, mapOf("action" to "on"))
            "flashlight.off" -> make(IntentType.FLASHLIGHT, mapOf("action" to "off"))
            "volume.set" -> pct()?.let { make(IntentType.VOLUME, mapOf("direction" to "set", "percent" to it)) }
            "volume.up" -> make(IntentType.VOLUME, mapOf("direction" to "up"))
            "volume.down" -> make(IntentType.VOLUME, mapOf("direction" to "down"))
            "volume.mute" -> make(IntentType.VOLUME, mapOf("direction" to "mute"))
            "brightness.set" -> pct()?.let { make(IntentType.BRIGHTNESS, mapOf("direction" to "set", "percent" to it)) }
            "brightness.up" -> make(IntentType.BRIGHTNESS, mapOf("direction" to "up"))
            "brightness.down" -> make(IntentType.BRIGHTNESS, mapOf("direction" to "down"))
            "timer.set" -> dur()?.takeIf { it > 0 }?.let { make(IntentType.TIMER, mapOf("minutes" to it / 60, "seconds" to it % 60)) }
            "timer.cancel" -> make(IntentType.TIMER, mapOf("action" to "cancel"))
            "timer.status" -> make(IntentType.TIMER, mapOf("action" to "status"))
            "alarm.set" -> s.optJSONObject("time")?.optJSONObject("value")?.let {
                val slots = buildMap<String, Any> {
                    put("action", "alarm")
                    put("hour", it.optInt("hour"))
                    put("minute", it.optInt("minute"))
                    // Повтор из ядра: маска дней (Пн = бит 0) и «каждый день».
                    s.optJSONObject("repeat")?.optJSONObject("value")?.let { r ->
                        put("days", r.optInt("days", 0))
                        put("daily", r.optBoolean("daily", false))
                    }
                }
                make(IntentType.TIMER, slots)
            }
            "alarm.cancel" -> make(IntentType.TIMER, mapOf("action" to "alarm_cancel"))
            "alarm.list" -> make(IntentType.TIMER, mapOf("action" to "alarm_status"))
            // Напоминание Free разбирает сам по исходной фразе (время, повтор, текст).
            "reminder.create" -> make(IntentType.REMINDER, mapOf("action" to "add", "phrase" to request.text))
            // Музыку по названию (жанр, альбом, исполнитель) Free разбирает богаче — туда.
            // «включи яндекс музыку» — открыть само приложение, а не «продолжить» и не искать трек с таким названием.
            "music.play" -> musicApp(request.text)?.let { make(IntentType.LAUNCH_APP, mapOf("action" to "open", "app" to it)) }
                ?: if (s.has("query")) null else make(IntentType.MUSIC, mapOf("action" to "resume"))
            "music.resume" -> make(IntentType.MUSIC, mapOf("action" to "resume"))
            "music.pause" -> make(IntentType.MUSIC, mapOf("action" to "pause"))
            "music.next" -> make(IntentType.MUSIC, mapOf("action" to "next"))
            "music.prev" -> make(IntentType.MUSIC, mapOf("action" to "previous"))
            "weather.get" -> make(IntentType.WEATHER, buildMap {
                text("city")?.takeIf { it.isNotBlank() }?.let { put("city", it) }
                day(s.optJSONObject("day")?.opt("value"))?.let { put("day", it) }
                if (request.text.lowercase().contains("зонт")) put("umbrella", true)
            })
            // «включи на ютубе обзор телефона» — не приложение, а поиск в нём: это разбирает Free.
            "app.open" -> text("app")?.takeIf { it.isNotBlank() && !looksLikeInAppQuery(it) }
                ?.let { make(IntentType.LAUNCH_APP, mapOf("action" to "open", "app" to it)) }
            "call.contact" -> text("contact")?.let { make(IntentType.CALL, mapOf("contact" to it)) }
            "sms.send" -> {
                val body = text("text") ?: return null
                make(IntentType.SEND_SMS, buildMap { put("text", body); text("contact")?.let { put("recipient", it) } })
            }
            "notif.read" -> make(IntentType.NOTIFICATIONS, mapOf("action" to "list"))
            "notif.clear" -> make(IntentType.NOTIFICATIONS, mapOf("action" to "clear"))
            "notif.reply" -> text("text")?.let { make(IntentType.NOTIFICATIONS, mapOf("action" to "reply", "text" to it)) }
            "brief.today" -> make(IntentType.BRIEFING, emptyMap())
            "battery.status" -> make(IntentType.SYSTEM_STATUS, mapOf("focus" to "battery"))
            "storage.status" -> make(IntentType.SYSTEM_STATUS, mapOf("focus" to "storage"))
            "phone.status" -> make(IntentType.SYSTEM_STATUS, emptyMap())
            "time.now", "date.today" -> null // время и дату Free отвечает сам (шаблон), без ядра
            else -> null
        }
    }

    /** Названное музыкальное приложение: «яндекс музыку» → «яндекс музыка». */
    private fun musicApp(text: String): String? {
        val t = text.lowercase().replace('ё', 'е')
        return when {
            Regex("яндекс\\s*музык").containsMatchIn(t) -> "яндекс музыка"
            Regex("(вк|vk|вконтакте)\\s*музык").containsMatchIn(t) -> "вк музыка"
            Regex("(ютуб|youtube|ютьюб)\\s*(музык|мьюзик|music)").containsMatchIn(t) -> "youtube музыка"
            t.contains("спотифай") || t.contains("spotify") -> "spotify"
            t.contains("кион") -> "кион"
            else -> null
        }
    }

    private fun looksLikeInAppQuery(app: String): Boolean {
        val w = app.trim().split(Regex("\\s+"))
        return w.size >= 3 || (w.size >= 2 && w.first().let { it.startsWith("ютуб") || it.startsWith("youtube") || it.startsWith("яндекс") && w.size >= 3 })
    }

    /** День ядра → «через сколько дней» (как у Free). */
    private fun day(v: Any?): Int? = when (v) {
        "today" -> 0
        "tomorrow" -> 1
        "day_after_tomorrow" -> 2
        is JSONObject -> when {
            v.has("in_days") -> v.optInt("in_days")
            v.has("weekday") -> {
                val target = DayOfWeek.of(v.optInt("weekday").coerceIn(1, 7))
                var n = 0
                var d = LocalDate.now()
                while (d.dayOfWeek != target) { d = d.plusDays(1); n++ }
                n
            }
            else -> null
        }
        else -> null
    }

    private companion object {
        const val TAG = "Jarvis.CoreBrain"
        /** «через 10 минут …», «через час …», «в 22:00 …» в начале фразы. */
        val DELAYED = Regex("^(через\\s|спустя\\s|в\\s\\d{1,2}([:.]\\d{2})?\\s|завтра\\s+в\\s)")
        /** Команды, у которых время — часть смысла: их ядро разбирает само. */
        val TIME_NATIVE = setOf("timer.set", "alarm.set", "reminder.create", "calendar.add", "weather.get", "calendar.list", "brief.today")

        /** Команды ядра, которые есть и во Free (остальные — Pro). */
        val SUPPORTED = setOf(
            "flashlight.on", "flashlight.off", "volume.set", "volume.up", "volume.down", "volume.mute",
            "brightness.set", "brightness.up", "brightness.down", "timer.set", "timer.cancel", "timer.status",
            "alarm.set", "alarm.cancel", "alarm.list", "reminder.create", "music.play", "music.resume", "music.pause", "music.next",
            "music.prev", "weather.get", "app.open", "call.contact", "sms.send", "notif.read", "notif.clear",
            "notif.reply", "brief.today", "battery.status", "storage.status", "phone.status",
        )
    }
}
