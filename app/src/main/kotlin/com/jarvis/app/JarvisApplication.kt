package com.jarvis.app

import android.app.Application
import android.util.Log
import com.jarvis.app.companion.CompanionMemory
import com.jarvis.app.companion.SystemStateObserver
import com.jarvis.app.companion.UsageStatsObserver
import com.jarvis.core.storage.ConversationJournal
import com.jarvis.core.storage.RetentionPolicy

/**
 * Корневой Application: perception + durable Companion Memory + постоянная
 * память Jarvis (`jarvis_core.db`).
 */
class JarvisApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        com.jarvis.app.updates.UpdateUi.install(this)
        // Первым делом: вылеты дальше по запуску тоже попадут в отчёт.
        CrashReports.install(this)
        SafeCoroutines.install(this)
        MainThreadWatchdog.start(this)
        NativeGuard.checkAfterStart(this)
        JarvisSettings.applyVoiceOutput(this)
        SecureKeyMigration.migrate(this)
        // Значок на рабочем столе — в стиле выбранного интерфейса (после обновления тоже).
        AppIcon.install(this)
        AppIcon.applyLater(UiMode.style(this))
        SystemStateObserver.ensureStarted(this)
        UsageStatsObserver.ensureStarted(this)
        EventRoutineRunner(this).start()

        // Постоянная память: журнал диалога, чистка старых записей,
        // восстановление пузырей UI (в фоне — главный поток не ждёт SQLite).
        ConversationJournal.install(this)
        restoreUiHistory()

        // Список приложений с названиями — в фоне, чтобы «открой …» не вешал окно.
        com.jarvis.tools.LauncherTool.warmUp(this)
        Thread({ runCatching { com.jarvis.tools.DurableTimer.rearm(this) }
            .onFailure { Log.w("Jarvis.Timer", "restore failed: ${it.message}") }
            runCatching { FreeCommands.refreshResult(this) }.onFailure { Log.w("Jarvis.Commands", "restore failed: ${it.message}") }
        }, "timer-restore").start()

        // Ранний mmap chat-модели в RAM — к моменту первой фразы веса уже горячие.
        BrainGraph.preloadChatModel(this)
    }

    private fun restoreUiHistory() {
        Thread({
            // Чистка старых записей SQLite — в фоне: если процесс поднят службой голоса, главный поток
            // должен успеть до startForeground() на медленных телефонах.
            runCatching { CompanionMemory.get(this).expireNow() }
                .onFailure { Log.w("Jarvis.Memory", "expire failed: ${it.message}") }
            runCatching { ConversationJournal.expire() }
                .onFailure { Log.w("Jarvis.ChatHistory", "expire failed: ${it.message}") }
            runCatching { CompanionMemory.get(this).expireNow() }
                .onFailure { Log.w("Jarvis.Memory", "expire failed: ${it.message}") }
            runCatching { ConversationJournal.expire() }
                .onFailure { Log.w("Jarvis.ChatHistory", "expire failed: ${it.message}") }
            val startedAt = System.currentTimeMillis()
            runCatching {
                val entries = ConversationJournal.recent(
                    limit = RetentionPolicy.STORE_RECENT_LIMIT,
                    maxAgeMs = RetentionPolicy.CONVERSATION_TTL_MS,
                )
                ConversationStore.restore(entries)
                Log.i(
                    "Jarvis.ChatHistory",
                    "ui restore n=${entries.size} in ${System.currentTimeMillis() - startedAt}ms",
                )
            }.onFailure { Log.w("Jarvis.ChatHistory", "ui restore failed: ${it.message}") }
        }, "chat-history-restore").start()
    }
}
