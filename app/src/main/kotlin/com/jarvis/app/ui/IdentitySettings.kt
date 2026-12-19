package com.jarvis.app.ui

import android.text.InputType
import android.view.View
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import com.jarvis.app.BrainGraph
import com.jarvis.app.FreeCore
import com.jarvis.app.JarvisSettings
import com.jarvis.core.event.JarvisEvents
import com.jarvis.core.nlp.AssistantIdentity
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal fun SectionScreen.assistantNameEditor(): View {
    val c = app
    val box = c.column(10).pad(12).apply { background = c.glassBg(c.skin) }
    val input = textField("Джарвис", value = JarvisSettings.assistantName(c)).apply {
        contentDescription = "Имя ассистента"
        inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_WORDS
        setSingleLine()
        minHeight = c.dp(48)
    }
    val status = note("Под этим именем ассистент представляется в диалоге. Слово активации записывается отдельно.")
    box.addView(input)
    box.addView(status)
    box.addView(c.button("Сохранить имя", true) {
        val value = input.text.toString()
        if (!AssistantIdentity.validName(value)) {
            input.error = "До 40 символов, хотя бы одна буква. Пустое поле вернёт имя «Джарвис»."
        } else if (JarvisSettings.setAssistantName(c, value)) {
            input.error = null
            BrainGraph.invalidate()
            input.setText(JarvisSettings.assistantName(c))
            status.text = "Имя сохранено: ${JarvisSettings.assistantName(c)}. Слово активации: «${JarvisSettings.wakeWord(c)}»."
        } else {
            status.text = "Не удалось сохранить имя. Повторите."
        }
    }, lp(h = c.dp(48)))
    return box
}

internal fun SectionScreen.wakeWordEditor(): View {
    val c = app
    val box = c.column(10).pad(12).apply { background = c.glassBg(c.skin) }
    val active = c.label("", 15f, c.skin.text, Fonts.body(c, 600))
    val input = textField("Например: Пятница").apply {
        contentDescription = "Новое слово активации"
        inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_WORDS
        setSingleLine()
        minHeight = c.dp(48)
    }
    val status = note("").apply { accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE }
    var message = ""
    var resetting = false
    lateinit var render: () -> Unit
    val start = c.button("Записать 5 дублей", true) {
        val word = input.text.toString().trim()
        message = when {
            !AssistantIdentity.validWakeWord(word) -> "Введите слово или короткую фразу: только буквы, пробелы и дефис, до 120 байт."
            FreeCore.enroll.recording -> "Сначала завершите запись голоса владельца."
            FreeCore.enrollWakeWord(word) -> ""
            else -> "Сначала включите ассистента и дождитесь готовности слуха."
        }
        render()
    }
    val cancel = c.button("Отменить запись", false) { FreeCore.cancelWakeWordEnrollment() }
    val reset = c.button("Вернуть «Джарвис»", false) {
        c.showConfirm("Сохранённое слово будет удалено. Ассистент снова будет отзываться на «Джарвис».", "Вернуть «Джарвис»?") {
            resetting = true
            render()
            c.lifecycleScope.launch {
                val ok = withContext(Dispatchers.IO) { runCatching { FreeCore.clearWakeWord(c) }.getOrDefault(false) }
                resetting = false
                message = if (ok) "" else "Не удалось сбросить слово."
                if (box.isAttachedToWindow) render()
            }
        }
    }
    val power = c.button("Включить ассистента", false) { c.powerOn() }
    render = {
        val e = FreeCore.wakeEnrollment.value
        active.text = "Действующее слово: «${JarvisSettings.wakeWord(c)}»"
        input.isEnabled = !e.recording && !resetting
        start.visibility = if (e.recording) View.GONE else View.VISIBLE
        start.isEnabled = !resetting
        cancel.visibility = if (e.recording) View.VISIBLE else View.GONE
        reset.visibility = if (!e.recording && JarvisSettings.wakeWord(c) != "Джарвис") View.VISIBLE else View.GONE
        reset.isEnabled = !resetting
        power.visibility = if (!FreeCore.running()) View.VISIBLE else View.GONE
        status.text = when {
            resetting -> "Возвращаю штатное слово…"
            e.recording -> "Скажите «${e.text}» пять раз с паузами. Записано: ${e.got} из ${e.need}. ${e.message}"
            message.isNotBlank() -> message
            e.message.isNotBlank() -> e.message
            else -> "Запись и распознавание выполняются на телефоне. До успешного сохранения действует прежнее слово."
        }
    }
    box.addView(active)
    box.addView(input)
    val name = JarvisSettings.assistantName(c)
    if (name != "Джарвис" && AssistantIdentity.validWakeWord(name)) {
        box.addView(c.button("Подставить имя «$name»", false) { if (input.isEnabled) input.setText(name) }, lp(h = c.dp(48)))
    }
    box.addView(status)
    listOf(start, cancel, reset, power).forEach { box.addView(it, lp(h = c.dp(48))) }
    render()
    val job = c.lifecycleScope.launch {
        withContext(Dispatchers.IO) { runCatching { FreeCore.get(c) } }
        render()
        c.repeatOnLifecycle(Lifecycle.State.STARTED) {
            launch { FreeCore.wakeEnrollment.collect { message = ""; render() } }
            launch { JarvisEvents.assistantState.collect { render() } }
        }
    }
    box.addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
        override fun onViewAttachedToWindow(v: View) = Unit
        override fun onViewDetachedFromWindow(v: View) { job.cancel() }
    })
    return box
}
