package com.jarvis.app.ui

import android.widget.Toast
import androidx.lifecycle.lifecycleScope
import com.jarvis.app.PrefsReadyRoutines
import com.jarvis.app.InstalledAppPicker
import com.jarvis.core.routines.ReadyApp
import com.jarvis.core.routines.ReadyMode
import com.jarvis.core.routines.ReadyRoutineResult
import com.jarvis.core.routines.ReadyStepStatus
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal fun JarvisActivity.readyResultCard(result: ReadyRoutineResult): android.view.View = column(8).pad(14).apply {
    background = glassBg(skin, 18)
    addView(label("Последний сценарий · ${result.title}", 15f, skin.text, Fonts.body(this@readyResultCard, 600)))
    result.steps.forEach { step ->
        val (mark, tone) = when (step.status) {
            ReadyStepStatus.WAITING -> "○" to skin.muted
            ReadyStepStatus.RUNNING -> "◌" to skin.accent
            ReadyStepStatus.SUCCESS -> "✓" to skin.good
            ReadyStepStatus.FAILED -> "✕" to skin.danger
            ReadyStepStatus.SKIPPED -> "—" to skin.muted
        }
        addView(rowLayout(10).apply {
            gravity = android.view.Gravity.TOP
            addView(label(mark, 17f, tone))
            addView(column(2).apply {
                addView(label(step.title, 13f, skin.text, Fonts.body(this@readyResultCard, 600)))
                val detail = step.detail.ifBlank { if (step.status == ReadyStepStatus.RUNNING) "Выполняю…" else "Ожидает" }
                addView(label(detail, 12f, skin.muted))
            }, lp(0, -2, 1f))
        })
    }
    addView(button(if (result.steps.any { it.status == ReadyStepStatus.FAILED }) "Исправить шаг" else "Мои команды", false) {
        com.jarvis.app.FreeCommands.open(this@readyResultCard)
    }.apply { minHeight = dp(48); setPadding(dp(12), dp(10), dp(12), dp(10)) })
    com.jarvis.app.FreeCommands.learningSummary.takeIf { it.isNotBlank() }?.let {
        addView(label(it, 13f, skin.text))
    }
}

internal fun JarvisActivity.pickReadyApp(mode: ReadyMode, onSaved: () -> Unit) {
    InstalledAppPicker.show(this, mode.question) { pkg, label ->
        lifecycleScope.launch {
            val saved = withContext(Dispatchers.IO) { PrefsReadyRoutines(this@pickReadyApp).setApp(mode, ReadyApp(pkg, label)) }
            Toast.makeText(this@pickReadyApp, if (saved) "Запомнил: $label" else "Не удалось сохранить выбор", Toast.LENGTH_SHORT).show()
            onSaved()
        }
    }
}
