package com.jarvis.app

import com.jarvis.core.event.AssistantEvent
import com.jarvis.core.event.JarvisEvents
import com.jarvis.core.routines.ReadyRoutineResult

/** Снимки доступны и после возвращения из открытого приложения, когда Activity не слушала события. */
object ReadyRoutineResults {
    private val results = LinkedHashMap<String, ReadyRoutineResult>()

    @Synchronized
    fun publish(result: ReadyRoutineResult) {
        results[result.requestId] = result
        while (results.size > 20) results.remove(results.keys.first())
        JarvisEvents.publish(AssistantEvent.ReadyRoutineUpdated(result))
    }

    @Synchronized
    fun all(): List<ReadyRoutineResult> = results.values.toList()
}
