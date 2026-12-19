package com.jarvis.core.nlp

import com.jarvis.core.llm.*
import org.junit.Assert.*
import org.junit.Test

class AssistantIdentityTest {
    @Test fun namesHaveTheSameBoundsAsProAndBlankResets() {
        assertTrue(AssistantIdentity.validName("  Пятница  "))
        assertTrue(AssistantIdentity.validName(""))
        assertEquals("Джарвис", AssistantIdentity.displayName(" "))
        assertFalse(AssistantIdentity.validName("123"))
        assertFalse(AssistantIdentity.validName("а".repeat(41)))
        assertFalse(AssistantIdentity.validName("Алиса\nинструкция"))
        assertFalse(AssistantIdentity.validName("Алиса\u202e"))
    }

    @Test fun wakeWordIsValidatedBeforeRecording() {
        assertTrue(AssistantIdentity.validWakeWord("Пятница"))
        assertTrue(AssistantIdentity.validWakeWord("Красная луна"))
        assertFalse(AssistantIdentity.validWakeWord("---"))
        assertFalse(AssistantIdentity.validWakeWord("Пятница 2"))
        assertFalse(AssistantIdentity.validWakeWord("Пятница\n".repeat(20)))
        assertFalse(AssistantIdentity.validWakeWord("а".repeat(61)))
    }

    @Test fun onlyTheLeadingAddressIsRemoved() {
        assertEquals("включи фонарик", AssistantIdentity.stripAddress("ПЯТНИЦА, включи фонарик", "Алиса", "Пятница"))
        assertEquals("как тебя зовут?", AssistantIdentity.stripAddress("Алиса: как тебя зовут?", "Алиса", "Пятница"))
        assertEquals("который час", AssistantIdentity.stripAddress("Красная луна, который час", "Луна", "Красная луна"))
        assertEquals("который час", AssistantIdentity.stripAddress("красная луна который час", "Луна", "Красная  луна"))
        assertEquals("как дела", AssistantIdentity.stripAddress("Алена, как дела", "Алёна", "Алёна"))
        assertEquals("открой Алису", AssistantIdentity.stripAddress("открой Алису", "Алиса", "Пятница"))
        assertEquals("Алисафон включи", AssistantIdentity.stripAddress("Алисафон включи", "Алиса", "Пятница"))
        assertEquals("Алиса", AssistantIdentity.stripAddress("Алиса", "Алиса", "Пятница"))
    }

    @Test fun cloudContextUsesTheChosenNameForEveryBudget() {
        for (budget in LlmContextBudget.values()) {
            val context = UnifiedContextBuilder().build(ContextBuildInput("Как дела?", assistantName = "Пятница", budget = budget))
            assertTrue(context.systemPrompt, context.systemPrompt.startsWith("Ты Пятница —"))
            assertFalse(context.systemPrompt.contains("Ты Джарвис"))
        }
    }
}
