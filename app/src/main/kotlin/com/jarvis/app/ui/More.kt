package com.jarvis.app.ui

import com.jarvis.app.FreeCore

import com.jarvis.core.routines.CommandBuilder as CB
import android.content.Intent
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.SeekBar
import android.widget.Toast
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import com.jarvis.app.BrainGraph
import com.jarvis.app.JarvisSettings
import com.jarvis.app.ModelCatalog
import com.jarvis.app.ModelManager
import com.jarvis.app.SecureKeyStore
import com.jarvis.app.TestConsoleActivity
import com.jarvis.app.UsageGuideActivity
import com.jarvis.app.UiMode
import com.jarvis.core.startup.UiStyle
import com.jarvis.app.VoiceController
import com.jarvis.app.VoiceIdentity
import com.jarvis.core.llm.CloudKeyValidator
import com.jarvis.core.llm.KeyFormat
import com.jarvis.onboarding.PermissionsHelper
import com.jarvis.wakeword.VoicePrint
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Раздел «Ещё»: заголовок и построитель содержимого. */
class MoreSection(val title: String, val sub: String, val icon: String, val build: SectionScreen.(LinearLayout) -> Unit)

class MoreScreen(host: JarvisActivity) : Screen(host) {
    private val body = host.column(10)

    override val view: View = host.column().apply {
        addView(header("Ещё", false))
        addView(scroll(body), lp(h = 0, weight = 1f))
    }

    override fun onShow() {
        body.removeAllViews()
        val on = host.isOn
        body.addView(card("J.A.R.V.I.S.", if (on) "Ассистент включён" else "Ассистент выключен", Ic.GLOBE))
        val menu = host.column().apply { background = host.glassBg(skin) }
        fun add(title: String, sub: String, icon: String, action: () -> Unit) {
            menu.addView(card(title, sub, icon, onClick = action).apply { background = null })
        }
        add("Рутины", "Сценарии, рекомендации, дела", Ic.CLOCK) { host.show(JarvisActivity.ROUTINES) }
        Sections.ALL.take(6).forEach { s -> add(s.title, s.sub, s.icon) { host.openSection(s) } }
        add("Система", "Службы, нагрузка, состояние", Ic.CHART) { host.show(JarvisActivity.STATUS) }
        Sections.ALL.drop(6).forEach { s ->
            add(if (s.title == "Мои команды") "Цепочки и сценарии" else s.title, s.sub, s.icon) { host.openSection(s) }
            if (s.title == "Мои команды") add("Чему я научился", "Личные названия, привычки и показ действий", Ic.BRAIN) { com.jarvis.app.FreeCommands.open(host, "learning") }
        }
        body.addView(menu)
    }
}

class SectionScreen(host: JarvisActivity) : Screen(host) {
    private val root = host.column()
    var section: MoreSection? = null
        private set
    override val view: View = root

    fun bind(s: MoreSection) { section = s }

    override fun onShow() {
        val s = section ?: return
        root.removeAllViews()
        root.addView(header(s.title, true))
        val body = host.column(10)
        // Сломанная строка не должна закрывать всё приложение: показываем, что успели, и пишем отчёт.
        runCatching { s.build(this, body) }.onFailure { e ->
            com.jarvis.app.CrashReports.record(host, "раздел «${s.title}»", e)
            body.addView(note("Часть раздела не открылась на этом телефоне. Отчёт сохранён: «Помощь и диагностика → Отправить отчёт об ошибке»."))
        }
        root.addView(scroll(body), lp(h = 0, weight = 1f))
    }

    val app get() = host
    val prefs get() = JarvisSettings.prefs(host)

    fun head(text: String) = section(text)
    fun note(text: String) = host.label(text, 13f, skin.muted).apply { setPadding(host.dp(4), 0, host.dp(4), 0) }

    fun toggle(title: String, sub: String?, value: Boolean, onChange: (Boolean) -> Unit): View {
        val sw = SwitchView(host, skin, value)
        return card(title, sub, trailing = sw).apply {
            tap { sw.checked = !sw.checked; onChange(sw.checked) }
        }
    }

    fun pref(title: String, sub: String?, key: String, default: Boolean) =
        toggle(title, sub, prefs.getBoolean(key, default)) { prefs.edit().putBoolean(key, it).apply() }

    fun options(title: String, labels: List<String>, selected: Int, onPick: (Int) -> Unit): View {
        val box = host.column(9).pad(12).apply { background = host.glassBg(skin) }
        if (title.isNotEmpty()) box.addView(host.label(title, 15f, skin.text, Fonts.body(host, 600)))
        box.addView(host.segment(labels, selected.coerceAtLeast(0), onPick), lp(h = host.dp(36)))
        return box
    }

    /** Ключи никогда не показываются: только «сохранён» или «нет». */
    fun keyRow(title: String, sub: String, provider: String): View {
        val store = SecureKeyStore(host)
        val box = host.column(8)
        val tag = host.label("", 12f, skin.muted)
        fun refresh() {
            val has = store.hasKey(provider)
            tag.text = if (has) "Сохранён" else "Нет"
            tag.setTextColor(if (has) skin.good else skin.muted)
        }
        val form = host.column(8).pad(10).apply { background = host.glassBg(skin); visibility = View.GONE }
        // Итог проверки ключа: виден и после того, как форма свернулась.
        val verdict = host.label("", 12.5f, skin.muted).apply { visibility = View.GONE; setPadding(host.dp(6), 0, host.dp(6), 0) }
        val checkable = !provider.startsWith("custom_")
        fun check(key: String?) {
            val k = key?.takeIf { it.isNotBlank() } ?: store.getKey(provider)
            if (k.isNullOrBlank()) { verdict.text = "Сначала вставьте ключ"; verdict.setTextColor(skin.muted); verdict.visibility = View.VISIBLE; return }
            verdict.text = "Проверяю ключ…"
            verdict.setTextColor(skin.muted)
            verdict.visibility = View.VISIBLE
            Thread({
                val v = runCatching { com.jarvis.brain.cloud.CloudKeyCheck.check(provider, k, JarvisSettings.cloudBaseUrl(host)) }
                    .getOrElse { com.jarvis.core.llm.KeyCheckVerdict.Verdict(false, "Не удалось проверить: ${it.message}") }
                host.runOnUiThread {
                    if (!verdict.isAttachedToWindow) return@runOnUiThread
                    verdict.text = v.text
                    verdict.setTextColor(if (v.ok) skin.good else skin.danger)
                }
            }, "key-check").start()
        }
        val input = textField("Вставьте ключ", secret = true)
        form.addView(input, lp(h = host.dp(42)))
        val btns = host.rowLayout(10)
        btns.addView(host.button("Удалить", false) {
            store.clearKey(provider)
            input.setText("")
            BrainGraph.onCloudKeyChanged(provider)
            BrainGraph.invalidate()
            refresh()
        }, lp(0, host.dp(44), 1f))
        btns.addView(host.button("Сохранить", true) {
            val clean = CloudKeyValidator.sanitizeKey(input.text?.toString())
            if (CloudKeyValidator.isStubKey(clean)) {
                Toast.makeText(host, "Ключ не подходит", Toast.LENGTH_SHORT).show()
            } else {
                // Частая ошибка: ключ Groq вставили в строку Gemini или наоборот. Узнаём по началу.
                val target = KeyFormat.providerOf(clean)?.takeIf { it != provider && provider in KeyFormat.CHAT } ?: provider
                store.setKey(target, clean)
                input.setText("")
                BrainGraph.onCloudKeyChanged(target)
                BrainGraph.invalidate()
                if (target != provider) {
                    Toast.makeText(host, "Это ключ ${KeyFormat.title(target)} — сохранил его туда", Toast.LENGTH_LONG).show()
                }
                if (!JarvisSettings.preferCloudLlm(host)) {
                    Toast.makeText(host, "Ключ сохранён. Чтобы он работал, выберите маршрут «Гибрид» или «Облако»", Toast.LENGTH_LONG).show()
                }
                refresh()
                form.visibility = View.GONE
                // Сразу проверяем: «Сохранён» ещё не значит «работает».
                if (checkable && target == provider) check(clean)
            }
        }, lp(0, host.dp(44), 1f))
        form.addView(btns)
        if (checkable) {
            form.addView(host.button("Проверить ключ", false) { check(CloudKeyValidator.sanitizeKey(input.text?.toString())) }, lp(h = host.dp(44)))
        }
        box.addView(card(title, sub, trailing = tag) { form.visibility = if (form.visibility == View.GONE) View.VISIBLE else View.GONE })
        box.addView(form)
        box.addView(verdict)
        refresh()
        return box
    }

    fun textField(hint: String, secret: Boolean = false, value: String = "") = EditText(host).apply {
        this.hint = hint
        setText(value)
        setHintTextColor(skin.muted)
        setTextColor(skin.text)
        textSize = 14f
        background = host.glassBg(skin, 10)
        setPadding(host.dp(12), 0, host.dp(12), 0)
        inputType = if (secret) InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD else InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
    }

    /** Адрес облачного сервера: сохраняется при выходе из поля. */
    fun urlField(hint: String, value: String, save: (String) -> Unit): View = textField(hint, value = value).apply {
        setOnFocusChangeListener { _, focused -> if (!focused) { save(text.toString()); BrainGraph.invalidate() } }
        layoutParams = lp(h = host.dp(42))
    }

    fun link(title: String, sub: String?, action: () -> Unit) = card(title, sub, onClick = action)

    fun threshold(): View {
        val box = host.column(8).pad(12).apply { background = host.glassBg(skin) }
        val value = host.label("", 15f, skin.accent, Fonts.display(host))
        fun show(v: Float) { value.text = "%.2f".format(v) }
        val cur = JarvisSettings.brainConfidenceThreshold(host)
        show(cur)
        box.addView(host.rowLayout().apply {
            addView(host.label("Порог уверенности", 15f, skin.text, Fonts.body(host, 600)), lp(0, -2, 1f))
            addView(value)
        })
        box.addView(SeekBar(host).apply {
            max = 60
            progress = ((cur - .3f) * 100).toInt()
            setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(s: SeekBar?, p: Int, user: Boolean) { if (user) { show(.3f + p / 100f); JarvisSettings.setBrainConfidenceThreshold(host, .3f + p / 100f) } }
                override fun onStartTrackingTouch(s: SeekBar?) = Unit
                override fun onStopTrackingTouch(s: SeekBar?) = Unit
            })
        })
        box.addView(host.label("Ниже: чаще выполняет сам. Выше: чаще переспрашивает.", 12f, skin.muted))
        return box
    }

    /** Редактор своей команды: фраза, режим (цепочка или агент), шаги. */
    fun commandEditor(existing: String?) {
        val store = com.jarvis.app.PrefsCustomRoutines(host)
        val oldSteps = existing?.let { store.steps(it) }.orEmpty()
        var mode = if (existing == null) CB.Mode.CHAIN else CB.modeOf(oldSteps)
        val form = host.column(12)
        val trigger = textField("Например: поехали", value = existing.orEmpty()).apply {
            setSingleLine()
            inputType = InputType.TYPE_CLASS_TEXT
            minHeight = host.dp(52)
            setPadding(host.dp(14), host.dp(12), host.dp(14), host.dp(12))
        }
        val body = textField("", value = if (existing == null) "" else CB.bodyOf(oldSteps)).apply {
            minLines = 4
            gravity = android.view.Gravity.TOP
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE
            setPadding(host.dp(14), host.dp(12), host.dp(14), host.dp(12))
        }
        val modes = android.widget.RadioGroup(host).apply { orientation = android.widget.RadioGroup.VERTICAL }
        fun option(title: String) = android.widget.RadioButton(host).apply {
            text = title; id = View.generateViewId(); textSize = 14f
            typeface = Fonts.body(host, 600); setTextColor(skin.text)
            buttonTintList = android.content.res.ColorStateList.valueOf(skin.accent)
            gravity = android.view.Gravity.CENTER_VERTICAL
            minHeight = host.dp(52); setPadding(host.dp(12), host.dp(8), host.dp(12), host.dp(8))
        }
        val chainBtn = option("Цепочка команд")
        val agentBtn = option("Задание агенту")
        modes.addView(chainBtn, android.widget.RadioGroup.LayoutParams(-1, -2))
        modes.addView(agentBtn, android.widget.RadioGroup.LayoutParams(-1, -2).apply {
            topMargin = host.dp(10)
        })
        val templates = host.button("Добавить готовый шаг", false) {}.apply {
            minHeight = host.dp(48); setPadding(host.dp(12), host.dp(10), host.dp(12), host.dp(10))
        }
        fun applyMode() {
            body.hint = if (mode == CB.Mode.CHAIN) "Каждый шаг с новой строки:\nвключи блютуз\nвключи музыку" else "Что сделать словами: открой Яндекс Go и вызови такси домой"
            templates.visibility = if (mode == CB.Mode.CHAIN) View.VISIBLE else View.GONE
            listOf(chainBtn, agentBtn).forEach { it.background = host.glassBg(skin, 14, if (it.isChecked) alpha(skin.accent, .14f) else skin.glass, if (it.isChecked) alpha(skin.accent, .45f) else skin.line) }
        }
        modes.check(if (mode == CB.Mode.CHAIN) chainBtn.id else agentBtn.id)
        modes.setOnCheckedChangeListener { _, id -> mode = if (id == agentBtn.id) CB.Mode.AGENT else CB.Mode.CHAIN; applyMode() }
        templates.setOnClickListener {
            com.jarvis.app.FreeCommandDialog.Builder(host).setTitle("Готовый шаг").setIcon(Ic.BOLT)
                .setItems(CB.TEMPLATES.toTypedArray()) { _, i ->
                    val cur = body.text.toString().trimEnd()
                    body.setText(if (cur.isEmpty()) CB.TEMPLATES[i] else cur + "\n" + CB.TEMPLATES[i])
                    body.setSelection(body.text.length)
                }.setNegativeButton("Отмена", null).show()
        }
        applyMode()
        form.addView(host.label("Фраза запуска", 12f, skin.muted, Fonts.body(host, 600)))
        form.addView(trigger)
        form.addView(modes)
        form.addView(body)
        form.addView(templates)
        val hintView = note("Для работы агента включите службу Jarvis в специальных возможностях. Важные действия потребуют подтверждения.")
        form.addView(hintView)
        fun save(): String? {
            val reserved = (com.jarvis.core.nlp.Routines.builtInNames.map { CB.key(it) }.toSet() +
                com.jarvis.app.PrefsReadyRoutines(host).aliases().keys +
                setOf("учиться", "учеба", "в дорогу", "я собираюсь учиться", "я собираюсь в дорогу")) - setOfNotNull(existing?.let { CB.key(it) })
            return when (val r = CB.build(trigger.text.toString(), mode, body.text.toString(), reserved)) {
                is CB.Result.Error -> { android.widget.Toast.makeText(host, r.message, android.widget.Toast.LENGTH_LONG).show(); null }
                is CB.Result.Ok -> {
                    if (existing != null && CB.key(existing) != r.trigger) store.remove(existing)
                    store.put(r.trigger, r.steps)
                    r.trigger
                }
            }
        }
        val dialog = com.jarvis.app.FreeCommandDialog.Builder(host)
            .setTitle(if (existing == null) "Новая команда" else "Команда «$existing»")
            .setIcon(Ic.BOLT).setSubtitle("Своя фраза и действия по порядку")
            .setView(form)
            .setPositiveButton("Сохранить", null)
            .setNeutralButton("Проверить", null)
            .setNegativeButton(if (existing == null) "Отмена" else "Удалить", null)
            .create()
        dialog.setOnShowListener {
            dialog.getButton(android.app.AlertDialog.BUTTON_POSITIVE).setOnClickListener {
                if (save() != null) { dialog.dismiss(); onShow() }
            }
            dialog.getButton(android.app.AlertDialog.BUTTON_NEUTRAL).setOnClickListener {
                val name = save() ?: return@setOnClickListener
                if (com.jarvis.app.VoiceController.isRunning) {
                    com.jarvis.app.VoiceController.notifyRequest(com.jarvis.core.common.model.UserRequest(name))
                    android.widget.Toast.makeText(host, "Выполняю «$name»", android.widget.Toast.LENGTH_SHORT).show()
                } else {
                    android.widget.Toast.makeText(host, "Сохранено. Включите ассистента, чтобы проверить.", android.widget.Toast.LENGTH_LONG).show()
                }
                dialog.dismiss()
                onShow()
            }
            dialog.getButton(android.app.AlertDialog.BUTTON_NEGATIVE).setOnClickListener {
                if (existing != null) store.remove(existing)
                dialog.dismiss()
                onShow()
            }
        }
        dialog.show()
    }

    /** Выбор голоса Джарвиса: фирменный вшит, остальные скачиваются. Выбор сразу звучит пробной фразой. */
    fun voicePicker(): View {
        val box = host.column(8)
        val mgr = ModelManager.get(host)
        mgr.refreshAll()
        fun render() {
            box.removeAllViews()
            val chosen = com.jarvis.app.VoiceCatalog.selectedId(host)
            com.jarvis.app.VoiceCatalog.ALL.forEach { v ->
                val ready = com.jarvis.app.VoiceCatalog.isReady(host, v) || v.id in setOf("jarvis", "cinema")
                val st = v.downloadId?.let { mgr.status(it) }
                val tag = when {
                    v.id == chosen -> host.label("Выбран", 12f, skin.good)
                    st?.state == ModelManager.State.DOWNLOADING -> host.label("${(st.progress * 100).toInt()}%", 12f, skin.accent)
                    ready -> host.label("Выбрать", 12f, skin.accent)
                    else -> host.label(if (v.coreVoice != null) "Нет модели" else "Скачать", 12f, skin.onAccent, Fonts.body(host, 700)).apply {
                        background = host.glassBg(skin, 14, skin.accent, skin.accent)
                        setPadding(host.dp(12), host.dp(6), host.dp(12), host.dp(6))
                    }
                }
                box.addView(card(v.title, v.about, trailing = tag) {
                    when {
                        ready -> {
                            if (!com.jarvis.app.VoiceCatalog.select(host, v.id)) {
                                Toast.makeText(host, "Не удалось выбрать голос", Toast.LENGTH_SHORT).show()
                                return@card
                            }
                            render()
                            com.jarvis.app.VoiceController.reloadVoice {
                                // У голоса «из фильма» пробная фраза начинается с его записи.
                                val demo = if (v.id == "cinema") "К вашим услугам, сэр. Так теперь звучит мой голос."
                                else "Добрый день, сэр. Так теперь звучит мой голос."
                                host.runOnUiThread { com.jarvis.app.VoiceController.speak(demo) }
                            }
                        }
                        st?.state != ModelManager.State.DOWNLOADING -> v.downloadId?.let { mgr.download(it) }
                    }
                })
            }
            if (!com.jarvis.app.VoiceController.isRunning) {
                box.addView(note("Включите ассистента, чтобы сразу услышать выбранный голос."))
            }
        }
        render()
        val job = host.lifecycleScope.launch {
            host.repeatOnLifecycle(Lifecycle.State.STARTED) { mgr.statuses.collect { if (box.isAttachedToWindow) render() } }
        }
        box.addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
            override fun onViewAttachedToWindow(v: View) = Unit
            override fun onViewDetachedFromWindow(v: View) { job.cancel() }
        })
        return box
    }

    /** Громкость голоса Джарвиса: проценты внутри выбранного потока. Пробная фраза при отпускании. */
    fun voiceVolume(): View {
        val box = host.column(8).pad(12).apply { background = host.glassBg(skin) }
        val value = host.label("", 15f, skin.accent, Fonts.display(host))
        val cur = JarvisSettings.voiceVolume(host)
        value.text = "$cur%"
        box.addView(host.rowLayout().apply {
            addView(host.label("Громкость голоса", 15f, skin.text, Fonts.body(host, 600)), lp(0, -2, 1f))
            addView(value)
        })
        box.addView(SeekBar(host).apply {
            max = 90
            progress = cur - 10
            setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(s: SeekBar?, p: Int, user: Boolean) {
                    if (!user) return
                    value.text = "${p + 10}%"
                    JarvisSettings.setVoiceOutput(host, volume = p + 10)
                }
                override fun onStartTrackingTouch(s: SeekBar?) = Unit
                override fun onStopTrackingTouch(s: SeekBar?) {
                    if (VoiceController.isRunning) VoiceController.speak("Так меня слышно, сэр.")
                }
            })
        })
        box.addView(host.label("Общую громкость меняют кнопки телефона.", 12f, skin.muted))
        return box
    }

    fun models(into: LinearLayout) {
        val mgr = ModelManager.get(host)
        mgr.refreshAll()
        val list = host.column(10)
        into.addView(list)
        fun render() {
            list.removeAllViews()
            ModelCatalog.ALL.forEach { e ->
                val st = mgr.status(e.id)
                val tag = when (st.state) {
                    ModelManager.State.READY -> host.label("Готово", 12f, skin.good)
                    ModelManager.State.DOWNLOADING -> host.label("${(st.progress * 100).toInt()}%", 12f, skin.accent)
                    else -> host.label("Скачать", 12f, skin.onAccent, Fonts.body(host, 700)).apply {
                        background = host.glassBg(skin, 14, skin.accent, skin.accent)
                        setPadding(host.dp(12), host.dp(6), host.dp(12), host.dp(6))
                        tap { mgr.download(e.id) }
                    }
                }
                list.addView(card(e.title, "${e.subtitle}, ${e.sizeBytes / 1_000_000} МБ", trailing = tag))
            }
        }
        render()
        val job = host.lifecycleScope.launch {
            host.repeatOnLifecycle(Lifecycle.State.STARTED) { mgr.statuses.collect { if (list.isAttachedToWindow) render() } }
        }
        list.addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
            override fun onViewAttachedToWindow(v: View) = Unit
            override fun onViewDetachedFromWindow(v: View) { job.cancel() }
        })
    }

    /**
     * Слух из ядра: образец голоса записывает само ядро — 5 раз «Джарвис» (звук у ядра, отдельная
     * модель Free тут не нужна). Затем «Только мой голос» включает проверку в ядре.
     */
    private fun coreVoiceLock(): View {
        val box = host.column(10)
        lateinit var render: () -> Unit
        render = render@{
            box.removeAllViews()
            val e = FreeCore.enroll
            when {
                e.recording -> {
                    box.addView(card("Скажите «${JarvisSettings.wakeWord(host)}» — ${e.got} из ${e.need}", "Как обычно, с паузой между словами. Не закрывайте экран."))
                }
                !FreeCore.enrolled(host) -> {
                    val sub = when {
                        e.timeout -> "Не набралось (${e.got} из ${e.need}). Попробуйте ещё раз, когда рядом тихо."
                        !FreeCore.running() -> "Сначала включите ассистента — нажмите на ядро."
                        else -> "Нажмите и 5 раз скажите «${JarvisSettings.wakeWord(host)}». Потом чужой голос не разбудит ассистента."
                    }
                    box.addView(card("Записать образец голоса", sub) {
                        if (!FreeCore.startEnroll(5)) {
                            android.widget.Toast.makeText(host, "Сначала включите ассистента", android.widget.Toast.LENGTH_SHORT).show()
                        }
                        render()
                    })
                }
                else -> {
                    if (e.done) box.addView(note("Образец записан, сэр."))
                    box.addView(toggle("Только мой голос", "Чужой голос не разбудит Джарвиса и не отдаст команду", JarvisSettings.voiceLock(host)) {
                        JarvisSettings.setVoiceLock(host, it)
                        FreeCore.voiceLock(it)
                    })
                    box.addView(card("Записать голос заново", "Предыдущий образец будет заменён") {
                        FreeCore.clearVoice()
                        FreeCore.startEnroll(5)
                        render()
                    })
                }
            }
        }
        render()
        FreeCore.onEnroll = { host.runOnUiThread { if (box.isAttachedToWindow) render() } }
        box.addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
            override fun onViewAttachedToWindow(v: View) = Unit
            override fun onViewDetachedFromWindow(v: View) { FreeCore.onEnroll = null }
        })
        return box
    }

    /** Запись образца голоса и включение режима «Только мой голос». */
    fun voiceLock(): View {
        if (JarvisSettings.coreHearing(host) && FreeCore.available(host)) return coreVoiceLock()
        val box = host.column(10)
        val mgr = ModelManager.get(host)
        val samples = ArrayList<FloatArray>()
        val phrases = ArrayList<List<FloatArray>>()
        var recording = false
        var hint: String? = null
        lateinit var render: () -> Unit
        fun record(ms: Int, onDone: suspend (FloatArray) -> Unit) {
            recording = true
            hint = null
            render()
            val started = VoiceController.recordVoiceSample(ms) { pcm ->
                host.lifecycleScope.launch {
                    onDone(pcm)
                    recording = false
                    render()
                }
            }
            if (!started) {
                recording = false
                hint = "Сначала включите ассистента."
                render()
            }
        }
        render = render@{
            box.removeAllViews()
            val needed = VoicePrint.SAMPLES_NEEDED
            when {
                !VoiceIdentity.modelReady(host) -> {
                    val st = mgr.status(VoiceIdentity.MODEL_ID)
                    if (st.state == ModelManager.State.DOWNLOADING) {
                        box.addView(card("Скачивается модель", "${(st.progress * 100).toInt()}%"))
                    } else {
                        box.addView(card("Скачать модель узнавания", "Нужна один раз, 28 МБ") { mgr.download(VoiceIdentity.MODEL_ID) })
                    }
                }
                samples.isNotEmpty() || !VoiceIdentity.enrolled(host) -> {
                    val title = if (recording) "Говорите: «Джарвис»" else "Запись ${samples.size + 1} из $needed"
                    val sub = hint ?: "Нажмите и скажите «Джарвис» как обычно. Три последние записи с двух шагов."
                    box.addView(card(title, sub) {
                        if (recording) return@card
                        record(SAMPLE_MS) { pcm ->
                            val embedding = withContext(Dispatchers.Default) { VoiceIdentity.embedSample(host, pcm) }
                            if (embedding == null) {
                                hint = "Не расслышал, повторите громче."
                            } else {
                                samples += embedding
                                if (samples.size >= needed) {
                                    withContext(Dispatchers.IO) { VoiceIdentity.save(host, samples.toList()) }
                                    samples.clear()
                                }
                            }
                        }
                    })
                }
                !VoiceIdentity.phrasesEnrolled(host) -> {
                    val all = VoiceIdentity.PHRASES
                    val title = if (recording) "Читайте вслух, 6 секунд" else "Фраза ${phrases.size + 1} из ${all.size}"
                    val sub = "«${all[phrases.size]}»" + (hint?.let { "\n$it" } ?: "")
                    box.addView(card(title, sub) {
                        if (recording) return@card
                        record(VoiceIdentity.PHRASE_MS) { pcm ->
                            val pieces = withContext(Dispatchers.Default) { VoiceIdentity.embedPhrase(host, pcm) }
                            if (pieces.isEmpty()) {
                                hint = "Не расслышал, повторите громче."
                            } else {
                                phrases += pieces
                                if (phrases.size >= all.size) {
                                    withContext(Dispatchers.IO) { VoiceIdentity.savePhrases(host, phrases.toList()) }
                                    phrases.clear()
                                }
                            }
                        }
                    })
                    box.addView(note("Фразы нужны, чтобы Джарвис принимал команды только от вас."))
                }
                else -> {
                    box.addView(toggle("Только мой голос", "Чужой голос не разбудит Джарвиса и не отдаст команду", JarvisSettings.voiceLock(host)) {
                        JarvisSettings.setVoiceLock(host, it)
                        VoiceIdentity.warm(host)
                    })
                    box.addView(note("Выучено на ваших командах: ${VoiceIdentity.learnedCount(host)}"))
                    if (!com.jarvis.app.VoiceSecondCheck.modelReady(host)) {
                        val st2 = mgr.status(com.jarvis.app.VoiceSecondCheck.MODEL_ID)
                        if (st2.state == ModelManager.State.DOWNLOADING) {
                            box.addView(card("Скачивается точная проверка", "${(st2.progress * 100).toInt()}%"))
                        } else {
                            box.addView(card("Точная проверка голоса", "Вдвое реже пропускает чужой голос. Скачать один раз, 68 МБ") {
                                mgr.download(com.jarvis.app.VoiceSecondCheck.MODEL_ID)
                            })
                        }
                    } else {
                        val (own, imp) = com.jarvis.app.VoiceSecondCheck.learnedCounts(host)
                        box.addView(note("Точная проверка голоса включена. Выучено: ваших «Джарвис» $own, чужих голосов и шумов $imp."))
                    }
                    box.addView(card("Записать голос заново", "Предыдущий образец будет заменён") {
                        VoiceIdentity.forget(host)
                        render()
                    })
                }
            }
        }
        render()
        val job = host.lifecycleScope.launch {
            host.repeatOnLifecycle(Lifecycle.State.STARTED) {
                mgr.statuses.collect {
                    if (box.isAttachedToWindow && samples.isEmpty() && phrases.isEmpty() && !recording) render()
                }
            }
        }
        box.addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
            override fun onViewAttachedToWindow(v: View) = Unit
            override fun onViewDetachedFromWindow(v: View) { job.cancel() }
        })
        return box
    }

    /** Смена слова активации применяется перезапуском голосового движка. */
    fun restartVoice() {
        if (VoiceController.isRunning) {
            VoiceController.stop(host)
            VoiceController.start(host)
        }
    }

    fun skins(): View {
        val row = host.rowLayout(6)
        val cur = Skins.current(host).id
        Skins.list(host).forEach { s ->
            val box = host.column().pad(2, 9).apply {
                gravity = Gravity.CENTER
                background = host.glassBg(this@SectionScreen.skin, 14, this@SectionScreen.skin.glass, if (s.id == cur) this@SectionScreen.skin.accent else this@SectionScreen.skin.line)
                addView(View(host).apply {
                    background = android.graphics.drawable.GradientDrawable().apply {
                        shape = android.graphics.drawable.GradientDrawable.OVAL
                        if (s.premium) {
                            // Премиум: схема — это «свет» Джарвиса, показываем его как маленький орб.
                            gradientType = android.graphics.drawable.GradientDrawable.RADIAL_GRADIENT
                            gradientRadius = host.dp(14).toFloat()
                            setGradientCenter(.35f, .3f)
                            colors = intArrayOf(android.graphics.Color.WHITE, s.accent, s.accent2)
                        } else setColor(s.accent)
                        setStroke(1, this@SectionScreen.skin.line)
                    }
                }, lp(host.dp(24), host.dp(24)))
                addView(host.label(s.title, 10.5f, this@SectionScreen.skin.text, gravity = Gravity.CENTER, lines = 1).apply { setPadding(0, host.dp(6), 0, 0) })
                tap { Skins.set(host, s); host.recreate() }
            }
            row.addView(box, lp(0, -2, 1f))
        }
        return row
    }
}

private const val SAMPLE_MS = 2500

object Sections {
    private val ASR_MODES = listOf("AUTO", "CLOUD_PREFERRED", "LOCAL_ONLY")
    private val MODE_LABELS = listOf("Авто", "Облако", "Локально")
    private val PERSONA_LABELS = listOf("Джарвис", "Друг", "Кратко", "Инженер")
    private val PROFILE_LABELS = listOf("Быстро", "Баланс", "Качество")
    private val ROUTER_MODES = listOf("HYBRID", "LOCAL", "CLOUD")

    val ALL: List<MoreSection> = listOf(
        MoreSection("Голос и слух", "Слово активации, распознавание, синтез", Ic.MIC) { b ->
            val c = app
            b.addView(link("Имя ассистента", JarvisSettings.assistantName(c)) {
                c.openSection(Sections.ALL.first { it.title == "Характер и ответы" })
            })
            b.addView(head("Слово активации"))
            b.addView(toggle("Активация словом", "Команда начинается с сохранённого обращения", JarvisSettings.wakeEnabled(c)) { JarvisSettings.setWakeEnabled(c, it); restartVoice() })
            b.addView(wakeWordEditor())
            b.addView(options("Чувствительность", listOf("Низкая", "Средняя", "Высокая"), JarvisSettings.wakeSensitivity(c)) { JarvisSettings.setWakeSensitivity(c, it); restartVoice() })
            b.addView(voiceLock())
            b.addView(head("Голос ассистента"))
            b.addView(voicePicker())
            b.addView(head("Звук"))
            b.addView(toggle("Сигнал активации", "Короткий «бип», когда Джарвис услышал своё имя", JarvisSettings.wakeChime(c)) { JarvisSettings.setWakeChime(c, it) })
            b.addView(toggle("Громкость как у музыки", "Голос регулируется кнопками громкости, как видео и музыка", JarvisSettings.voiceFollowsMedia(c)) { JarvisSettings.setVoiceOutput(c, followMedia = it) })
            b.addView(voiceVolume())
            b.addView(head("Разговор"))
            b.addView(toggle("Продолжать разговор", "Без повторного обращения", JarvisSettings.conversationMode(c)) { JarvisSettings.setConversationMode(c, it) })
            b.addView(pref("Подстраивать слух", "Адаптивное прослушивание", "adaptive_listening", true))
            b.addView(pref("Беречь батарею ниже 20%", "Экономный режим прослушивания", "low_power", false))
            b.addView(head("Распознавание речи"))
            b.addView(options("Режим", MODE_LABELS, ASR_MODES.indexOf(JarvisSettings.asrMode(c))) { JarvisSettings.setAsrMode(c, ASR_MODES[it]); BrainGraph.invalidate() })
            b.addView(urlField("Адрес облачного распознавания", JarvisSettings.asrCloudBaseUrl(c)) { JarvisSettings.setAsrCloudBaseUrl(c, it) })
            b.addView(keyRow("Ключ распознавания", "Для своего сервера", "custom_asr"))
            b.addView(head("Синтез речи"))
            b.addView(options("Режим", MODE_LABELS, ASR_MODES.indexOf(JarvisSettings.ttsMode(c))) { JarvisSettings.setTtsMode(c, ASR_MODES[it]); BrainGraph.invalidate() })
            b.addView(note("Апрель и Сова работают без интернета. Ксения использует Silero на вашем сервере, при его недоступности — Сову."))
            b.addView(urlField("Адрес облачного синтеза", JarvisSettings.ttsCloudBaseUrl(c)) { JarvisSettings.setTtsCloudBaseUrl(c, it) })
            b.addView(keyRow("Ключ синтеза", "Для своего сервера", "custom_tts"))
        },
        MoreSection("Характер и ответы", "Личность, скорость, уверенность", Ic.FACE) { b ->
            val c = app
            b.addView(head("Имя ассистента"))
            b.addView(assistantNameEditor())
            b.addView(head("Личность"))
            b.addView(options("", PERSONA_LABELS, JarvisSettings.PERSONAS.indexOf(JarvisSettings.persona(c))) { JarvisSettings.setPersona(c, JarvisSettings.PERSONAS[it]); BrainGraph.invalidate() })
            b.addView(note("Джарвис: дворецкий, обращение «сэр»"))
            b.addView(head("Ответ"))
            b.addView(options("Скорость и качество", PROFILE_LABELS, JarvisSettings.CHAT_PROFILES.indexOf(JarvisSettings.chatProfile(c))) { JarvisSettings.setChatProfile(c, JarvisSettings.CHAT_PROFILES[it]) })
            b.addView(head("Понимание"))
            b.addView(threshold())
        },
        MoreSection("ИИ и модели", "Облако, ключи, локальные модели", Ic.CHIP) { b ->
            val c = app
            b.addView(head("Где думать"))
            b.addView(options("Маршрут", listOf("Гибрид", "Локально", "Облако"), ROUTER_MODES.indexOf(JarvisSettings.routerMode(c))) { pick ->
                repeat(ROUTER_MODES.size) { if (JarvisSettings.routerMode(c) != ROUTER_MODES[pick]) JarvisSettings.cycleRouterMode(c) }
                BrainGraph.invalidate()
            })
            b.addView(toggle("Использовать ИИ-модель", "Иначе только правила и команды", JarvisSettings.llmEnabled(c)) { JarvisSettings.setLlmEnabled(c, it); BrainGraph.invalidate() })
            b.addView(toggle("Предпочитать облако", "Есть сеть и ключ: облако, иначе локально", JarvisSettings.preferCloudLlm(c)) { JarvisSettings.setPreferCloudLlm(c, it); BrainGraph.invalidate() })
            b.addView(toggle("Предзагрузка в память", "Модель готова до первой фразы", JarvisSettings.chatPreloadEnabled(c)) { JarvisSettings.setChatPreloadEnabled(c, it) })
            b.addView(head("Облачные ключи"))
            b.addView(keyRow("Groq", "Основная быстрая модель", "groq"))
            b.addView(keyRow("Gemini", "Запасная цепочка", "gemini"))
            b.addView(keyRow("GigaChat", "Бесплатно и без VPN, ключ через Сбер ID", "gigachat"))
            b.addView(keyRow("LimuAI", "limu-ai-1.0 · api.safev.ru", "safev"))
            b.addView(note("GigaChat: developers.sber.ru → войти по Сбер ID → создать проект GigaChat API → «Настройки API» → «Получить ключ». Вставьте Authorization key."))
            b.addView(urlField("Адрес своего сервера", JarvisSettings.cloudBaseUrl(c)) { JarvisSettings.setCloudBaseUrl(c, it) })
            b.addView(keyRow("Свой сервер", "Совместимый с OpenAI", "custom"))
            b.addView(note("Личные данные в облако не отправляются"))
            b.addView(head("Локальные модели"))
            if (com.jarvis.app.NativeGuard.isOff(c, com.jarvis.app.NativeGuard.LLAMA)) {
                b.addView(note("Локальная модель отключена: на этом телефоне она однажды уронила приложение. Без неё работают команды и облако."))
                b.addView(link("Включить локальную модель снова", "Если снова вылетит, она отключится сама") {
                    com.jarvis.app.NativeGuard.reset(c, com.jarvis.app.NativeGuard.LLAMA)
                    BrainGraph.invalidateChatLlm()
                    BrainGraph.invalidate()
                    Toast.makeText(c, "Локальная модель включена", Toast.LENGTH_SHORT).show()
                    onShow()
                })
            }
            models(b)
        },
        MoreSection("Оформление", "Тема, звуки, плавающий орб", Ic.PAINT) { b ->
            val c = app
            b.addView(head("Интерфейс"))
            val styles = listOf(UiStyle.PREMIUM, UiStyle.MODERN, UiStyle.CLASSIC)
            val now = if (UiMode.isPremium(c)) UiStyle.PREMIUM else UiStyle.MODERN
            b.addView(options("Вид", listOf("Премиум", "Современный", "Классический"), styles.indexOf(now)) { picked ->
                if (styles[picked] != now) UiMode.switchTo(c, styles[picked])
            })
            b.addView(note("Премиум: дымчатый фон и ядро из частиц. Классический: инженерная консоль, вернуться можно в его «Профиле»."))
            b.addView(head(if (UiMode.isPremium(c)) "Цвет Джарвиса" else "Тема"))
            b.addView(skins())
            b.addView(head("Звуки и орб"))
            b.addView(toggle("Звуки интерфейса", "Сигнал активации и эффекты", JarvisSettings.hudSfx(c)) { JarvisSettings.setHudSfx(c, it) })
            b.addView(pref("Орб прилипает к краю", "Плавающая кнопка поверх приложений", "companion_orb_snap", true))
        },
        MoreSection("Присутствие", "Подсказки, объявления, тихие часы", Ic.BELL) { b ->
            val c = app
            b.addView(head("Погода"))
            b.addView(note("Город берётся по геолокации. Если она выключена, Джарвис скажет погоду для города ниже."))
            b.addView(textField("Город, например: Казань", value = prefs.getString(com.jarvis.tools.HOME_CITY_PREF, "").orEmpty()).apply {
                layoutParams = lp(h = c.dp(42))
                addTextChangedListener(object : android.text.TextWatcher {
                    override fun beforeTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) = Unit
                    override fun onTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) = Unit
                    override fun afterTextChanged(s: android.text.Editable?) {
                        prefs.edit().putString(com.jarvis.tools.HOME_CITY_PREF, s?.toString()?.trim().orEmpty()).apply()
                    }
                })
            })
            b.addView(head("Подсказки"))
            b.addView(pref("Проактивность", "Сам предлагает помощь", "companion_proactive", true))
            b.addView(pref("Фоновые уведомления", "Подсказки в шторке", "companion_bg_notify", true))
            b.addView(pref("Тихие часы", "С 23:00 до 07:00", "companion_quiet", false))
            b.addView(head("Объявления вслух"))
            b.addView(toggle("Звонки", "Кто звонит", JarvisSettings.announceCalls(c)) { JarvisSettings.setAnnounce(c, "calls", it) })
            b.addView(toggle("Сообщения", "Кроме групп и ночи", JarvisSettings.announceMessages(c)) { JarvisSettings.setAnnounce(c, "messages", it) })
            b.addView(toggle("Встречи и сводка дня", "За 15 минут и после будильника", JarvisSettings.announceHints(c)) { JarvisSettings.setAnnounce(c, "hints", it) })
            b.addView(head("Доступы"))
            b.addView(link("Цифровой помощник", "Выбрать Jarvis") { PermissionsHelper.openAssistantPickerSettings(c) })
            b.addView(link("Чтение уведомлений", "Системная настройка") { PermissionsHelper.openNotificationListenerSettings(c) })
            b.addView(link("Статистика приложений", "Системная настройка") { PermissionsHelper.openUsageAccessSettings(c) })
        },
        MoreSection("Память и безопасность", "Факты, подтверждения, данные", Ic.SHIELD) { b ->
            val c = app
            b.addView(head("Безопасность"))
            b.addView(pref("Подтверждать важные действия", "Звонки, сообщения, удаление", "confirm_sensitive", true))
            b.addView(note("Шифрование данных включено"))
            b.addView(head("Память"))
            b.addView(toggle("Запоминать факты", "Долгосрочная память на телефоне", JarvisSettings.memoryEnabled(c)) { JarvisSettings.setMemoryEnabled(c, it) })
            b.addView(link("Сохранённые факты", "${runCatching { BrainGraph.memory(c).count() }.getOrDefault(0)}, открыть список") { c.show(JarvisActivity.MEMORY) })
            b.addView(link("Очистить память", "Все факты будут удалены") {
                c.showConfirm("Все сохранённые факты будут удалены без возможности восстановления.", "Очистить память?") {
                    runCatching { BrainGraph.memory(c).clear() }
                }
            })
        },
        MoreSection("Мои команды", "Своя фраза — цепочка действий или задание агенту", Ic.BOLT) { b ->
            val c = app
            val store = com.jarvis.app.PrefsCustomRoutines(c)
            val eventNames = com.jarvis.app.PrefsEventRoutines(c).rules().map { com.jarvis.core.routines.CommandBuilder.key(it.name) }.toSet()
            b.addView(note("Скажите свою фразу, и Джарвис выполнит её: несколько команд подряд или задание агенту («сделай сам»)."))
            val mine = store.names().filter { com.jarvis.core.routines.CommandBuilder.key(it) !in eventNames }.sorted()
            if (mine.isEmpty()) b.addView(note("Своих команд пока нет. Пример: «поехали» → включи блютуз, включи музыку, громкость на 50."))
            mine.forEach { name ->
                val steps = store.steps(name).orEmpty()
                val agent = com.jarvis.core.routines.CommandBuilder.modeOf(steps) == com.jarvis.core.routines.CommandBuilder.Mode.AGENT
                val sub = if (agent) "Агент: " + com.jarvis.core.routines.CommandBuilder.bodyOf(steps) else steps.joinToString(" → ")
                b.addView(link("«$name»", sub) { commandEditor(name) })
            }
            b.addView(link("Создать команду", "Фраза и что делать") { commandEditor(null) })
        },
        MoreSection("Приложения", "Синонимы для открытия голосом", Ic.GRID) { b ->
            val c = app
            val aliases = com.jarvis.tools.AppAliases(c)
            val launcher = com.jarvis.tools.LauncherTool(c)
            b.addView(note("Скажите синоним вместо названия: «открой телегу», «зайди в работу». Джарвис и так понимает русское написание («ватсап», «ютуб»), синонимы нужны для своих слов."))
            val labels = launcher.launcherApps().toMap()
            val list = aliases.all()
            if (list.isEmpty()) b.addView(note("Синонимов пока нет."))
            list.forEach { (alias, pkg) ->
                b.addView(link(alias, "→ ${labels[pkg] ?: pkg}. Нажмите, чтобы удалить") {
                    c.showConfirm("Удалить синоним «$alias»?", "Синоним") {
                        aliases.remove(alias)
                        onShow()
                    }
                })
            }
            b.addView(link("Добавить синоним", "Выберите приложение и слово для него") {
                com.jarvis.app.InstalledAppPicker.show(c, "Какое приложение?") { pkg, label ->
                        val input = textField("Например: телега").apply { setSingleLine(); minHeight = c.dp(52); inputType = InputType.TYPE_CLASS_TEXT }
                        com.jarvis.app.FreeCommandDialog.Builder(c)
                            .setTitle("Синоним для «$label»")
                            .setIcon(Ic.CHAT)
                            .setView(input)
                            .setPositiveButton("Сохранить") { _, _ ->
                                aliases.add(input.text.toString(), pkg)
                                onShow()
                            }
                            .setNegativeButton("Отмена", null)
                            .show()
                }
            })
        },
        MoreSection("Помощь и диагностика", "Гид, консоль, разработка", Ic.HELP) { b ->
            val c = app
            b.addView(head("О приложении"))
            b.addView(link("Версия и обновления", "Проверить новую версию Free") { com.jarvis.app.updates.UpdateUi.about(c) })
            b.addView(head("Помощь"))
            b.addView(link("Как пользоваться", "Короткий гид") { c.startActivity(Intent(c, UsageGuideActivity::class.java)) })
            b.addView(link("Отправить отчёт об ошибке", "Если что-то вылетает или не работает") {
                c.startActivity(com.jarvis.app.CrashReports.shareIntent(c))
            })
            b.addView(link("Текущая ситуация", "Что он сейчас видит") { c.show(JarvisActivity.SCAN) })
            b.addView(head("Для разработчика"))
            b.addView(link("Консоль", "Проверка команд") { c.startActivity(Intent(c, TestConsoleActivity::class.java)) })
        },
    )
}
