package com.jarvis.core.llm

/**
 * Ответ сервера на проверку ключа → понятная фраза для человека.
 * Тестеры вставляли ключ, видели «Сохранён», а Джарвис всё равно просил ключ:
 * ключ был обрезан, от другого сервиса, или сервис не пускал из России без VPN.
 */
object KeyCheckVerdict {
    data class Verdict(val ok: Boolean, val text: String)

    /** [code] — HTTP-код или null, если до сервера не достучались. */
    fun of(provider: String, code: Int?, body: String?): Verdict {
        val name = KeyFormat.title(provider)
        val b = body.orEmpty().lowercase()
        return when {
            code == null -> Verdict(false, "Нет связи с $name. Проверьте интернет${if (provider in VPN_NEEDED) "; из России $name работает только с VPN" else ""}.")
            code in 200..299 -> Verdict(true, "Ключ $name работает ✓")
            code == 429 -> Verdict(true, "Ключ $name рабочий, но лимит запросов на сейчас исчерпан — подождите минуту.")
            regionBlocked(code, b) -> Verdict(false, "$name не пускает из вашей страны. Включите VPN или возьмите GigaChat — он работает без VPN.")
            code == 401 || code == 403 || invalidKey(b) ->
                Verdict(false, "$name не принял ключ. Скопируйте его заново целиком${hint(provider)}.")
            code in 500..599 -> Verdict(false, "У $name сейчас сбой на их стороне (код $code). Попробуйте позже.")
            else -> Verdict(false, "$name ответил ошибкой (код $code). Проверьте ключ${hint(provider)}.")
        }
    }

    private val VPN_NEEDED = setOf("groq", "gemini")

    private fun regionBlocked(code: Int, b: String) =
        "location is not supported" in b || "unsupported_country" in b || "not available in your country" in b ||
            "country, region, or territory not supported" in b ||
            (code == 403 && ("access denied" in b || "forbidden" in b) && "invalid" !in b)

    private fun invalidKey(b: String) =
        "api_key_invalid" in b || "invalid api key" in b || "invalid_api_key" in b || "api key not valid" in b || "unauthorized" in b

    private fun hint(provider: String) = when (provider) {
        "groq" -> ": ключ Groq начинается с gsk_"
        "gemini" -> ": ключ Gemini начинается с AIza"
        "gigachat" -> ": нужен Authorization key из «Настройки API», а не Client ID"
        else -> ""
    }
}
