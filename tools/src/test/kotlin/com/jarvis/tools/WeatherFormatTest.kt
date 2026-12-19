package com.jarvis.tools

import org.junit.Assert.assertEquals
import org.junit.Test

class WeatherFormatTest {
    @Test
    fun minusZeroBecomesZero() {
        assertEquals("Москва, завтра: от 0° до 1°.", noMinusZero("Москва, завтра: от -0° до 1°."))
        assertEquals("от -10° до 0°", noMinusZero("от -10° до -0°"))
        assertEquals("сейчас -3°", noMinusZero("сейчас -3°"))
    }
}
