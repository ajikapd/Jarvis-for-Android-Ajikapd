package com.jarvis.core.llm

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class KeyFormatTest {
    @Test
    fun recognisesKeyByPrefix() {
        assertEquals("groq", KeyFormat.providerOf("gsk_abc123"))
        assertEquals("groq", KeyFormat.providerOf("  gsk_abc123 "))
        assertEquals("gemini", KeyFormat.providerOf("AIzaSyXXXX"))
        assertNull(KeyFormat.providerOf("MDE5YjQ0NzItZjM0Mi=="))
        assertNull(KeyFormat.providerOf(""))
        assertNull(KeyFormat.providerOf(null))
    }
}
