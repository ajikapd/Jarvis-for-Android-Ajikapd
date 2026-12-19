package com.jarvis.core.llm

/**
 * V2-04: model-aware output limits without blind hard truncate.
 */
object LlmOutputPolicy {

    fun maxChars(budget: LlmContextBudget): Int = when (budget) {
        LlmContextBudget.FAST -> 280
        LlmContextBudget.BALANCED -> 480
        LlmContextBudget.QUALITY -> 720
        LlmContextBudget.REASONING -> 960
    }

    /**
     * Рассуждения модели в ответе: gpt-oss и подобные иногда пишут их прямо в текст, хотя вывод
     * рассуждений выключен («User asks what I know… We have memory… So answer»). Человек слышал
     * это вслух. Служебные английские фразы и всё после них — убираем.
     */
    private val META = Regex(
        """^(?:the\s+)?(?:user|we|let'?s|so\s+(?:we|answer|the)|now\s+we|thus|i\s+(?:should|need|will|must)|okay[,.]|ok[,.]|answer\s*:|final\s*:|analysis|need\s+to|should\s+(?:answer|respond))\b""",
        RegexOption.IGNORE_CASE,
    )

    /** Предложение — служебное рассуждение модели, а не ответ. */
    fun isReasoningLeak(sentence: String): Boolean {
        val t = sentence.trim()
        if (t.isEmpty()) return false
        val latin = t.count { it in 'a'..'z' || it in 'A'..'Z' }
        val cyr = t.count { it in 'а'..'я' || it in 'А'..'Я' || it == 'ё' || it == 'Ё' }
        return META.containsMatchIn(t) && latin > cyr * 2
    }

    fun stripReasoning(raw: String): String {
        var t = raw
        // Метки каналов gpt-oss: «…analysis…assistantfinal Ответ» — берём финальный ответ.
        Regex("""(?i)assistant\s*final""").findAll(t).lastOrNull()?.let { t = t.substring(it.range.last + 1) }
        val parts = t.split(Regex("(?<=[.!?…])\\s+|(?<=[а-яё.!?…])(?=[A-Z][a-z]+ (?:asks|wants|says|is asking))"))
        if (parts.none { isReasoningLeak(it) }) return t.trim()
        val first = parts.indexOfFirst { isReasoningLeak(it) }
        val kept = if (first > 0) parts.take(first) else parts.dropWhile { isReasoningLeak(it) || it.none { c -> c in 'а'..'я' || c in 'А'..'Я' } }
            .takeWhile { !isReasoningLeak(it) }
        return kept.joinToString(" ").trim()
    }

    fun apply(raw: String, budget: LlmContextBudget): String {
        var t = stripReasoning(raw.trim())
        if (t.isBlank()) return t
        t = t.replace(Regex("""(?i)^(RESULT|TOOL|STATUS)\s*=\s*\S+.*"""), "").trim()
        t = t.replace(Regex("""(?i)^ANSWER\s*[:|\-–]\s*"""), "")
        val limit = maxChars(budget)
        if (t.length <= limit) return t
        return sentenceAwareTruncate(t, limit)
    }

    internal fun sentenceAwareTruncate(text: String, limit: Int): String {
        if (text.length <= limit) return text
        val parts = text.split(Regex("(?<=[.!?…])\\s+")).filter { it.isNotBlank() }
        if (parts.isEmpty()) return text.take(limit).trimEnd() + "…"
        val complete = parts.filter { it.lastOrNull() in setOf('.', '!', '?', '…') }
        var out = when {
            complete.isNotEmpty() -> complete.take(3).joinToString(" ")
            else -> parts.take(2).joinToString(" ")
        }
        if (out.length > limit) {
            out = out.take(limit - 1).trimEnd(',', ';', ':', ' ')
            if (!out.endsWith('…')) out += "…"
        }
        return out
    }
}
