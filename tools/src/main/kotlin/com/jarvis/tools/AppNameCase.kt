package com.jarvis.tools

/**
 * Люди говорят «открой ютуб музыку», «запусти камеру», «открой яндекс карту»,
 * а приложения называются «YouTube Музыка», «Камера», «Карты». Ставим слова
 * винительного падежа женского рода в именительный: -у → -а, -ю → -я.
 */
object AppNameCase {
    fun nominative(query: String): String =
        query.split(' ').joinToString(" ") { word ->
            when {
                word.length < 4 || !word.any { it in 'а'..'я' || it == 'ё' } -> word
                word.endsWith("ую") -> word.dropLast(2) + "ая" // «новую» → «новая»
                word.endsWith("ю") -> word.dropLast(1) + "я"
                word.endsWith("у") -> word.dropLast(1) + "а"
                else -> word
            }
        }
}
