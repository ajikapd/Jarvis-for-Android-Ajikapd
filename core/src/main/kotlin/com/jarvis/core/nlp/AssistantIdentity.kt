package com.jarvis.core.nlp

/** Имя в диалоге и записанное слово активации — независимые настройки. */
object AssistantIdentity {
    const val DEFAULT_NAME = "Джарвис"

    fun validName(value: String): Boolean {
        val name = value.trim()
        return name.codePointCount(0, name.length) <= 40 &&
            name.none { it.isISOControl() || Character.getType(it) == Character.FORMAT.toInt() } &&
            (name.isEmpty() || name.codePoints().anyMatch { Character.isLetter(it) })
    }

    fun displayName(value: String): String = value.trim().takeIf { validName(it) && it.isNotEmpty() } ?: DEFAULT_NAME

    fun validWakeWord(value: String): Boolean {
        val word = value.trim()
        return word.toByteArray(Charsets.UTF_8).size in 1..120 &&
            word.codePoints().anyMatch { Character.isLetter(it) } &&
            word.codePoints().allMatch { Character.isLetter(it) || it == ' '.code || it == '-'.code }
    }

    /** Убираем только обращение в начале; имя внутри сообщения или названия приложения сохраняется. */
    fun stripAddress(text: String, name: String, wakeWord: String): String {
        val source = text.trim()
        for (address in listOf(wakeWord, name).filter { it.isNotBlank() }.distinct().sortedByDescending { it.length }) {
            val words = address.trim().replace('ё', 'е').replace('Ё', 'Е').split(Regex("\\s+"))
            val pattern = Regex("^${words.joinToString("\\s+") { Regex.escape(it) }}(?=$|[\\s,.:;!?—–-])", RegexOption.IGNORE_CASE)
            val match = pattern.find(source.replace('ё', 'е').replace('Ё', 'Е')) ?: continue
            val rest = source.substring(match.range.last + 1).trimStart { it.isWhitespace() || it in ",.:;!?—–-" }
            if (rest.isNotEmpty()) return rest
        }
        return source
    }
}
