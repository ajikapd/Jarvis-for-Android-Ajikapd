package com.jarvis.app

import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.CopyOnWriteArrayList

/**
 * In-process activity feed for UI 3.0 Активность tab.
 * Fed from DashboardActivity event collection — not a second orchestrator.
 */
object ActivityFeed {
    data class Item(
        val id: Long,
        val title: String,
        val detail: String,
        val kind: Kind,
        val atMs: Long,
        var pendingConfirm: Boolean = false,
        var failed: Boolean = false,
    ) {
        enum class Kind { VOICE, TOOL, SYSTEM, CONFIRM, MEMORY }
    }

    private val items = CopyOnWriteArrayList<Item>()
    private var seq = 0L

    fun push(
        title: String,
        detail: String,
        kind: Item.Kind,
        pendingConfirm: Boolean = false,
        failed: Boolean = false,
    ) {
        val id = ++seq
        items.add(
            0,
            Item(
                id = id,
                title = title,
                detail = detail,
                kind = kind,
                atMs = System.currentTimeMillis(),
                pendingConfirm = pendingConfirm,
                failed = failed,
            ),
        )
        while (items.size > 80) items.removeAt(items.lastIndex)
    }

    fun all(): List<Item> = items.toList()

    fun filter(kind: Item.Kind?): List<Item> =
        if (kind == null) all() else items.filter { it.kind == kind }

    fun markResolved(id: Long, approved: Boolean) {
        items.find { it.id == id }?.let {
            it.pendingConfirm = false
            it.failed = !approved
            if (approved) {
                // mutate via replace
            }
        }
        val idx = items.indexOfFirst { it.id == id }
        if (idx >= 0) {
            val old = items[idx]
            items[idx] = old.copy(
                pendingConfirm = false,
                failed = !approved,
                title = if (approved) "✓ ${old.title}" else "✕ ${old.title}",
            )
        }
    }

    /** Понятное название действия для ленты: «Яркость», а не внутреннее «brightness». */
    fun toolTitle(toolId: String): String = TOOL_TITLES[toolId]
        ?: TOOL_TITLES.entries.firstOrNull { toolId.startsWith(it.key) }?.value
        ?: "Действие"

    private val TOOL_TITLES = mapOf(
        "flashlight" to "Фонарик", "volume" to "Громкость", "brightness" to "Яркость", "timer" to "Таймер",
        "alarm" to "Будильник", "reminder" to "Напоминание", "launcher" to "Приложение", "music" to "Музыка",
        "weather" to "Погода", "call" to "Звонок", "sms" to "SMS", "telegram" to "Telegram", "contacts" to "Контакты",
        "notifications" to "Уведомления", "system.status" to "Состояние", "system" to "Настройки", "calendar" to "Календарь",
        "memory" to "Память", "lists" to "Списки", "files" to "Файлы", "clipboard" to "Буфер обмена", "camera" to "Камера",
        "web" to "Интернет", "news" to "Новости", "rates" to "Курсы", "navigation" to "Маршрут", "screen" to "Экран",
        "ui" to "Экран", "routine" to "Сценарий", "knowledge" to "Справка", "briefing" to "Сводка", "location" to "Место",
    )

    fun formatTime(atMs: Long): String =
        SimpleDateFormat("HH:mm", Locale.getDefault()).format(Date(atMs))

    fun clear() = items.clear()
}
