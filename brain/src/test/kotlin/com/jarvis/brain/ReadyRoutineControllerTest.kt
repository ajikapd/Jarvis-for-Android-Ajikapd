package com.jarvis.brain

import com.jarvis.core.common.model.*
import com.jarvis.core.routines.*
import org.junit.Assert.*
import org.junit.Test

class ReadyRoutineControllerTest {
    private class Store : ReadyRoutineStore {
        val apps = mutableMapOf<ReadyMode, ReadyApp>()
        val names = mutableMapOf<String, ReadyRoutine>()
        var writable = true
        override fun app(mode: ReadyMode) = apps[mode]
        override fun setApp(mode: ReadyMode, app: ReadyApp): Boolean {
            if (writable) apps[mode] = app
            return writable
        }
        override fun aliases() = names.toMap()
        override fun saveAlias(name: String, routine: ReadyRoutine): Boolean {
            if (writable) names[name] = routine
            return writable
        }
        override fun removeAlias(name: String) = names.remove(name) != null
    }

    private class Session(val store: Store = Store()) {
        var now = 1_000L
        var home: String? = null
        var fail: String? = null
        var missing: String? = null
        var collision: String? = null
        var routeRequested = true
        val calls = mutableListOf<ToolCall>()
        val snapshots = mutableListOf<ReadyRoutineResult>()
        val studyApp = ReadyApp("study.notes", "Конспекты")
        val mapsApp = ReadyApp("ru.yandex.yandexmaps", "Яндекс Карты")
        val controller = ReadyRoutineController(store,
            resolveApp = { if (it == "конспекты") studyApp else if (it == "карты") mapsApp else null },
            available = { it.packageName != missing }, home = { home }, nameTaken = { it == collision },
            onResult = { snapshots += it }, clock = { now })

        fun say(text: String): AssistantResponse? = controller.handle(UserRequest(text)) { call ->
            calls += call
            val success = call.toolId != fail
            AssistantResponse(call.requestId, if (success) "Выполнено: ${call.toolId}." else "Не удалось открыть приложение.",
                if (success) AssistantResponseStatus.PROCESSED else AssistantResponseStatus.FAILED,
                toolResult = ToolResult(call.requestId, call.toolId, if (success) ToolResultStatus.SUCCESS else ToolResultStatus.FAILED,
                    data = mapOf("route_requested" to routeRequested)))
        }
    }

    @Test fun `first launch asks one question before any effects then remembers the choice`() {
        val s = Session()
        assertEquals(AssistantResponseStatus.NEEDS_CLARIFICATION, s.say("я собираюсь учиться на 25 минут")!!.status)
        assertTrue(s.calls.isEmpty())
        assertEquals(AssistantResponseStatus.PROCESSED, s.say("Конспекты")!!.status)
        assertEquals(listOf("timer", "launcher"), s.calls.map { it.toolId })
        assertEquals(25, s.calls.first().arguments["minutes"])
        assertEquals(s.studyApp, s.store.app(ReadyMode.STUDY))
        s.calls.clear()
        s.say("Джарвис, учиться")
        assertEquals(40, s.calls.first().arguments["minutes"])
    }

    @Test fun `name captures duration persists across controller sessions and reuses current app`() {
        val s = Session()
        s.store.apps[ReadyMode.STUDY] = s.studyApp
        s.say("я собираюсь учиться на двадцать пять минут")
        assertTrue(s.say("назови это «сессия»")!!.replyText.contains("Запомнил"))
        val later = Session(s.store)
        later.store.apps[ReadyMode.STUDY] = ReadyApp("other.notes", "Другие заметки")
        assertTrue(later.controller.accepts("Джарвис, сессия!"))
        later.say("Джарвис, сессия!")
        assertEquals(25, later.calls[0].arguments["minutes"])
        assertEquals("other.notes", later.calls[1].arguments["app"])
    }

    @Test fun `names cannot replace commands or existing personal routines`() {
        val s = Session()
        s.store.apps[ReadyMode.STUDY] = s.studyApp
        s.say("учиться")
        s.collision = "сессия"
        listOf("учиться", "в дорогу", "режим сна", "позвони маме", "повтори", "еще раз", "сессия").forEach {
            assertTrue(it, s.say("назови это $it")!!.replyText.contains("занята"))
        }
        assertTrue(s.store.names.isEmpty())
        s.say("назови это еще одна катка")
        assertEquals(ReadyMode.STUDY, s.store.names["еще одна катка"]?.mode)
        s.say("назови это еще одна катка")
        assertEquals(1, s.store.names.size)
    }

    @Test fun `failed second action keeps actual results and cannot be named`() {
        val s = Session()
        s.store.apps[ReadyMode.STUDY] = s.studyApp
        s.fail = "launcher"
        assertEquals(AssistantResponseStatus.FAILED, s.say("учиться")!!.status)
        assertEquals(listOf(ReadyStepStatus.SUCCESS, ReadyStepStatus.FAILED), s.snapshots.last().steps.map { it.status })
        s.say("назови это сессия")
        assertTrue(s.store.names.isEmpty())
    }

    @Test fun `failed first action skips the second without claiming completion`() {
        val s = Session()
        s.store.apps[ReadyMode.STUDY] = s.studyApp
        s.fail = "timer"
        s.say("учиться")
        assertEquals(listOf("timer"), s.calls.map { it.toolId })
        assertEquals(listOf(ReadyStepStatus.FAILED, ReadyStepStatus.SKIPPED), s.snapshots.last().steps.map { it.status })
    }

    @Test fun `travel without home only opens the chosen navigator`() {
        val s = Session()
        s.store.apps[ReadyMode.TRAVEL] = s.mapsApp
        val r = s.say("я собираюсь в дорогу")!!
        assertEquals("launcher", s.calls.single().toolId)
        assertEquals(s.mapsApp.packageName, s.calls.single().arguments["app"])
        assertFalse(r.replyText.contains("домой"))
    }

    @Test fun `travel with home passes destination to the selected package`() {
        val s = Session()
        s.store.apps[ReadyMode.TRAVEL] = s.mapsApp
        s.home = "Ленина, 10"
        assertTrue(s.say("в дорогу")!!.replyText.contains("домой"))
        assertEquals("navigate", s.calls.single().toolId)
        assertEquals(mapOf("destination" to "Ленина, 10", "package" to s.mapsApp.packageName), s.calls.single().arguments)
    }

    @Test fun `address search asks the user to select a route`() {
        val s = Session()
        s.store.apps[ReadyMode.TRAVEL] = s.mapsApp
        s.home = "Ленина, 10"
        s.routeRequested = false
        val reply = s.say("в дорогу")!!.replyText
        assertTrue(reply, reply.contains("адрес дома"))
        assertTrue(reply, reply.contains("Выберите маршрут"))
        assertFalse(reply, reply.contains("Открываю маршрут домой"))
    }

    @Test fun `uninstalled app asks again before starting a timer`() {
        val s = Session()
        s.store.apps[ReadyMode.STUDY] = s.studyApp
        s.missing = s.studyApp.packageName
        assertEquals(AssistantResponseStatus.NEEDS_CLARIFICATION, s.say("учиться")!!.status)
        assertTrue(s.calls.isEmpty())
    }

    @Test fun `cancel expired selection and fresh command do not select an app`() {
        val s = Session()
        s.say("учиться")
        s.say("отмени")
        assertNull(s.say("конспекты"))
        s.say("учиться")
        s.now += 90_001
        assertNull(s.say("конспекты"))
        s.say("учиться")
        assertNull(s.say("поставь таймер на десять минут"))
        assertNull(s.say("конспекты"))
        assertTrue(s.calls.isEmpty())
    }

    @Test fun `naming expires and is cleared by unrelated requests`() {
        val s = Session()
        s.store.apps[ReadyMode.STUDY] = s.studyApp
        s.say("учиться")
        s.now += 90_001
        s.say("назови это сессия")
        assertTrue(s.store.names.isEmpty())
        s.say("учиться")
        assertNull(s.say("какая погода"))
        s.say("назови это сессия")
        assertTrue(s.store.names.isEmpty())
    }

    @Test fun `storage failures never confirm saved selection or name`() {
        val s = Session()
        s.say("учиться")
        s.store.writable = false
        assertEquals(AssistantResponseStatus.FAILED, s.say("конспекты")!!.status)
        assertTrue(s.calls.isEmpty())
        s.store.apps[ReadyMode.STUDY] = s.studyApp
        s.say("учиться")
        assertEquals(AssistantResponseStatus.FAILED, s.say("назови это сессия")!!.status)
        assertTrue(s.store.names.isEmpty())
    }

    @Test fun `delete a name does not change the mode or app`() {
        val s = Session()
        s.store.apps[ReadyMode.STUDY] = s.studyApp
        s.say("учиться")
        s.say("назови это сессия")
        assertTrue(s.controller.accepts("удали команду сессия"))
        s.say("удали команду сессия")
        assertTrue(s.store.names.isEmpty())
        assertEquals(s.studyApp, s.store.app(ReadyMode.STUDY))
    }
}
