package com.jarvis.tools

import org.junit.Assert.assertEquals
import org.junit.Test

class AppNameCaseTest {
    @Test
    fun accusativeToNominative() {
        assertEquals("youtube музыка", AppNameCase.nominative("youtube музыку"))
        assertEquals("камера", AppNameCase.nominative("камеру"))
        assertEquals("галерея", AppNameCase.nominative("галерею"))
        assertEquals("вк", AppNameCase.nominative("вк"))
        assertEquals("telegram", AppNameCase.nominative("telegram"))
        assertEquals("сбер", AppNameCase.nominative("сбер"))
    }
}
