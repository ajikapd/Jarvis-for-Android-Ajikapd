package com.jarvis.core.routines

import com.jarvis.core.nlp.RuNumbers

/** Два готовых сценария Free; настройки приложений хранятся отдельно от голосового имени. */
enum class ReadyMode(val title: String, val phrase: String, val question: String) {
    STUDY("Учёба", "я собираюсь учиться", "Что открыть для учёбы?"),
    TRAVEL("В дорогу", "я собираюсь в дорогу", "Какой навигатор открыть?"),
}

data class ReadyApp(val packageName: String, val label: String)

data class ReadyRoutine(val mode: ReadyMode, val minutes: Int = DEFAULT_MINUTES) {
    init { require(minutes in 1..MAX_MINUTES) }

    companion object {
        const val DEFAULT_MINUTES = 40
        const val MAX_MINUTES = 1440
        const val COMPLETED_REASON = "ready_routine_complete"
    }
}

interface ReadyRoutineStore {
    fun app(mode: ReadyMode): ReadyApp?
    fun setApp(mode: ReadyMode, app: ReadyApp): Boolean
    fun aliases(): Map<String, ReadyRoutine>
    fun saveAlias(name: String, routine: ReadyRoutine): Boolean
    fun removeAlias(name: String): Boolean
}

enum class ReadyStepStatus { WAITING, RUNNING, SUCCESS, FAILED, SKIPPED }

data class ReadyStep(val title: String, val status: ReadyStepStatus = ReadyStepStatus.WAITING, val detail: String = "")

data class ReadyRoutineResult(val requestId: String, val title: String, val steps: List<ReadyStep>)

object ReadyRoutineParser {
    sealed interface Request {
        data class Run(val routine: ReadyRoutine) : Request
        data class Name(val name: String) : Request
        data class Invalid(val message: String) : Request
    }

    private val STUDY = Regex("^(?:(?:я )?собираюсь )?(?:учиться|заниматься|учеба|режим учебы)(?: (.*))?$")
    private val TRAVEL = setOf("я собираюсь в дорогу", "собираюсь в дорогу", "в дорогу", "дорога")
    private val DURATION = Regex("^(?:давай )?на (.+?)(?: (минуту|минуты|минут|минута|мин|час|часа|часов))?$")
    private val NAME = Regex("^(?:назови|назвать) это(?: (.*))?$")

    fun parse(text: String): Request? {
        val key = CommandBuilder.key(text).replace(Regex("[.,!?:;…]+"), " ").replace(Regex("\\s+"), " ").trim()
        NAME.matchEntire(key)?.let { return Request.Name(it.groupValues[1].trim(' ', '«', '»', '"', '„', '“')) }
        if (key in TRAVEL) return Request.Run(ReadyRoutine(ReadyMode.TRAVEL))
        val study = STUDY.matchEntire(key) ?: return null
        val tail = study.groupValues[1]
        if (tail.isBlank()) return Request.Run(ReadyRoutine(ReadyMode.STUDY))
        val duration = DURATION.matchEntire(tail)
            ?: return Request.Invalid("Скажите: «учиться на сорок минут».")
        val words = duration.groupValues[1].split(' ')
        val value = RuNumbers.endingAt(words, words.lastIndex)
        // Проверяем всю числовую фразу: «не сорок» и «двадцать сорок» не должны стать 40.
        val numeric = words.size == 1 && words.single().all(Char::isDigit)
        val spoken = words.all { RuNumbers.endingAt(listOf(it), 0) != null && it.none(Char::isDigit) } &&
            words.mapNotNull { RuNumbers.endingAt(listOf(it), 0) }.sum() == value
        val multiplier = if (duration.groupValues[2].startsWith("час")) 60 else 1
        val minutes = value?.toLong()?.times(multiplier)
        if ((!numeric && !spoken) || minutes == null || minutes !in 1L..ReadyRoutine.MAX_MINUTES.toLong()) {
            return Request.Invalid("Укажите время от одной минуты до 24 часов.")
        }
        return Request.Run(ReadyRoutine(ReadyMode.STUDY, minutes.toInt()))
    }
}
