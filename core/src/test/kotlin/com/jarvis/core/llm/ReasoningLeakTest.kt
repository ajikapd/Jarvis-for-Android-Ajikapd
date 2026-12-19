package com.jarvis.core.llm

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ReasoningLeakTest {
    @Test fun cutsEnglishReasoningAfterAnswer() {
        val raw = "В памяти отмечены покупки молока и хлеба.User asks what I know about them. We have memory: purchases milk and bread. So answer in Russian."
        assertEquals("В памяти отмечены покупки молока и хлеба.", LlmOutputPolicy.stripReasoning(raw))
    }

    @Test fun takesFinalChannel() {
        assertEquals("Привет, сэр.", LlmOutputPolicy.stripReasoning("analysisThe user greets. assistantfinal Привет, сэр."))
    }

    @Test fun keepsNormalAnswers() {
        val ok = "Сэр, сегодня холодно — оденьтесь теплее. Hello по-английски значит «привет»."
        assertEquals(ok, LlmOutputPolicy.stripReasoning(ok))
        assertFalse(LlmOutputPolicy.isReasoningLeak("Use VPN — так называется приложение."))
        assertTrue(LlmOutputPolicy.isReasoningLeak("We need to answer briefly."))
    }
}
