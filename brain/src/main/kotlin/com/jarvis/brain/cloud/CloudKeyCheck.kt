package com.jarvis.brain.cloud

import com.jarvis.core.cloud.DefaultCloudChain
import com.jarvis.core.llm.KeyCheckVerdict
import java.net.HttpURLConnection
import java.net.URL

/**
 * Кнопка «Проверить ключ»: один лёгкий запрос к самому сервису (список моделей,
 * у GigaChat — обмен ключа на токен). Ключ уходит только туда, куда и при обычной работе.
 * Вызывать не с главного потока.
 */
object CloudKeyCheck {
    /** GET: (url, заголовки) → (код или null при сбое сети, тело). Подменяется в тестах. */
    fun interface Getter {
        fun get(url: String, headers: Map<String, String>): Pair<Int?, String?>
    }

    @Volatile var getter: Getter = Getter(::httpGet)

    fun check(provider: String, key: String, customBaseUrl: String? = null): KeyCheckVerdict.Verdict {
        val k = key.trim()
        val (code, body) = when (provider) {
            "groq" -> getter.get("https://api.groq.com/openai/v1/models", mapOf("Authorization" to "Bearer $k"))
            // Ключ в заголовке, а не в адресе: адреса попадают в журналы.
            "gemini" -> getter.get("https://generativelanguage.googleapis.com/v1beta/models", mapOf("x-goog-api-key" to k))
            "safev" -> getter.get("${DefaultCloudChain.SAFEV_BASE_URL}/models", mapOf("Authorization" to "Bearer $k"))
            GigaChatAuth.PROVIDER -> {
                GigaChatAuth.forget()
                val r = GigaChatAuth.token(k)
                (if (r.token != null) 200 else r.code) to r.error
            }
            else -> {
                val base = customBaseUrl?.trim()?.trimEnd('/').orEmpty()
                if (base.isEmpty()) return KeyCheckVerdict.Verdict(false, "Сначала укажите адрес своего сервера.")
                getter.get("$base/models", mapOf("Authorization" to "Bearer $k"))
            }
        }
        return KeyCheckVerdict.of(provider, code, body)
    }

    private fun httpGet(url: String, headers: Map<String, String>): Pair<Int?, String?> = try {
        val conn = (URL(url).openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 7_000
            readTimeout = 10_000
            setRequestProperty("Accept", "application/json")
            setRequestProperty("User-Agent", "Jarvis/1.0 (Android)")
            headers.forEach { (k, v) -> setRequestProperty(k, v) }
        }
        val code = conn.responseCode
        val text = runCatching {
            (if (code in 200..299) conn.inputStream else conn.errorStream)?.bufferedReader()?.use { it.readText().take(2_000) }
        }.getOrNull()
        conn.disconnect()
        code to text
    } catch (e: Exception) {
        null to e.message
    }
}
