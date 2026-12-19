package com.jarvis.core.nlp

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class OfflineCalcTest {
    private fun calc(s: String) = OfflineCalc.evaluate(s)?.stripTrailingZeros()?.toPlainString()

    @Test fun words() {
        assertEquals("1610", calc("посчитай двести тридцать умножить на семь"))
        assertEquals("2500", calc("сколько будет две тысячи плюс пятьсот"))
        assertEquals("14", calc("два плюс три умножить на четыре"))
        assertEquals("75", calc("сто минус двадцать пять"))
        assertEquals("144", calc("двенадцать в квадрате"))
        assertEquals("300", calc("посчитай пятнадцать процентов от двух тысяч"))
    }

    @Test fun digits() {
        assertEquals("3.125", calc("12,5 разделить на 4"))
        assertEquals("360", calc("сколько будет 15 процентов от 2400"))
        assertEquals("56", calc("7*8"))
        assertEquals("1001000", calc("1 миллион плюс 1 тысяча"))
    }

    @Test fun answerFormat() {
        assertEquals("Получается 3,125, сэр.", OfflineCalc.answer("12,5 разделить на 4"))
    }

    @Test fun notMath() {
        assertNull(calc("включи громкость на пять"))
        assertNull(calc("сколько времени"))
        assertNull(calc("поставь таймер на пять минут"))
        assertNull(calc("минус"))
        assertNull(calc("пять"))
        assertNull(calc("сколько будет пять разделить на ноль"))
    }
}
