package com.jarvis.app

import android.content.DialogInterface
import android.content.Intent
import android.content.pm.ShortcutInfo
import android.content.pm.ShortcutManager
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.Icon
import android.net.Uri
import android.os.Bundle
import android.os.SystemClock
import android.text.InputType
import android.text.method.DigitsKeyListener
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.*
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.FileProvider
import androidx.core.widget.doAfterTextChanged
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import com.jarvis.core.event.AssistantEvent
import com.jarvis.core.event.JarvisEvents
import com.jarvis.core.routines.ReadyApp
import com.jarvis.core.routines.ReadyMode
import com.jarvis.app.ui.Ic
import com.jarvis.app.ui.IconView
import com.jarvis.app.ui.column
import com.jarvis.tools.DurableTimer
import com.jarvis.tools.LauncherTool
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/** Общий экран для обоих интерфейсов, share-target, предпросмотра импорта и ярлыков. */
class FreeCommandsActivity : AppCompatActivity() {
    private lateinit var body: LinearLayout
    private lateinit var content: LinearLayout
    private lateinit var scroll: ScrollView
    private var page = "commands"
    private var snapshot = JSONObject()
    private var sharedText: String? = null
    private var busy = false
    private var editing = false
    private var draft: JSONObject? = null
    private var nameField: EditText? = null
    private val timerTick = object : Runnable { override fun run() { updateWindow(); body.postDelayed(this, 250) } }
    private var windowLabel: TextView? = null
    private var status: TextView? = null
    private data class Palette(
        val bg: Int, val panel: Int, val panelStrong: Int, val border: Int,
        val text: Int, val muted: Int, val accent: Int, val onAccent: Int,
        val good: Int, val warn: Int, val danger: Int, val light: Boolean,
    )
    private val palette: Palette
        get() {
            if (UiMode.isClassic(this)) {
                val p = ThemeApplier.palette(JarvisSettings.theme(this))
                return Palette(p.bg, p.panel, p.panelSoft, p.border, p.text, p.muted,
                    p.primary, p.onPrimary, p.green, p.primary, p.danger, p.lightBars)
            }
            val s = com.jarvis.app.ui.Skins.current(this)
            return Palette(s.bg, s.glass, com.jarvis.app.ui.alpha(s.glass, .24f), s.line,
                s.text, s.muted, s.accent, s.onAccent, s.good, s.warn, s.danger, s.light)
        }
    private val fg get() = palette.text
    private val bg get() = palette.bg

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        page = savedInstanceState?.getString("page") ?: intent.getStringExtra("page") ?: "commands"
        sharedText = savedInstanceState?.getString("shared")
        savedInstanceState?.getString("draft")?.let { draft = JSONObject(it); editing = true }
        val p = palette
        window.statusBarColor = p.bg
        window.navigationBarColor = p.bg
        androidx.core.view.WindowCompat.getInsetsController(window, window.decorView).isAppearanceLightStatusBars = p.light
        androidx.core.view.WindowCompat.getInsetsController(window, window.decorView).isAppearanceLightNavigationBars = p.light
        // Шрифты новых стилей живут в общем переключателе: экран можно открыть и без окна JarvisActivity.
        com.jarvis.app.ui.Fonts.premium = UiMode.isPremium(this)
        val premium = UiMode.isPremium(this)
        body = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(18), dp(16), dp(18), dp(36))
            // В премиуме фон рисует живой дым, как на остальных экранах, поэтому заливка не нужна.
            if (!premium) background = pageBackground(p)
        }
        content = body
        scroll = ScrollView(this).apply {
            clipToPadding = false
            isFillViewport = true
            setPadding(0, 0, 0, dp(16))
            if (!premium) background = pageBackground(p)
            addView(body)
        }
        setContentView(FrameLayout(this).apply {
            // Премиум: плотная подложка и живой дым, как в общей оболочке экранов.
            background = if (premium) GradientDrawable().apply { setColor(p.bg) } else pageBackground(p)
            if (premium) addView(com.jarvis.app.ui.SmokeView(this@FreeCommandsActivity, com.jarvis.app.ui.Skins.current(this@FreeCommandsActivity)), FrameLayout.LayoutParams(-1, -1))
            addView(scroll, FrameLayout.LayoutParams(-1, -1))
        })
        lifecycleScope.launch { repeatOnLifecycle(Lifecycle.State.STARTED) { JarvisEvents.events.collect {
            if (it is AssistantEvent.PersonalCommandsChanged && !editing && sharedText == null) refresh()
            if (it is AssistantEvent.FollowUpWindow) updateWindow()
        } } }
        if (savedInstanceState == null) receive(intent) else refresh()
    }
    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        editing = false; draft = null; nameField = null; sharedText = null
        receive(intent)
    }
    override fun onSaveInstanceState(outState: Bundle) {
        captureName(); outState.putString("page", page); outState.putString("shared", sharedText); draft?.let { outState.putString("draft", it.toString()) }; super.onSaveInstanceState(outState)
    }
    override fun onResume() { super.onResume(); body.post(timerTick); if (!editing) refresh() }
    override fun onPause() { body.removeCallbacks(timerTick); super.onPause() }
    private fun dp(n: Int) = (n * resources.displayMetrics.density).toInt()
    private fun pageBackground(p: Palette) = if (p.light) {
        GradientDrawable(GradientDrawable.Orientation.TOP_BOTTOM, intArrayOf(p.bg, blend(p.bg, p.accent, .055f)))
    } else {
        GradientDrawable(GradientDrawable.Orientation.TOP_BOTTOM, intArrayOf(blend(p.bg, p.accent, .055f), p.bg, blend(p.bg, p.accent, .035f)))
    }
    private fun blend(from: Int, to: Int, amount: Float): Int {
        val a = amount.coerceIn(0f, 1f)
        return Color.rgb(
            (Color.red(from) * (1f - a) + Color.red(to) * a).toInt(),
            (Color.green(from) * (1f - a) + Color.green(to) * a).toInt(),
            (Color.blue(from) * (1f - a) + Color.blue(to) * a).toInt(),
        )
    }
    private fun rounded(fill: Int, stroke: Int = palette.border, radius: Int = 18): GradientDrawable =
        GradientDrawable().apply {
            setColor(fill)
            cornerRadius = dp(radius).toFloat()
            setStroke(dp(1).coerceAtLeast(1), stroke)
        }
    /** Шрифты: в новых стилях те же, что на остальных экранах; классика остаётся системной. */
    private fun face(bold: Boolean): Typeface = when {
        look != Look.CLASSIC -> com.jarvis.app.ui.Fonts.body(this, if (bold) 600 else 500)
        bold -> Typeface.create("sans-serif-medium", Typeface.NORMAL)
        else -> Typeface.DEFAULT
    }
    /** Крупный заголовок экрана: display-начертание новых стилей. */
    private fun displayFace(): Typeface =
        if (look == Look.CLASSIC) Typeface.create("sans-serif-medium", Typeface.NORMAL) else com.jarvis.app.ui.Fonts.display(this, 700)
    /** Цифры и служебные подписи: моноширинное начертание новых стилей. */
    private fun monoFace(): Typeface =
        if (look == Look.CLASSIC) Typeface.MONOSPACE else com.jarvis.app.ui.Fonts.mono(this)
    private fun label(text: String, size: Float = 15f, color: Int = fg, bold: Boolean = false): TextView = TextView(this).apply {
        this.text = text
        textSize = size
        setTextColor(color)
        typeface = face(bold)
        setPadding(0, dp(4), 0, dp(4))
        includeFontPadding = false
        setLineSpacing(0f, 1.16f)
    }
    private fun add(text: String, size: Float = 15f) { content.addView(label(text, size)) }
    private fun hint(text: String) { content.addView(label(text, 13f, palette.muted).apply { setPadding(dp(4), dp(2), dp(4), dp(2)) }) }
    private fun screenHero(title: String, subtitle: String) {
        val hero = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = rounded(palette.panel, palette.border, if (look == Look.PREMIUM) 24 else 18)
            setPadding(dp(16), dp(14), dp(16), dp(12))
        }
        when (look) {
            Look.PREMIUM -> {
                hero.addView(label("JARVIS · WORKSPACE", 10f, palette.muted, true).apply { letterSpacing = .16f })
                hero.addView(label(title, 25f, fg, true).apply { typeface = com.jarvis.app.ui.Fonts.display(this@FreeCommandsActivity, 700) })
            }
            Look.MODERN -> hero.addView(label(title, 24f, fg, true))
            Look.CLASSIC -> hero.addView(label(title, 21f, fg, true))
        }
        hero.addView(label(subtitle, 13f, palette.muted))
        content.addView(hero, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
    }
    private fun card(title: String, subtitle: String? = null, tone: Int = palette.panel): LinearLayout = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        background = rounded(tone)
        setPadding(dp(14), dp(12), dp(14), dp(12))
        addView(label(title, 16f, fg, true))
        subtitle?.takeIf { it.isNotBlank() }?.let { addView(label(it, 12.5f, palette.muted)) }
    }
    private fun putCard(card: View, gap: Int = 10) {
        content.addView(card, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply {
            topMargin = dp(gap)
        })
    }
    private fun button(text: String, primary: Boolean = false, action: () -> Unit) {
        content.addView(Button(this).apply {
            this.text = text
            isAllCaps = false
            textSize = 14f
            minHeight = dp(48)
            setPadding(dp(14), dp(7), dp(14), dp(7))
            setTextColor(if (primary) palette.onAccent else fg)
            background = rounded(if (primary) palette.accent else palette.panelStrong, if (primary) palette.accent else palette.border, 14)
            elevation = if (primary) dp(2).toFloat() else 0f
            contentDescription = text
            setOnClickListener { if (!busy) { HudFeedback.key(it); action() } }
        }, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply {
            topMargin = dp(6)
        })
    }
    private fun inlineButton(parent: LinearLayout, text: String, action: () -> Unit) = inlineButton(parent, text, action, false)
    private fun inlineButton(parent: LinearLayout, text: String, action: () -> Unit, primary: Boolean) {
        val b = Button(this).apply {
            this.text = text
            isAllCaps = false
            textSize = 13f
            minHeight = dp(48)
            setPadding(dp(10), dp(4), dp(10), dp(4))
            setTextColor(if (primary) palette.onAccent else fg)
            background = rounded(if (primary) palette.accent else palette.panelStrong, if (primary) palette.accent else palette.border, 13)
            setOnClickListener { if (!busy) { HudFeedback.key(it); action() } }
        }
        val horizontal = parent.orientation == LinearLayout.HORIZONTAL
        parent.addView(b, LinearLayout.LayoutParams(
            if (horizontal) 0 else ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT,
            if (horizontal) 1f else 0f,
        ).apply { if (!horizontal) topMargin = dp(6) })
    }
    private fun actionRow(parent: LinearLayout, first: Pair<String, () -> Unit>, second: Pair<String, () -> Unit>, primaryFirst: Boolean = true) {
        parent.addView(LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            val gap = View(this@FreeCommandsActivity)
            addView(View(this@FreeCommandsActivity), LinearLayout.LayoutParams(dp(2), 1))
            inlineButton(this, first.first, first.second, primaryFirst)
            addView(gap, LinearLayout.LayoutParams(dp(8), 1))
            inlineButton(this, second.first, second.second, !primaryFirst)
        }, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { topMargin = dp(8) })
    }
    private fun navigate(destination: String) {
        page = destination
        sharedText = null
        render()
        scroll.post { scroll.smoothScrollTo(0, 0) }
    }

    /** Верхняя строка экрана: подпись и возврат — как у вложенных экранов общего каркаса. */
    private fun topBar() {
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val meta = label("JARVIS · " + SimpleDateFormat("HH:mm", Locale.getDefault()).format(Date()), 10f, palette.muted, true).apply {
            letterSpacing = .16f
            if (look != Look.CLASSIC) typeface = monoFace()
        }
        row.addView(meta, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        row.addView(FrameLayout(this).apply {
            background = rounded(palette.panel, palette.border, if (look == Look.PREMIUM) 20 else 18)
            addView(IconView(this@FreeCommandsActivity, Ic.BACK, fg, 20), FrameLayout.LayoutParams(-2, -2, Gravity.CENTER))
            contentDescription = "Назад"
            isClickable = true
            setOnClickListener { HudFeedback.key(it); onBackPressedDispatcher.onBackPressed() }
        }, LinearLayout.LayoutParams(dp(40), dp(40)))
        content.addView(row, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply {
            topMargin = dp(2)
            bottomMargin = dp(10)
        })
    }
    private fun navigateBar() {
        val tabs = listOf("commands" to "Сценарии", "later" to "Отложено", "memo" to "Продолжить")
        val selected = tabs.firstOrNull { it.first == page }?.first ?: "commands"
        val rail = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            dividerDrawable = GradientDrawable().apply { setSize(dp(6), 0); setColor(Color.TRANSPARENT) }
            showDividers = LinearLayout.SHOW_DIVIDER_MIDDLE
            setPadding(dp(10), dp(9), dp(10), dp(9))
            background = rounded(palette.panel, palette.border, 16)
        }
        tabs.forEach { (key, title) ->
            val chip = TextView(this).apply {
                text = title
                textSize = 12f
                minHeight = dp(48)
                isSelected = key == selected
                gravity = Gravity.CENTER
                // «Продолжить» не влезает в четверть строки при крупном шрифте: подписи держим в одну строку.
                maxLines = 1
                ellipsize = android.text.TextUtils.TruncateAt.END
                androidx.core.widget.TextViewCompat.setAutoSizeTextTypeUniformWithConfiguration(
                    this, 9, 12, 1, android.util.TypedValue.COMPLEX_UNIT_SP,
                )
                typeface = face(true)
                setTextColor(if (key == selected) palette.onAccent else palette.muted)
                setPadding(dp(8), dp(9), dp(8), dp(9))
                background = if (key == selected) rounded(palette.accent, palette.accent, 12) else null
                contentDescription = title
                setOnClickListener { if (!busy && key != page) navigate(key) }
            }
            rail.addView(chip, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        }
        body.addView(rail, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply {
            bottomMargin = dp(8)
        })
    }
    private fun ruleMenu(id: String, kind: String, scope: String, value: JSONObject, condition: Boolean) {
        val options = buildList {
            if (kind == "alias") add(FreeCommandDialog.Item("Исправить приложение", "Выберите, что открывать по этому названию", Ic.GRID) to {
                pickApp { app -> execute(JSONObject().put("op", "alias_replace").put("id", id).put("app", app)) }
            })
            if (kind == "alias") add(FreeCommandDialog.Item("Подтвердить другую форму названия", "Ещё один вариант вашей фразы", Ic.CHAT) to {
                askText("Добавьте короткую форму названия", "") { form -> learningTask(JSONObject().put("op", "alias_form").put("id", id).put("form", form)) }
            })
            if (kind == "duration") add(FreeCommandDialog.Item("Исправить длительность", "Минуты, секунды или часы", Ic.CLOCK) to {
                askDuration("Длительность таймера", value.optInt("seconds")) { seconds ->
                    learningTask(JSONObject().put("op", "duration_preference").put("command_id", scope).put("id", id).put("seconds", seconds))
                }
            })
            add(FreeCommandDialog.Item(if (condition) "Изменить условие Bluetooth" else "Только с Bluetooth-устройством", "Когда применять этот навык", Ic.PHONE) to {
                pickBluetooth { device -> learningTask(JSONObject().put("op", "rule_condition").put("id", id).put("condition", device)) }
            })
            if (condition) add(FreeCommandDialog.Item("Убрать условие Bluetooth", "Применять с любым устройством", Ic.PHONE) to {
                learningTask(JSONObject().put("op", "rule_condition").put("id", id).put("condition", JSONObject.NULL))
            })
            add(FreeCommandDialog.Item(if (snapshot.optJSONObject("learning")?.optJSONArray("rules")?.let { rows ->
                (0 until rows.length()).firstOrNull { rows.optJSONObject(it)?.optString("id") == id }
                    ?.let { rows.optJSONObject(it)?.optBoolean("active") }
            } == false) "Возобновить навык" else "Приостановить навык", icon = Ic.BRAIN) to {
                val active = snapshot.optJSONObject("learning")?.optJSONArray("rules")?.let { rows ->
                    (0 until rows.length()).firstOrNull { rows.optJSONObject(it)?.optString("id") == id }
                        ?.let { rows.optJSONObject(it)?.optBoolean("active") }
                } ?: true
                learningTask(JSONObject().put("op", "rule_pause").put("id", id).put("active", !active))
            })
            add(FreeCommandDialog.Item("Отменить последнее изменение", icon = Ic.CLOCK) to { learningTask(JSONObject().put("op", "rule_undo").put("id", id)) })
            add(FreeCommandDialog.Item("Забыть навык", "Удалить это правило", Ic.BRAIN, destructive = true) to {
                FreeCommandDialog.Builder(this@FreeCommandsActivity)
                    .setTitle("Забыть этот навык?")
                    .setMessage("Удалятся только это правило и связанные с ним наблюдения. Остальные навыки сохранятся.")
                    .setNegativeButton("Оставить", null)
                    .setPositiveButton("Забыть") { _, _ -> learningTask(JSONObject().put("op", "rule_forget").put("id", id)) }
                    .show()
            })
        }
        FreeCommandDialog.Builder(this)
            .setTitle("Настроить навык")
            .setIcon(Ic.BRAIN)
            .setSubtitle("Личные названия, привычки и условия")
            .setItems(options.map { it.first }) { _, which -> options[which].second() }
            .setNegativeButton("Закрыть", null)
            .show()
    }
    private fun input(text: String, hint: String, numeric: Boolean = false): EditText = EditText(this).apply {
        setText(text); this.hint = hint; setTextColor(fg); setHintTextColor(palette.muted)
        textSize = 16f
        typeface = face(false)
        minHeight = dp(52)
        setPadding(dp(14), dp(12), dp(14), dp(12))
        background = rounded(blend(palette.bg, palette.text, .055f), palette.border, if (look == Look.PREMIUM) 18 else 12)
        backgroundTintList = null
        inputType = if (numeric) InputType.TYPE_CLASS_NUMBER else InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE
    }
    private fun task(block: suspend () -> Unit) {
        if (busy) return
        busy = true
        lifecycleScope.launch { try { block() } catch (e: Exception) { toast(e.message ?: "Не удалось выполнить действие") } finally { busy = false } }
    }
    private fun toast(s: String) { Toast.makeText(this, s, Toast.LENGTH_LONG).show() }
    private suspend fun api(v: JSONObject): JSONObject = withContext(Dispatchers.IO) { FreeCommands.api(this@FreeCommandsActivity, v) }.also {
        if (it.has("error")) throw IllegalArgumentException(it.getString("error"))
    }
    private fun refresh() {
        lifecycleScope.launch {
            val result = withContext(Dispatchers.IO) { FreeCommands.state(this@FreeCommandsActivity) }
            if (result.has("error")) toast(result.getString("error"))
            snapshot = result
            if (!editing) render() else if (draft != null) renderEditor()
        }
    }
    private fun hasRecordedTaps(command: JSONObject): Boolean {
        val steps = command.optJSONArray("steps") ?: return false
        return (0 until steps.length()).any { steps.optJSONObject(it)?.optString("kind") == "tap" }
    }

    private fun receive(source: Intent) {
        when {
            source.action == Intent.ACTION_RUN && source.data?.scheme == "jarvis-command" -> {
                val id = source.data?.lastPathSegment.orEmpty()
                task {
                    val state = api(JSONObject().put("op", "state"))
                    val commands = state.optJSONArray("commands") ?: JSONArray()
                    val command = (0 until commands.length()).asSequence().mapNotNull(commands::optJSONObject)
                        .firstOrNull { it.optString("id") == id }
                    val start = JSONObject().put("op", "start").put("id", id)
                    if (command?.let(::hasRecordedTaps) == true) {
                        FreeCommandDialog.Builder(this@FreeCommandsActivity)
                            .setTitle(command.optString("name"))
                            .setMessage("Запустить записанную последовательность нажатий?")
                            .setPositiveButton("Запустить") { _, _ -> execute(start) }
                            .setNegativeButton("Отмена", null).show()
                    } else performOperation(start.put("shortcut", true))
                }
            }
            source.action == Intent.ACTION_SEND && source.type?.startsWith("text/") == true -> {
                sharedText = source.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()?.take(16000)
                if (sharedText.isNullOrBlank()) toast("Не получен текст")
                render()
            }
            source.action in setOf(Intent.ACTION_VIEW, Intent.ACTION_SEND) -> {
                val uri = source.data ?: source.getParcelableExtra<Uri>(Intent.EXTRA_STREAM)
                if (uri?.scheme != "content") { toast("Откройте файл команды через системный выбор файлов"); refresh(); return }
                task {
                    val raw = withContext(Dispatchers.IO) { contentResolver.openInputStream(uri)?.use { input ->
                        val bytes = java.io.ByteArrayOutputStream()
                        val buffer = ByteArray(4096)
                        while (true) {
                            val n = input.read(buffer)
                            if (n < 0) break
                            require(bytes.size() + n <= 65_536) { "Файл слишком большой" }
                            bytes.write(buffer, 0, n)
                        }
                        bytes.toString("UTF-8")
                    } ?: error("Файл недоступен") }
                    api(JSONObject().put("op", "import").put("file", JSONObject(raw)))
                    page = "draft"; loadDraft()
                }
            }
            else -> { page = source.getStringExtra("page") ?: page; refresh() }
        }
    }
    private fun render() {
        body.removeAllViews()
        content = body
        nameField = null
        val title = when {
            sharedText != null -> "Поделиться с Jarvis"
            page == "learning" -> "Чему я научился"
            page == "memo" -> "Продолжить"
            page == "later" -> "Отложенное"
            else -> "Мои сценарии"
        }
        val subtitle = when (page) {
            "learning" -> "Личные навыки · правила хранятся на телефоне"
            "later" -> "Ссылки и тексты, сохранённые на потом"
            "memo" -> "Продолжите дело с того места, где остановились"
            else -> "Сценарии, таймеры и быстрые действия Jarvis"
        }
        topBar()
        if (page != "learning") screenHero(title, subtitle)
        windowLabel = label("").apply {
            setTextColor(palette.accent)
            background = rounded(palette.panelStrong, palette.border, 14)
            setPadding(dp(11), dp(8), dp(11), dp(8))
            visibility = View.GONE
        }
        body.addView(windowLabel, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { topMargin = dp(8) })
        updateWindow()
        sharedText?.let { renderShared(it); return }
        if (page == "draft") {
            task { loadDraft() }; return
        }
        navigateBar()
        if (page == "memo") { renderMemo(); return }
        if (page == "later") { renderLater(); return }
        if (page == "learning") { renderLearning(); return }
        val commands = snapshot.optJSONArray("commands") ?: JSONArray()
        val activeCommands = (0 until commands.length()).count { commands.getJSONObject(it).optBoolean("active") }
        val d = snapshot.optJSONObject("draft")
        if (d != null) {
            val draftCard = card("Черновик · ${d.optString("name")}", "До проверки сценарий не запускается.")
            inlineButton(draftCard, "Проверить и изменить", { task { loadDraft() } }, true)
            inlineButton(draftCard, "Удалить черновик", { task { api(JSONObject().put("op", "draft_cancel")); refresh() } })
            putCard(draftCard)
        }
        hint("До трёх шагов · открытие приложения — только последним")
        if (android.os.Build.VERSION.SDK_INT >= 31 && !getSystemService(android.app.AlarmManager::class.java).canScheduleExactAlarms()) {
            val alarm = card("Разрешить сигналы таймера", "Android требует отдельный доступ к точным будильникам.")
            inlineButton(alarm, "Открыть настройки") {
                runCatching { startActivity(Intent(android.provider.Settings.ACTION_REQUEST_SCHEDULE_EXACT_ALARM, Uri.parse("package:$packageName"))) }
                    .onFailure { toast("Откройте настройки Android → Приложения → Специальный доступ → Будильники и напоминания → Jarvis") }
            }
            putCard(alarm)
        }
        if (DurableTimer.remaining(this) > 0) {
            val running = card("Таймер запущен", "Узнайте остаток времени, продлите или отмените таймер.")
            actionRow(running,
                "Сколько осталось?" to { execute(JSONObject().put("op", "voice").put("text", "сколько осталось")) },
                "Добавить 5 мин" to { execute(JSONObject().put("op", "voice").put("text", "добавь пять минут")) })
            inlineButton(running, "Отменить таймер") { execute(JSONObject().put("op", "voice").put("text", "отмени таймер")) }
            putCard(running)
        }
        sectionTitle(Ic.BOLT, "Новый сценарий", "Соберите действия и проверьте их перед сохранением.")
        val create = card("Создать сценарий", "Скажите название и шаги — или соберите вручную.")
        actionRow(create,
            "Вручную" to { askText("Название сценария", "") { name ->
                if (name.isBlank()) toast("Введите название")
                else task { api(JSONObject().put("op", "draft_new").put("name", name)); loadDraft() }
            } },
            "Голосом" to {
                if (!VoiceController.isRunning) { VoiceController.start(this); toast("Включаю Jarvis. Скажите: «Джарвис, запиши команду Репетиция»") }
                else { VoiceController.manualWake(); toast("Скажите: «Запиши команду Репетиция»") }
            })
        putCard(create)
        sectionTitle(Ic.GRID, "Мои сценарии · $activeCommands")
        for (i in 0 until commands.length()) {
            val command = commands.getJSONObject(i)
            if (!command.optBoolean("active")) continue
            val id = command.getString("id")
            val commandCard = card(command.getString("name"), "Скажите: «Джарвис, ${command.getString("name") }»")
            val steps = command.getJSONArray("steps")
            for (j in 0 until steps.length()) {
                commandCard.addView(stepItem(j + 1, FreeCommands.stepTitle(this, steps.getJSONObject(j))),
                    LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { topMargin = dp(7) })
            }
            actionRow(commandCard,
                "Запустить" to { execute(JSONObject().put("op", "start").put("id", id)) },
                "Настроить" to { commandActions(command) })
            putCard(commandCard)
        }
        if (activeCommands == 0) {
            val empty = card("Пока нет личных сценариев", "Создайте сценарий вручную или голосом.")
            putCard(empty)
        }
        val runs = snapshot.optJSONArray("runs") ?: JSONArray()
        if (runs.length() > 0) {
            sectionTitle(Ic.CHART, "Последний запуск")
            renderRun(runs.getJSONObject(runs.length() - 1))
        }
        sectionTitle(Ic.CLOCK, "Быстрая память", "Вернитесь к сохранённому тексту или незавершённому делу.")
        val memory = card("Что сохранить?", "Отложенные ссылки и пауза в незавершённом деле.")
        actionRow(memory,
            "Отложенное" to { navigate("later") },
            "Продолжить" to { navigate("memo") },
            primaryFirst = false)
        putCard(memory)
        status = label("", color = palette.muted)
        body.addView(status)
    }
    private fun commandActions(command: JSONObject) {
        val id = command.optString("id")
        val name = command.optString("name")
        val steps = command.optJSONArray("steps") ?: JSONArray()
        val options = buildList<Pair<FreeCommandDialog.Item, () -> Unit>> {
            add(FreeCommandDialog.Item("Предпочтительная длительность", "Время таймера для этого сценария", Ic.CLOCK) to {
                val timers = (0 until steps.length()).map { steps.getJSONObject(it) }.filter { it.optString("kind") == "timer" }
                if (timers.size != 1) {
                    toast("Эта настройка доступна для сценария с одним таймером")
                } else {
                    var seconds = timers.single().optInt("seconds")
                    snapshot.optJSONObject("learning")?.optJSONArray("rules")?.let { rules ->
                        for (i in 0 until rules.length()) {
                            val rule = rules.getJSONObject(i)
                            if (rule.optString("kind") == "duration" && rule.optString("scope") == id && rule.optBoolean("active") && rule.optJSONObject("condition") == null) {
                                seconds = rule.getJSONObject("value").getInt("seconds")
                            }
                        }
                    }
                    askDuration("Предпочтительная длительность", seconds) { value ->
                        learningTask(JSONObject().put("op", "duration_preference").put("command_id", id).put("seconds", value))
                    }
                }
            })
            add(FreeCommandDialog.Item("Требовать Bluetooth", "Запуск с выбранным устройством", Ic.PHONE) to {
                pickBluetooth { device -> learningTask(JSONObject().put("op", "rule_condition").put("command_id", id).put("condition", device)) }
            })
            if (!id.startsWith("builtin.")) {
                add(FreeCommandDialog.Item("Переименовать", "Изменить фразу запуска", Ic.CHAT) to { askText("Новое название", name) { renamed -> task {
                    val result = withContext(Dispatchers.IO) {
                        FreeCommands.api(this@FreeCommandsActivity, JSONObject().put("op", "rename").put("id", id).put("name", renamed))
                    }
                    if (result.has("error")) {
                        FreeCommandDialog.Builder(this@FreeCommandsActivity).setTitle("Не удалось переименовать").setMessage(result.getString("error"))
                            .setPositiveButton("Другое имя") { _, _ -> askRename(command) }
                            .setNeutralButton("Изменить шаги") { _, _ -> task { api(JSONObject().put("op", "edit").put("id", id)); loadDraft() } }
                            .setNegativeButton("Отмена", null).show()
                    } else { updateShortcut(id, renamed); refresh() }
                } } })
                add(FreeCommandDialog.Item("Изменить шаги", "Порядок и параметры действий", Ic.GRID) to { task { api(JSONObject().put("op", "edit").put("id", id)); loadDraft() } })
                add(FreeCommandDialog.Item("Закрепить на главном экране", "Добавить ярлык сценария", Ic.HOME) to { pin(command) })
                if (!hasRecordedTaps(command)) add(FreeCommandDialog.Item("Поделиться сценарием", "Отправить файл сценария", Ic.SEND) to { task { export(command) } })
            } else {
                add(FreeCommandDialog.Item("Выбрать приложение", "Что открыть в этом сценарии", Ic.GRID) to { pickApp { app -> task {
                    val mode = if (id == "builtin.study") ReadyMode.STUDY else ReadyMode.TRAVEL
                    val saved = withContext(Dispatchers.IO) {
                        PrefsReadyRoutines(this@FreeCommandsActivity).setApp(mode, ReadyApp(app.getString("package"), app.getString("label")))
                    }
                    if (saved) refresh() else toast("Не удалось сохранить приложение")
                } } })
            }
            add(FreeCommandDialog.Item("Удалить сценарий", "Потребуется подтверждение", Ic.GRID, destructive = true) to {
                FreeCommandDialog.Builder(this@FreeCommandsActivity)
                    .setTitle("Удалить сценарий?")
                    .setMessage("«$name» больше нельзя будет запустить голосом.")
                    .setNegativeButton("Оставить", null)
                    .setPositiveButton("Удалить") { _, _ -> task { api(JSONObject().put("op", "delete").put("id", id)); refresh() } }
                    .show()
            })
        }
        FreeCommandDialog.Builder(this)
            .setTitle("Настроить «$name»")
            .setSubtitle("Параметры сценария")
            .setIcon(Ic.BOLT)
            .setItems(options.map { it.first }) { _, which -> options[which].second() }
            .setNegativeButton("Закрыть", null)
            .show()
    }
    private fun askRename(c: JSONObject) { askText("Новое имя", c.optString("name")) { name -> task { api(JSONObject().put("op", "rename").put("id", c.getString("id")).put("name", name)); updateShortcut(c.getString("id"), name); refresh() } } }
    private suspend fun loadDraft() {
        snapshot = api(JSONObject().put("op", "state"))
        draft = snapshot.optJSONObject("draft")?.let { JSONObject(it.toString()) }
        if (draft == null) { editing = false; page = "commands"; render(); return }
        val steps = draft!!.getJSONArray("steps")
        withContext(Dispatchers.IO) {
            for (i in 0 until steps.length()) {
                val s = steps.getJSONObject(i)
                if (s.optString("kind") == "open" && s.optJSONObject("app") == null && s.optString("query").isNotBlank()) {
                    LauncherTool(this@FreeCommandsActivity).resolvePackage(s.getString("query"))?.let { s.put("app", FreeCommands.appJson(it, FreeCommands.appLabel(this@FreeCommandsActivity, it))) }
                }
            }
        }
        editing = true; page = "draft"; renderEditor()
    }
    private fun captureName() { nameField?.text?.toString()?.let { draft?.put("name", it) } }
    private fun renderEditor() {
        val d = draft ?: return
        body.removeAllViews()
        content = body
        screenHero("Черновик команды", "Соберите шаги, проверьте результат и сохраните безопасный сценарий.")
        add("Диктовка и редактирование ничего не запускают. «Проверить» выполнит каждый шаг и сохранит команду только при полном успехе.")
        if (!(0 until d.getJSONArray("steps").length()).any { d.getJSONArray("steps").getJSONObject(it).optString("kind") == "tap" }) {
            hint("До трёх шагов. Открытие приложения или карт должно быть последним.")
        }
        sectionTitle(Ic.BOLT, "Название")
        nameField = input(d.optString("name"), "Имя команды"); body.addView(nameField)
        val steps = d.getJSONArray("steps")
        sectionTitle(Ic.GRID, "Шаги · ${steps.length()} из 3")
        for (i in 0 until steps.length()) {
            val s = steps.getJSONObject(i)
            val stepCard = card("Шаг ${i + 1}", FreeCommands.stepTitle(this, s))
            if (s.getString("kind") == "timer") inlineButton(stepCard, "Изменить длительность", { captureName(); askDuration("Длительность таймера", s.optInt("seconds")) { seconds ->
                s.put("seconds", seconds); renderEditor()
            } }) else if (s.optString("kind") != "tap") {
                inlineButton(stepCard, "Выбрать своё приложение", { captureName(); pickApp { s.put("app", it); s.put("binding", ""); renderEditor() } })
                if (s.getString("kind") == "maps") inlineButton(stepCard, "Задать свой адрес", { captureName(); askText("Разовый адрес этой команды", s.optString("address")) { s.put("address", it); s.put("binding", ""); renderEditor() } })
            }
            inlineButton(stepCard, "Убрать шаг") { captureName(); steps.remove(i); renderEditor() }
            putCard(stepCard)
        }
        if (steps.length() < 3) button("Добавить шаг") {
            captureName()
            FreeCommandDialog.Builder(this).setTitle("Добавить шаг").setIcon(Ic.GRID).setItems(listOf(
                FreeCommandDialog.Item("Таймер", "Минуты, секунды или часы", Ic.CLOCK),
                FreeCommandDialog.Item("Открыть приложение", "Выберите приложение на телефоне", Ic.GRID),
                FreeCommandDialog.Item("Открыть адрес в картах", "Разовый адрес этого сценария", Ic.GLOBE),
            )) { _, which ->
                val step = JSONObject().put("kind", arrayOf("timer", "open", "maps")[which])
                if (which == 0) askDuration("Длительность таймера", 720) { seconds ->
                    step.put("seconds", seconds); steps.put(step); renderEditor()
                } else { steps.put(step); renderEditor() }
            }.setNegativeButton("Отмена", null).show()
        }
        sectionTitle(Ic.SHIELD, "Проверка")
        button("Проверить и сохранить", primary = true) { captureName(); saveAndTest(false) }
        button("Изменить") { nameField?.requestFocus(); toast("Имя и каждый шаг можно изменить выше") }
        button("Отмена") { task { api(JSONObject().put("op", "draft_cancel")); editing = false; draft = null; page = "commands"; refresh() } }
    }
    private fun saveAndTest(replace: Boolean) { task {
        val d = draft ?: return@task
        val state = api(JSONObject().put("op", "draft_save").put("name", d.getString("name")).put("steps", d.getJSONArray("steps")).put("replace", replace))
        if (state.optBoolean("saved_without_test")) {
            editing = false; draft = null; page = "commands"; toast("Команда сохранена. Показ уже проверил её шаги."); refresh(); return@task
        }
        val saved = state.getJSONObject("draft")
        val collision = state.optJSONArray("commands")?.let { commands -> (0 until commands.length()).any { commands.getJSONObject(it).let { it.optString("name").lowercase() == saved.optString("name").lowercase() && it.optString("id") != saved.optString("id") } } } ?: false
        if (collision && !replace) {
            FreeCommandDialog.Builder(this@FreeCommandsActivity).setTitle("Имя уже занято").setMessage("Заменить существующую команду после успешной проверки?")
                .setPositiveButton("Заменить") { _, _ -> saveAndTest(true) }.setNegativeButton("Другое имя", null).show()
            return@task
        }
        editing = false; draft = null; page = "commands"
        val response = withContext(Dispatchers.IO) { FreeCommands.operation(this@FreeCommandsActivity, JSONObject().put("op", "start").put("id", saved.getString("id")).put("testing", true)) }
        toast(response.replyText); refresh()
    } }
    private fun execute(v: JSONObject) = task { performOperation(v) }

    private suspend fun performOperation(v: JSONObject) {
        FreeCommands.closeWindow()
        val r = withContext(Dispatchers.IO) { FreeCommands.operation(this@FreeCommandsActivity, v) }
        toast(r.replyText)
        if (VoiceController.isRunning) VoiceController.speak(r.replyText, onComplete = {
            if (r.routeReason == "personal_complete") VoiceController.listenForFollowUp(10_000, "Назови это…")
        })
        refresh()
    }
    private fun renderRun(run: JSONObject) {
        val runCard = card("Последний результат · ${run.optString("name")}")
        val steps = run.getJSONArray("steps")
        if ((0 until steps.length()).any { steps.getJSONObject(it).let { row -> row.optString("status") == "select" || row.optString("status") == "failed" && row.getJSONObject("step").optString("kind") in setOf("open", "maps") } }) {
            inlineButton(runCard, "Отменить выбор", { execute(JSONObject().put("op", "cancel_run").put("run_id", run.getString("id"))) })
        }
        for (i in 0 until steps.length()) {
            val row = steps.getJSONObject(i); val s = row.getJSONObject("step")
            val state = row.optString("status")
            val (mark, color) = when (state) {
                "success" -> "✓" to palette.good
                "failed" -> "✕" to palette.danger
                "running" -> "◌" to palette.accent
                "skipped" -> "—" to palette.muted
                else -> "○" to palette.muted
            }
            runCard.addView(LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                addView(label(mark, 17f, color, true), LinearLayout.LayoutParams(dp(26), ViewGroup.LayoutParams.WRAP_CONTENT))
                val description = when {
                    row.optString("detail").isNotBlank() -> row.optString("detail")
                    state == "running" -> "Выполняю…"
                    state == "success" -> "Готово"
                    else -> "Ожидает"
                }
                addView(column(2).apply {
                    addView(label(FreeCommands.stepTitle(this@FreeCommandsActivity, s), 13f, fg, true))
                    addView(label(description, 12f, if (state == "failed") palette.danger else palette.muted))
                }, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
            }, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { topMargin = dp(6) })
            if (state == "failed" && s.optString("kind") in setOf("open", "maps")) inlineButton(runCard, "Выбрать приложение и повторить только этот шаг", {
                pickApp { app -> execute(JSONObject().put("op", "retry").put("run_id", run.getString("id")).put("app", app)) }
            }, true)
            if (state == "select") inlineButton(runCard, "Выбрать приложение и продолжить", {
                pickApp { app ->
                execute(JSONObject().put("op", "select").put("run_id", run.getString("id")).put("index", i).put("app", app))
            } }, true)
        }
        if ((0 until steps.length()).all { steps.getJSONObject(it).optString("status") == "success" }) inlineButton(runCard, "Дать сценарию имя", {
            askText("Своё имя команды", "") { name -> execute(JSONObject().put("op", "voice").put("text", "назови это $name")) }
        })
        if (DurableTimer.remaining(this) > 0) {
            actionRow(runCard,
                "Сколько осталось?" to { execute(JSONObject().put("op", "voice").put("text", "сколько осталось")) },
                "Добавить 5 мин" to { execute(JSONObject().put("op", "voice").put("text", "добавь пять минут")) })
            inlineButton(runCard, "Отменить таймер") { execute(JSONObject().put("op", "voice").put("text", "отмени таймер")) }
        }
        putCard(runCard)
    }
    private fun renderShared(text: String) {
        putCard(card("Сохранённый текст", text))
        val actions = card("Что хотите сделать?")
        inlineButton(actions, "Открыть в моих картах", { task {
            val old = PrefsReadyRoutines(this@FreeCommandsActivity).app(ReadyMode.TRAVEL)
            if (old == null) { pickApp { app -> openAddress(text, app) }; return@task }
            openAddress(text, FreeCommands.appJson(old.packageName, old.label))
        } }, true)
        inlineButton(actions, "Прочитать вслух", { if (VoiceController.isRunning) VoiceController.speak(text) else task {
            // Озвучка share не требует запуска постоянно слушающего микрофона.
            val speaker = withContext(Dispatchers.IO) { JarvisSpeaker(applicationContext) }
            speaker.speakResponse(text, onComplete = { speaker.release() })
        } })
        inlineButton(actions, "Сохранить на потом", {
            task { val r = api(JSONObject().put("op", "later_add").put("text", text)); toast(r.optString("reply")); sharedText = null; page = "later"; refresh() }
        }, true)
        putCard(actions)
        button("К сценариям") { sharedText = null; page = "commands"; refresh() }
    }

    private fun showLearningHelp() {
        val message = "ПОКАЖИТЕ ДЕЙСТВИЕ\n\n" +
            "1. Включите службу Jarvis в специальных возможностях Android.\n" +
            "2. Скажите «Запомни» или нажмите «Записать показ».\n" +
            "3. Откройте нужное приложение и нажмите на его кнопки в нужном порядке. Например, откройте VPN и нажмите «Подключиться».\n" +
            "4. Скажите «Заверши показ», проверьте шаги и сохраните сценарий с именем «Включи VPN».\n" +
            "5. Скажите «Включи VPN». Jarvis откроет показанное приложение и повторит нажатия.\n\n" +
            "Если кнопка исчезла, изменилась или на экране несколько одинаковых элементов, выполнение остановится. Запишите новый показ после изменений интерфейса.\n\n" +
            "ЛИЧНЫЕ НАЗВАНИЯ И ПРИВЫЧКИ\n\n" +
            "Скажите «Открой студию», выберите приложение и попросите запомнить название. Для сценария с таймером скажите «Теперь всегда репетиция на пять минут», чтобы запомнить длительность. В режиме «Замечай и предлагай» Jarvis также предложит навык после повторяющихся действий.\n\n" +
            "Запись хранит названия приложений и доступных кнопок только на этом телефоне."
        val bodyText = TextView(this).apply {
            text = message
            textSize = 14f
            typeface = face(false)
            setTextColor(fg)
            setPadding(dp(16), dp(14), dp(16), dp(14))
            setLineSpacing(dp(3).toFloat(), 1.05f)
            background = rounded(palette.panel, palette.border, 18)
        }
        FreeCommandDialog.Builder(this)
            .setTitle("Как работает обучение")
            .setIcon(Ic.HELP)
            .setView(bodyText)
            .setPositiveButton("Готово", null)
            .show()
    }

    private fun openAddress(text: String, app: JSONObject) { lifecycleScope.launch {
        val r = withContext(Dispatchers.IO) {
            val tool = com.jarvis.tools.navigationTool(this@FreeCommandsActivity)
            val registry = com.jarvis.core.common.ToolRegistry().apply { register(tool) }
            com.jarvis.core.runtime.ExecutionOrchestrator(com.jarvis.core.common.DefaultToolExecutor(registry)).executeAction(
                com.jarvis.core.common.model.ToolCall(requestId = "share", toolId = "navigate", arguments = mapOf("destination" to text, "package" to app.getString("package"))), tool.definition)
        }
        toast((r as? com.jarvis.core.runtime.ExecutionOrchestrator.Outcome.Executed)?.toolResult?.message ?: "Не удалось открыть выбранные карты")
    } }
    private fun renderLater() {
        val items = snapshot.optJSONArray("later") ?: JSONArray()
        sectionTitle(Ic.CLOCK, if (items.length() == 0) "Пока пусто" else "Сохранённое · ${items.length()}",
            "Ссылки и тексты, к которым вы собирались вернуться.")
        if (items.length() == 0) {
            val empty = card("Пока ничего не отложено", "Поделитесь ссылкой или фрагментом текста и выберите «Сохранить на потом».")
            inlineButton(empty, "К сценариям", { navigate("commands") }, true)
            putCard(empty)
            return
        }
        for (i in items.length() - 1 downTo 0) {
            val item = items.getJSONObject(i)
            val saved = card(stamp(item.optLong("at")), item.optString("text"))
            actionRow(saved,
                "Прочитать" to { sharedText = item.optString("text"); render() },
                "Удалить" to { task { api(JSONObject().put("op", "later_delete").put("id", item.getString("id"))); refresh() } })
            putCard(saved)
        }
    }
    private fun renderMemo() {
        val memo = snapshot.optJSONObject("memo")
        sectionTitle(Ic.BRAIN, if (memo == null) "Нет незавершённых дел" else "Продолжить дело",
            "Сохраните контекст и вернитесь к нему, когда будете готовы.")
        if (memo == null) {
            val empty = card("Незавершённых дел нет", "Скажите Jarvis: «Запомни, на чём я остановился», и он сохранит текущую заметку.")
            inlineButton(empty, "Записать дело", { askText("На чём остановились?", "") { text ->
                if (text.isNotBlank()) execute(JSONObject().put("op", "voice").put("text", "Запомни, на чём я остановился: $text"))
            } }, true)
            putCard(empty)
        } else {
            val memoCard = card("Продолжить · ${stamp(memo.optLong("at"))}", memo.optString("text"))
            memo.optJSONObject("app")?.let { app -> inlineButton(memoCard, "Открыть ${app.optString("label")}", { task {
                val result = withContext(Dispatchers.IO) { BrainGraph.build(this@FreeCommandsActivity).process(com.jarvis.core.common.model.UserRequest("открой ${app.getString("package")}")) }
                toast(result.replyText)
            } }) }
            inlineButton(memoCard, "Я закончил", { execute(JSONObject().put("op", "voice").put("text", "я закончил")) }, true)
            putCard(memoCard)
        }
        snapshot.optJSONObject("replacement")?.let {
            val replacement = card("Заменить старую запись?", it.optString("text"))
            actionRow(replacement,
                "Заменить" to { task { api(JSONObject().put("op", "memo_replace").put("accept", true)); refresh() } },
                "Оставить старую" to { task { api(JSONObject().put("op", "memo_replace").put("accept", false)); refresh() } })
            putCard(replacement)
        }
    }
    private fun learningTask(v: JSONObject) { task { api(v); FreeCommands.changed(this@FreeCommandsActivity); refresh() } }
    /** Характер оформления экрана: современный, премиальный или классический интерфейс. */
    private enum class Look { MODERN, PREMIUM, CLASSIC }
    private val look: Look get() = when {
        UiMode.isClassic(this) -> Look.CLASSIC
        UiMode.isPremium(this) -> Look.PREMIUM
        else -> Look.MODERN
    }

    /** Заголовок раздела: в классике — спокойный текст, в современном — полоса и значок, в премиуме — моно-подпись. */
    private fun sectionTitle(icon: String, text: String, sub: String? = null) {
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(2), dp(18), dp(2), dp(2))
        }
        when (look) {
            Look.MODERN -> {
                row.addView(View(this).apply { background = rounded(palette.accent, palette.accent, 2) },
                    LinearLayout.LayoutParams(dp(3), dp(15)))
                row.addView(IconView(this, icon, palette.accent, 15),
                    LinearLayout.LayoutParams(dp(15), dp(15)).apply { marginStart = dp(9); marginEnd = dp(7) })
                row.addView(label(text, 15f, fg, true))
            }
            Look.PREMIUM -> {
                row.addView(IconView(this, icon, palette.accent, 14),
                    LinearLayout.LayoutParams(dp(14), dp(14)).apply { marginEnd = dp(8) })
                row.addView(label(text.uppercase(), 11f, palette.muted, true).apply { letterSpacing = .14f })
            }
            Look.CLASSIC -> row.addView(label(text, 16f, palette.muted, true))
        }
        content.addView(row, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        sub?.takeIf { it.isNotBlank() }?.let {
            content.addView(label(it, 12.5f, palette.muted).apply { setPadding(dp(4), dp(2), dp(4), dp(4)) })
        }
    }

    /** Подзаголовок внутри группы: тише, чем заголовок раздела. */
    private fun groupTitle(text: String) {
        content.addView(label(text, 12.5f, palette.muted, true).apply {
            setPadding(dp(4), dp(10), dp(4), dp(2))
        })
    }

    private fun divider(): View = View(this).apply {
        setBackgroundColor(palette.border)
        layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(1))
    }

    /** Плитки со сводкой в шапке экрана. */
    private fun statRow(items: List<Pair<String, String>>): LinearLayout = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        setPadding(0, dp(12), 0, 0)
        items.forEachIndexed { index, (value, caption) ->
            val tile = LinearLayout(this@FreeCommandsActivity).apply {
                orientation = LinearLayout.VERTICAL
                background = rounded(palette.panelStrong, palette.border, 14)
                setPadding(dp(12), dp(9), dp(12), dp(9))
                addView(label(value, 19f, palette.accent, true))
                addView(label(caption, 10.5f, palette.muted))
            }
            addView(tile, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                if (index > 0) marginStart = dp(8)
            })
        }
    }

    /** Шапка экрана обучения: заголовок, пояснение и счётчики. */
    private fun learningHero(title: String, subtitle: String, stats: List<Pair<String, String>>) {
        val hero = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = rounded(palette.panel, palette.border, if (look == Look.PREMIUM) 26 else 20)
            setPadding(dp(16), dp(16), dp(16), dp(14))
        }
        when (look) {
            Look.PREMIUM -> {
                hero.addView(label("JARVIS · LEARNING", 10f, palette.muted, true).apply { letterSpacing = .16f })
                hero.addView(label(title, 26f, fg, true).apply {
                    typeface = com.jarvis.app.ui.Fonts.display(this@FreeCommandsActivity, 700)
                    letterSpacing = -.02f
                })
            }
            Look.MODERN -> hero.addView(label(title, 23f, fg, true).apply { letterSpacing = -.01f })
            Look.CLASSIC -> hero.addView(label(title, 20f, fg, true))
        }
        hero.addView(label(subtitle, 13.5f, palette.muted))
        hero.addView(statRow(stats))
        putCard(hero, 0)
    }

    /** Нумерованный шаг записанного действия. */
    private fun stepItem(index: Int, text: String): View = when (look) {
        Look.CLASSIC -> label("$index. $text", 14f, fg)
        else -> LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.TOP
            addView(TextView(this@FreeCommandsActivity).apply {
                this.text = index.toString()
                textSize = 11f
                gravity = Gravity.CENTER
                setTextColor(palette.onAccent)
                background = rounded(palette.accent, palette.accent, 20)
            }, LinearLayout.LayoutParams(dp(20), dp(20)).apply { marginEnd = dp(9) })
            addView(label(text, 14f, fg), LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        }
    }

    /** Переключатель настройки обучения. */
    private fun settingRow(title: String, key: String, enabled: Boolean): View = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        setPadding(dp(2), dp(9), dp(2), dp(9))
        addView(column(2).apply {
            addView(label(title, 13.5f, fg, true))
            addView(label(if (enabled) "Включено" else "Выключено", 11f, palette.muted))
        }, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        addView(Switch(this@FreeCommandsActivity).apply {
            isChecked = enabled
            contentDescription = title
            setOnCheckedChangeListener { _, checked ->
                learningTask(JSONObject().put("op", "learning_settings").put(key, checked))
            }
        })
        setOnClickListener { (getChildAt(1) as? Switch)?.toggle() }
    }

    private fun renderLearningProposals() {
        val l = snapshot.optJSONObject("learning") ?: return
        val proposals = l.optJSONArray("proposals") ?: return
        for (i in 0 until proposals.length()) {
            val p = proposals.getJSONObject(i)
            val kind = p.optString("kind")
            val type = when (kind) {
                "alias" -> "Личное название приложения"
                "duration" -> "Привычная длительность"
                else -> "Новый повторяющийся сценарий"
            }
            val proposal = card(type, p.optString("explanation"))
            val value = p.optJSONObject("value") ?: JSONObject()
            when (kind) {
                "alias" -> proposal.addView(label("«${value.optString("phrase")}» → ${value.optJSONObject("app")?.optString("label")}", 14f, palette.accent, true))
                "duration" -> proposal.addView(label("${commandName(p.optString("scope"))} → ${FreeCommands.durationLabel(value.optInt("seconds"))}", 14f, palette.accent, true))
                "sequence" -> value.optJSONArray("steps")?.let { steps ->
                    for (j in 0 until steps.length()) proposal.addView(stepItem(j + 1, FreeCommands.stepTitle(this, steps.getJSONObject(j))))
                }
            }
            fun feedback(choice: String, name: String? = null) {
                learningTask(JSONObject().put("op", "proposal_feedback").put("id", p.optString("id")).put("choice", choice).apply { name?.let { put("name", it) } })
            }
            actionRow(proposal,
                "Сохранить" to { if (kind == "sequence") askText("Название новой команды", "") { name ->
                    if (name.isNotBlank()) feedback("accept", name) else toast("Введите название сценария")
                } else feedback("accept") },
                "Позже" to { feedback("later") })
            inlineButton(proposal, "Больше не предлагать", { feedback("never") })
            putCard(proposal)
        }
    }

    private fun commandName(id: String): String {
        val commands = snapshot.optJSONArray("commands") ?: JSONArray()
        val known = (0 until commands.length()).map { commands.getJSONObject(it) }
            .firstOrNull { it.optString("id") == id }?.optString("name").orEmpty()
        if (known.isNotBlank()) return known
        // Перенесённые правила держат имя внутри старого идентификатора: «legacy-<uuid>: таймер».
        val human = id.substringAfter(": ", "").trim()
        return if (id.startsWith("legacy-") && human.isNotBlank()) {
            human.replaceFirstChar { it.uppercase(Locale.getDefault()) }
        } else id
    }

    /** Длительность правила: слово «таймер» не дублируем, если оно уже есть в названии сценария. */
    private fun durationTitle(scope: String, seconds: Int): String {
        val span = FreeCommands.durationLabel(seconds)
        val name = commandName(scope)
        return if (name.contains("таймер", true) || name.contains("timer", true)) "$name · $span"
        else "$name: таймер $span"
    }

    private fun renderLearning() {
        val l = snapshot.optJSONObject("learning") ?: JSONObject()
        val d = l.optJSONObject("demonstration")
        val rules = l.optJSONArray("rules") ?: JSONArray()
        val proposals = l.optJSONArray("proposals") ?: JSONArray()
        val modeIds = arrayOf("explicit", "suggest", "automatic", "off")
        val modeTitles = arrayOf("Учи по моей просьбе", "Замечай и предлагай", "Подстраивайся сам", "Выключить обучение")
        val currentMode = modeIds.indexOf(l.optString("mode")).coerceAtLeast(0)

        learningHero(
            "Чему я научился",
            "Jarvis запоминает ваши названия, привычки и повторяющиеся действия. Всё хранится только на этом телефоне.",
            listOf(
                rules.length().toString() to "навыков",
                proposals.length().toString() to "предложений",
                l.optInt("observation_count").toString() to "наблюдений"
            )
        )

        sectionTitle(Ic.BOLT, "Научить новому действию")
        val guide = card("Покажите действия — Jarvis запомнит их",
            "Откройте нужные приложения и нажмите кнопки в нужном порядке. Потом запускайте сценарий своей фразой.")
        if (!com.jarvis.screencontrol.ScreenController.isAvailable()) {
            inlineButton(guide, "Включить службу Jarvis", {
                FreeCommandDialog.Builder(this).setTitle("Специальные возможности Android").setIcon(Ic.SHIELD)
                    .setMessage("Служба нужна, чтобы распознать показанную кнопку и нажать её при запуске сценария.")
                    .setPositiveButton("Открыть настройки") { _, _ ->
                        startActivity(Intent(android.provider.Settings.ACTION_ACCESSIBILITY_SETTINGS))
                    }.setNegativeButton("Отмена", null).show()
            }, true)
        } else if (d == null) inlineButton(guide, "Записать показ", {
            learningTask(JSONObject().put("op", "demo_start").put("name", "Мой новый сценарий"))
        }, true)
        inlineButton(guide, "Инструкция с примером", { showLearningHelp() })
        putCard(guide)

        d?.let { demo ->
            val recording = demo.optBoolean("recording")
            val steps = demo.optJSONArray("steps") ?: JSONArray()
            val capture = card(if (recording) "Запись действий идёт" else "Проверьте записанные шаги",
                if (recording) "Откройте нужное приложение и нажмите кнопки. Если шаг не появился, нажмите «Выбрать кнопку» поверх приложения и укажите нужный элемент. Затем завершите показ."
                else "Назовите сценарий фразой, которой будете его запускать. Например, «Включи VPN».")
            for (i in 0 until steps.length()) {
                capture.addView(stepItem(i + 1, FreeCommands.stepTitle(this, steps.getJSONObject(i))))
            }
            if (recording) inlineButton(capture, "Завершить показ", {
                learningTask(JSONObject().put("op", "demo_finish"))
            }, true)
            else if (steps.length() > 0) {
                inlineButton(capture, "Назвать и сохранить", {
                    askText("Фраза запуска", demo.optString("name")) { name ->
                        if (name.isNotBlank()) execute(JSONObject().put("op", "demo_save").put("name", name).put("steps", steps))
                    }
                }, true)
                inlineButton(capture, "Изменить шаги", { task { api(JSONObject().put("op", "demo_edit")); page = "draft"; loadDraft() } })
            } else capture.addView(label("Ни одной кнопки не добавлено. Отмените этот показ, начните новый и используйте «Выбрать кнопку» поверх приложения.", 14f, fg))
            inlineButton(capture, "Отменить показ", { learningTask(JSONObject().put("op", "demo_cancel")) })
            putCard(capture)
        }

        l.optJSONObject("pending")?.let { p ->
            sectionTitle(Ic.INFO, "Нужно ваше решение")
            val choice = card("Какое приложение называется «${p.optString("phrase")}»?", "Выберите приложение для этого слова. Можно сохранить связь или один раз открыть приложение.")
            p.optJSONObject("candidate")?.let { candidate ->
                inlineButton(choice, "Открыть ${candidate.optString("label")}", { execute(JSONObject().put("op", "voice").put("text", "да")) }, true)
            }
            actionRow(choice,
                "Открыть один раз" to { pickApp { execute(JSONObject().put("op", "app_choice").put("app", it)) } },
                "Открыть и запомнить" to { pickApp { execute(JSONObject().put("op", "app_choice").put("app", it).put("remember", true)) } })
            inlineButton(choice, "Отменить выбор", { execute(JSONObject().put("op", "voice").put("text", "отмена")) })
            putCard(choice)
        }

        sectionTitle(Ic.SHIELD, "Как Jarvis учится")
        val modesCard = card("Режим обучения", "Навыки работают на этом телефоне. Они не запускают действия без вашего запроса.")
        modesCard.addView(label("Сейчас: ${modeTitles[currentMode]}", 14f, palette.accent, true))
        inlineButton(modesCard, "Изменить режим", {
            FreeCommandDialog.Builder(this).setTitle("Участие в обучении").setIcon(Ic.BRAIN).setSingleChoiceItems(modeTitles, currentMode) { dialog, n ->
                dialog.dismiss(); learningTask(JSONObject().put("op", "learning_settings").put("mode", modeIds[n]))
            }.setNegativeButton("Отмена", null).show()
        }, true)
        modesCard.addView(divider())
        modesCard.addView(settingRow("Подбирать названия приложений", "auto_aliases", l.optBoolean("auto_aliases")))
        modesCard.addView(divider())
        modesCard.addView(settingRow("Подбирать длительность", "auto_durations", l.optBoolean("auto_durations")))
        modesCard.addView(divider())
        modesCard.addView(settingRow("Озвучивать подходящие предложения", "speak_suggestions", l.optBoolean("speak_suggestions")))
        putCard(modesCard)
        hint("Самостоятельные запуски настраиваются отдельно в разделе «Автоматизации».")

        if (proposals.length() > 0) {
            sectionTitle(Ic.CHART, "Предложения · ${proposals.length()}",
                "Jarvis заметил повторяющиеся действия и предлагает сохранить их.")
            renderLearningProposals()
        }

        sectionTitle(Ic.BRAIN, "Мои навыки · ${rules.length()}")
        if (rules.length() == 0) {
            val empty = card("Личных навыков пока нет",
                "Скажите Jarvis незнакомое название приложения, выберите нужное приложение и попросите его запомнить.")
            inlineButton(empty, "Как это работает", { showLearningHelp() })
            putCard(empty)
        } else {
            val groups = LinkedHashMap<String, JSONArray>()
            groups["alias"] = JSONArray()
            groups["duration"] = JSONArray()
            groups["other"] = JSONArray()
            for (i in 0 until rules.length()) {
                val r = rules.getJSONObject(i)
                val kind = r.optString("kind")
                groups[if (kind == "alias" || kind == "duration") kind else "other"]!!.put(r)
            }
            val groupTitles = mapOf(
                "alias" to "Личные названия",
                "duration" to "Привычные длительности",
                "other" to "Условия запуска"
            )
            groups.forEach { (kind, items) ->
                if (items.length() == 0) return@forEach
                groupTitle(groupTitles[kind] ?: "Другое")
                for (i in 0 until items.length()) {
                    val r = items.getJSONObject(i)
                    val id = r.getString("id")
                    val value = r.optJSONObject("value") ?: JSONObject()
                    val title = when (kind) {
                        "alias" -> "«${value.optString("phrase")}» открывает ${value.optJSONObject("app")?.optString("label")}"
                        "duration" -> durationTitle(r.optString("scope"), value.optInt("seconds"))
                        else -> "${commandName(r.optString("scope"))}: условие запуска"
                    }
                    val source = when (r.optString("source")) {
                        "explicit" -> "Вы попросили сохранить это правило"
                        "migrated" -> "Перенесено из предыдущей версии Jarvis"
                        "automatic" -> "${r.optInt("confirmations")} подтверждения в разных сессиях"
                        else -> "Правило принято из предложения Jarvis"
                    }
                    val detail = buildString {
                        append(source)
                        append(" · версия ${r.optLong("version")}")
                        append("\n")
                        append(r.optJSONObject("condition")?.let { "Устройство: ${it.optString("label")}" } ?: "Без ограничения по устройству")
                        if (!r.optBoolean("active")) append(" · приостановлено")
                    }
                    val skillCard = card(title, detail)
                    inlineButton(skillCard, if (r.optBoolean("active")) "Настроить навык" else "Настроить навык · приостановлен", {
                        ruleMenu(id, r.optString("kind"), r.optString("scope"), value, r.optJSONObject("condition") != null)
                    }, r.optBoolean("active"))
                    putCard(skillCard)
                }
            }
        }

        sectionTitle(Ic.CLOCK, "История и пояснения")
        l.optString("last_change").takeIf { it.isNotBlank() }?.let { putCard(card("Последнее изменение", it)) }
        val explanation = l.optString("last_explanation")
        if (explanation.isNotBlank()) putCard(card("Почему Jarvis так сделал", explanation))
        val history = card("Локальная история", "${l.optInt("observation_count")} наблюдений · автоматически хранятся не дольше 30 дней и не более 2000 записей.")
        inlineButton(history, "Очистить историю наблюдений", {
            FreeCommandDialog.Builder(this)
                .setTitle("Очистить наблюдения?")
                .setMessage("Удалятся наблюдения и незакрытые предложения. Сохранённые навыки и команды останутся.")
                .setNegativeButton("Оставить", null)
                .setPositiveButton("Очистить") { _, _ -> learningTask(JSONObject().put("op", "learning_clear_history")) }
                .show()
        })
        putCard(history)

        val suppressed = l.optJSONArray("suppressed") ?: JSONArray()
        for (i in 0 until suppressed.length()) {
            val key = suppressed.optString(i)
            val resume = card("Приостановлено", "Предложение «${key.substringBefore(':')}» больше не показывается.")
            inlineButton(resume, "Разрешить снова", { learningTask(JSONObject().put("op", "learning_resume").put("key", key)) })
            putCard(resume)
        }

        val help = card("Примеры обучения", "Личные названия, время таймера, предложения навыков и показ действий.")
        inlineButton(help, "Показать примеры", { showLearningHelp() })
        putCard(help)
    }
    private fun pickBluetooth(onPick: (JSONObject) -> Unit) {
        if (android.os.Build.VERSION.SDK_INT >= 31 && androidx.core.content.ContextCompat.checkSelfPermission(this, android.Manifest.permission.BLUETOOTH_CONNECT) != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(android.Manifest.permission.BLUETOOTH_CONNECT), 902)
            toast("После разрешения нажмите выбор устройства ещё раз"); return
        }
        val devices = BluetoothConditions.devices(this)
        if (devices.isEmpty()) { toast("Сначала выполните сопряжение устройства в настройках Bluetooth Android"); return }
        FreeCommandDialog.Builder(this).setTitle("Только с этим устройством").setIcon(Ic.PHONE).setItems(devices.map { it.second }.toTypedArray()) { _, i ->
            onPick(JSONObject().put("device_id", devices[i].first).put("label", devices[i].second))
        }.setNegativeButton("Отмена", null).show()
    }
    private fun stamp(at: Long) = SimpleDateFormat("dd.MM.yyyy HH:mm", Locale.getDefault()).format(Date(at))
    private fun askText(title: String, value: String, number: Boolean = false, onSave: (String) -> Unit) {
        val field = input(value, title, number)
        FreeCommandDialog.Builder(this).setTitle(title).setIcon(Ic.CHAT).setView(field).setPositiveButton("Готово") { _, _ -> onSave(field.text.toString().trim()) }.setNegativeButton("Отмена", null).show()
    }
    private fun askDuration(title: String, seconds: Int, onSave: (Int) -> Unit) {
        var unit = 60
        val panel = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
        }
        panel.addView(label("Длительность", 12.5f, palette.muted, true), LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = dp(8) })
        val field = input((seconds / 60.0).toBigDecimal().stripTrailingZeros().toPlainString(), "Длительность", true).apply {
            contentDescription = "Длительность"
            keyListener = DigitsKeyListener.getInstance("0123456789.,")
            setRawInputType(InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_FLAG_DECIMAL)
            setSingleLine()
            setSelectAllOnFocus(true)
            textSize = 32f
            typeface = monoFace()
            gravity = Gravity.CENTER
        }
        panel.addView(field, LinearLayout.LayoutParams(-1, -2))
        val units = RadioGroup(this).apply {
            orientation = RadioGroup.HORIZONTAL
            background = rounded(blend(palette.bg, palette.text, .045f), palette.border, if (look == Look.PREMIUM) 24 else 14)
            setPadding(dp(4), dp(4), dp(4), dp(4))
            contentDescription = "Единицы времени"
        }
        val choices = listOf("Минуты" to 60, "Секунды" to 1, "Часы" to 3600).mapIndexed { index, (name, factor) ->
            RadioButton(this).apply {
                id = View.generateViewId()
                text = name
                tag = factor
                buttonDrawable = null
                gravity = Gravity.CENTER
                textSize = 13f
                typeface = face(true)
                minWidth = 0
                minimumWidth = 0
                minHeight = dp(48)
                setPadding(dp(4), dp(6), dp(4), dp(6))
                isSingleLine = true
                androidx.core.widget.TextViewCompat.setAutoSizeTextTypeUniformWithConfiguration(
                    this, 10, 13, 1, android.util.TypedValue.COMPLEX_UNIT_SP,
                )
                units.addView(this, RadioGroup.LayoutParams(0, -2, 1f).apply { if (index > 0) marginStart = dp(4) })
            }
        }
        panel.addView(units, LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(12); bottomMargin = dp(8) })
        panel.addView(label("От 1 секунды до 24 часов. Можно вводить дробное значение.", 12.5f, palette.muted))
        val error = label("", 12.5f, palette.danger).apply {
            visibility = View.GONE
            accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        }
        panel.addView(error)
        fun updateUnits() {
            choices.forEach { choice ->
                choice.setTextColor(if (choice.isChecked) palette.onAccent else fg)
                choice.background = if (choice.isChecked) rounded(palette.accent, palette.accent, if (look == Look.PREMIUM) 22 else 10) else null
            }
        }
        units.setOnCheckedChangeListener { _, id ->
            unit = choices.first { it.id == id }.tag as Int
            error.visibility = View.GONE
            updateUnits()
        }
        units.check(choices.first().id)
        field.doAfterTextChanged { error.visibility = View.GONE }
        val dialog = FreeCommandDialog.Builder(this).setTitle(title).setIcon(Ic.CLOCK).setView(panel)
            .setPositiveButton("Готово", null).setNegativeButton("Отмена", null).create()
        dialog.setOnShowListener {
            dialog.getButton(DialogInterface.BUTTON_POSITIVE).setOnClickListener {
                val raw = field.text.toString().trim().replace(',', '.')
                val value = (raw.toDoubleOrNull() ?: Double.NaN) * unit
                val rounded = kotlin.math.round(value)
                val message = when {
                    !raw.matches(Regex("(?:\\d+(?:\\.\\d*)?|\\.\\d+)")) || !value.isFinite() || value < 1 || value > 86_400 -> "Укажите длительность от 1 секунды до 24 часов."
                    kotlin.math.abs(value - rounded) > 0.000001 -> "Укажите длительность с точностью до секунды."
                    else -> null
                }
                if (message != null) {
                    error.text = message
                    error.visibility = View.VISIBLE
                    field.requestFocus()
                } else {
                    dialog.dismiss()
                    onSave(rounded.toInt())
                }
            }
        }
        dialog.show()
        dialog.window?.setSoftInputMode(android.view.WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN)
    }
    private fun pickApp(onPick: (JSONObject) -> Unit) {
        InstalledAppPicker.show(this) { pkg, label -> onPick(FreeCommands.appJson(pkg, label)) }
    }
    private fun shortcut(id: String, name: String) = ShortcutInfo.Builder(this, "free-$id").setShortLabel(name.take(40))
        .setIcon(Icon.createWithResource(this, R.mipmap.ic_launcher))
        .setIntent(Intent(this, FreeCommandsActivity::class.java).setAction(Intent.ACTION_RUN).setData(Uri.parse("jarvis-command://run/$id"))).build()
    private fun pin(c: JSONObject) {
        val manager = getSystemService(ShortcutManager::class.java)
        if (!manager.isRequestPinShortcutSupported) { toast("Лаунчер не поддерживает закрепление. Запускайте команду из «Моих команд»."); return }
        if (!manager.requestPinShortcut(shortcut(c.getString("id"), c.getString("name")), null)) toast("Не удалось закрепить. Команда доступна здесь.")
    }
    private fun updateShortcut(id: String, name: String) { runCatching { getSystemService(ShortcutManager::class.java).updateShortcuts(listOf(shortcut(id, name))) } }
    private suspend fun export(c: JSONObject) {
        val file = api(JSONObject().put("op", "export").put("id", c.getString("id")))
        val output = withContext(Dispatchers.IO) {
            File(filesDir, "command-share").apply { mkdirs() }.resolve("command-${c.getString("id")}.jarvis.json").apply { writeText(file.toString(2)) }
        }
        val uri = FileProvider.getUriForFile(this, "$packageName.files", output)
        startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("application/vnd.jarvis.command+json").putExtra(Intent.EXTRA_STREAM, uri).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION), "Поделиться командой"))
    }
    private fun updateWindow() {
        if (!::body.isInitialized) return
        val left = (FreeCommands.windowUntil - SystemClock.elapsedRealtime() + 999) / 1000
        windowLabel?.visibility = if (left > 0) View.VISIBLE else View.GONE
        windowLabel?.text = if (left > 0) "Можно говорить без «Джарвис» · ${left} с\n${FreeCommands.windowHint}" else ""
    }
}
