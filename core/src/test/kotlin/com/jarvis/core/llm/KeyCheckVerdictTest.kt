package com.jarvis.core.llm

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class KeyCheckVerdictTest {
    private fun v(p: String, code: Int?, body: String? = null) = KeyCheckVerdict.of(p, code, body)

    @Test
    fun workingKey() {
        val r = v("groq", 200, "{\"data\":[]}")
        assertTrue(r.ok)
        assertTrue(r.text.contains("работает"))
    }

    @Test
    fun rateLimitedKeyIsStillValid() {
        val r = v("gemini", 429, "RESOURCE_EXHAUSTED")
        assertTrue(r.ok)
        assertTrue(r.text.contains("лимит"))
    }

    @Test
    fun wrongKeyTellsWhatItShouldLookLike() {
        val groq = v("groq", 401, "{\"error\":{\"message\":\"Invalid API Key\",\"code\":\"invalid_api_key\"}}")
        assertFalse(groq.ok)
        assertTrue(groq.text, groq.text.contains("не принял") && groq.text.contains("gsk_"))
        val gemini = v("gemini", 400, "{\"error\":{\"status\":\"INVALID_ARGUMENT\",\"details\":[{\"reason\":\"API_KEY_INVALID\"}]}}")
        assertFalse(gemini.ok)
        assertTrue(gemini.text, gemini.text.contains("AIza"))
        val giga = v("gigachat", 401, "{\"message\":\"Authorization error\"}")
        assertTrue(giga.text, giga.text.contains("Authorization key"))
    }

    @Test
    fun regionBlockSuggestsVpnOrGigaChat() {
        val gemini = v("gemini", 400, "{\"error\":{\"message\":\"User location is not supported for the API use.\",\"status\":\"FAILED_PRECONDITION\"}}")
        assertFalse(gemini.ok)
        assertTrue(gemini.text, gemini.text.contains("VPN") && gemini.text.contains("GigaChat"))
        val groq = v("groq", 403, "{\"error\":{\"message\":\"Forbidden\"}}")
        assertTrue(groq.text, groq.text.contains("VPN"))
    }

    @Test
    fun noNetwork() {
        val r = v("groq", null, "timeout")
        assertFalse(r.ok)
        assertTrue(r.text, r.text.contains("Нет связи") && r.text.contains("VPN"))
        assertFalse(v("gigachat", null).text.contains("VPN"))
    }

    @Test
    fun serverSideFailure() {
        val r = v("safev", 503, "")
        assertFalse(r.ok)
        assertTrue(r.text, r.text.contains("сбой"))
    }
}
