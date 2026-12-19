package com.jarvis.core.routines

import org.junit.Assert.*
import org.junit.Test

class ReadyRoutineParserTest {
    private fun run(text: String) = (ReadyRoutineParser.parse(text) as ReadyRoutineParser.Request.Run).routine

    @Test fun `wake word punctuation and spoken duration work in the same phrase`() {
        assertEquals(ReadyRoutine(ReadyMode.STUDY, 40), run("Джарвис, я собираюсь учиться. Давай на сорок минут!"))
        assertEquals(ReadyRoutine(ReadyMode.STUDY, 25), run("учиться на 25 минут"))
        assertEquals(ReadyRoutine(ReadyMode.STUDY, 120), run("собираюсь учиться на два часа"))
        assertEquals(ReadyRoutine(ReadyMode.STUDY, 125), run("учиться на сто двадцать пять минут"))
    }

    @Test fun `short commands have defaults`() {
        assertEquals(ReadyRoutine(ReadyMode.STUDY, 40), run("учиться"))
        assertEquals(ReadyMode.STUDY, run("учёба").mode)
        assertEquals(ReadyMode.TRAVEL, run("Джарвис, я собираюсь в дорогу").mode)
        assertEquals(ReadyMode.TRAVEL, run("в дорогу").mode)
    }

    @Test fun `invalid and ambiguous duration never silently uses forty`() {
        listOf("учиться на 0 минут", "учиться на -10 минут", "учиться на 1441 минуту", "учиться на 25 часов",
            "учиться на не сорок минут", "учиться на двадцать сорок минут", "учиться на 1.5 минуты",
            "учиться на 999999999999 минут", "учиться на сорок секунд", "учиться и отправь смс").forEach {
            assertTrue(it, ReadyRoutineParser.parse(it) is ReadyRoutineParser.Request.Invalid)
        }
    }

    @Test fun `unrelated plans do not run a ready routine`() {
        listOf("я собираюсь учиться завтра", "я не собираюсь учиться", "не учиться", "я собираюсь в дорогу через час", "я собираюсь спать").forEach {
            assertFalse(it, ReadyRoutineParser.parse(it) is ReadyRoutineParser.Request.Run)
        }
    }

    @Test fun `quoted personal names keep the words`() {
        assertEquals(ReadyRoutineParser.Request.Name("пережить понедельник"), ReadyRoutineParser.parse("Джарвис, назови это «пережить понедельник»."))
        assertEquals(ReadyRoutineParser.Request.Name(""), ReadyRoutineParser.parse("назови это"))
    }
}
