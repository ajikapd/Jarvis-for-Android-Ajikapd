package com.jarvis.core.llm

/**
 * Чей это облачный ключ — по его началу. Люди часто вставляют ключ Groq
 * в строку Gemini и наоборот, ключ «сохранён», но не работает.
 */
object KeyFormat {
    /** Провайдеры чата, между которыми ключ можно перекладывать. */
    val CHAT = setOf("groq", "gemini", "gigachat")

    fun providerOf(key: String?): String? {
        val k = key?.trim().orEmpty()
        return when {
            k.startsWith("gsk_") -> "groq"
            k.startsWith("AIza") -> "gemini"
            else -> null
        }
    }

    fun title(provider: String): String = when (provider) {
        "groq" -> "Groq"
        "gemini" -> "Gemini"
        "gigachat" -> "GigaChat"
        else -> provider
    }
}
