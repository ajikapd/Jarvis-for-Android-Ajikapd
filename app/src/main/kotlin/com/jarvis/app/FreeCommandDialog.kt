package com.jarvis.app

import android.app.Dialog
import android.content.Context
import android.content.DialogInterface
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.ColorDrawable
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.Window
import android.view.WindowManager
import android.widget.Button
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.RadioButton
import android.widget.ScrollView
import android.widget.TextView
import androidx.core.graphics.ColorUtils
import com.jarvis.app.ui.Fonts
import com.jarvis.app.ui.Ic
import com.jarvis.app.ui.IconView
import com.jarvis.app.ui.Skins
import com.jarvis.app.ui.alpha
import com.jarvis.app.ui.dp

/** Окна личных сценариев используют тот же визуальный язык, что и открывший их экран. */
internal class FreeCommandDialog private constructor(context: Context, private val spec: Spec) : Dialog(context) {
    data class Item(val title: String, val detail: String? = null, val icon: String = Ic.GRID, val destructive: Boolean = false, val image: Drawable? = null)
    private data class Action(val text: String, val listener: DialogInterface.OnClickListener?)
    private data class Spec(
        var title: String = "",
        var subtitle: String? = null,
        var icon: String = Ic.GRID,
        var message: String? = null,
        var view: View? = null,
        var items: List<Item> = emptyList(),
        var selected: Int? = null,
        var onItem: DialogInterface.OnClickListener? = null,
        val actions: LinkedHashMap<Int, Action> = linkedMapOf(),
    )

    class Builder(private val context: Context) {
        private val spec = Spec()
        fun setTitle(title: String) = apply { spec.title = title }
        fun setSubtitle(subtitle: String) = apply { spec.subtitle = subtitle }
        fun setIcon(icon: String) = apply { spec.icon = icon }
        fun setMessage(message: String) = apply { spec.message = message }
        fun setView(view: View) = apply { spec.view = view }
        fun setItems(items: Array<String>, listener: DialogInterface.OnClickListener) =
            setItems(items.map { Item(it) }, listener)
        fun setItems(items: List<Item>, listener: DialogInterface.OnClickListener) = apply {
            spec.items = items
            spec.onItem = listener
        }
        fun setSingleChoiceItems(items: Array<String>, selected: Int, listener: DialogInterface.OnClickListener) = apply {
            setItems(items, listener)
            spec.selected = selected
        }
        fun setPositiveButton(text: String, listener: DialogInterface.OnClickListener?) = apply {
            spec.actions[DialogInterface.BUTTON_POSITIVE] = Action(text, listener)
        }
        fun setNegativeButton(text: String, listener: DialogInterface.OnClickListener?) = apply {
            spec.actions[DialogInterface.BUTTON_NEGATIVE] = Action(text, listener)
        }
        fun setNeutralButton(text: String, listener: DialogInterface.OnClickListener?) = apply {
            spec.actions[DialogInterface.BUTTON_NEUTRAL] = Action(text, listener)
        }
        fun create() = FreeCommandDialog(context, spec.copy(actions = LinkedHashMap(spec.actions)))
        fun show() = create().apply { show() }
    }

    private val classic = UiMode.isClassic(context)
    private val premium = UiMode.isPremium(context)
    private val skin = Skins.current(context)
    private val palette = ThemeApplier.palette(JarvisSettings.theme(context))
    private val accent = if (classic) palette.primary else skin.accent
    private val ink = if (classic) palette.text else skin.text
    private val muted = if (classic) palette.muted else skin.muted
    private val border = if (classic) palette.border else skin.line
    private val danger = if (classic) palette.danger else skin.danger
    private val surface = if (classic) palette.panel else ColorUtils.blendARGB(skin.bg, accent, if (premium) .065f else .08f)
    private val rowFill = if (classic) palette.panelSoft else ColorUtils.blendARGB(surface, ink, .035f)
    private val buttons = HashMap<Int, Button>()

    fun getButton(which: Int): Button = requireNotNull(buttons[which])

    private fun bodyFace(bold: Boolean = false): Typeface = when {
        !classic -> Fonts.body(context, if (bold) 600 else 500)
        bold -> Typeface.create("sans-serif-medium", Typeface.NORMAL)
        else -> Typeface.DEFAULT
    }
    private fun shape(fill: Int, line: Int = border, radius: Int = 14) = GradientDrawable().apply {
        setColor(fill)
        cornerRadius = context.dp(radius).toFloat()
        setStroke(context.dp(1), line)
    }
    private fun interactive(fill: Int, line: Int = border, radius: Int = 14) =
        RippleDrawable(ColorStateList.valueOf(alpha(accent, .16f)), shape(fill, line, radius), shape(Color.WHITE, Color.TRANSPARENT, radius))
    private fun text(value: String, size: Float, color: Int = ink, bold: Boolean = false) = TextView(context).apply {
        this.text = value
        textSize = size
        setTextColor(color)
        typeface = bodyFace(bold)
        includeFontPadding = false
        setLineSpacing(0f, 1.15f)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        requestWindowFeature(Window.FEATURE_NO_TITLE)
        super.onCreate(savedInstanceState)
        setTitle(spec.title)
        val padding = context.dp(if (premium) 22 else 20)
        val root = object : LinearLayout(context) {
            override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
                val available = MeasureSpec.getSize(heightMeasureSpec)
                val cap = (resources.displayMetrics.heightPixels * .84f).toInt()
                val maxHeight = if (MeasureSpec.getMode(heightMeasureSpec) == MeasureSpec.UNSPECIFIED) cap else minOf(available, cap)
                super.onMeasure(widthMeasureSpec, MeasureSpec.makeMeasureSpec(maxHeight, MeasureSpec.AT_MOST))
            }
        }.apply {
            orientation = LinearLayout.VERTICAL
            setPadding(padding, context.dp(if (premium) 12 else 20), padding, context.dp(20))
            background = if (classic) shape(surface, border, 18) else GradientDrawable(
                GradientDrawable.Orientation.TOP_BOTTOM,
                intArrayOf(ColorUtils.blendARGB(surface, accent, if (premium) .045f else .025f), surface),
            ).apply {
                cornerRadius = context.dp(if (premium) 28 else 18).toFloat()
                setStroke(context.dp(1), border)
            }
            clipToOutline = true
            isFocusableInTouchMode = true
        }
        if (premium) root.addView(View(context).apply { background = shape(alpha(ink, .23f), Color.TRANSPARENT, 2) },
            LinearLayout.LayoutParams(context.dp(32), context.dp(4)).apply { gravity = Gravity.CENTER_HORIZONTAL; bottomMargin = context.dp(20) })
        if (!classic && !premium) root.addView(View(context).apply { background = shape(accent, accent, 2) },
            LinearLayout.LayoutParams(context.dp(36), context.dp(3)).apply { bottomMargin = context.dp(16) })

        val heading = LinearLayout(context).apply { orientation = LinearLayout.HORIZONTAL; gravity = Gravity.TOP }
        if (!classic) heading.addView(FrameLayout(context).apply {
            background = shape(alpha(accent, .10f), alpha(accent, .18f), if (premium) 22 else 12)
            addView(IconView(context, spec.icon, accent, 21), FrameLayout.LayoutParams(-2, -2, Gravity.CENTER))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
        }, LinearLayout.LayoutParams(context.dp(44), context.dp(44)).apply { marginEnd = context.dp(12) })
        heading.addView(LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            if (premium) addView(text("JARVIS · НАСТРОЙКИ", 9f, muted).apply {
                typeface = Fonts.mono(context); letterSpacing = .12f
                setPadding(0, 0, 0, context.dp(8))
            })
            addView(text(spec.title, if (classic) 20f else 23f, bold = true).apply {
                if (!classic) typeface = Fonts.display(context, 700)
                isAccessibilityHeading = true
            })
            spec.subtitle?.let { addView(text(it, 12.5f, muted).apply { setPadding(0, context.dp(7), 0, 0) }) }
        }, LinearLayout.LayoutParams(0, -2, 1f))
        root.addView(heading, LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = context.dp(20) })

        val content = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
        spec.message?.let { content.addView(text(it, 14f).apply { setPadding(0, 0, 0, context.dp(12)) }) }
        spec.view?.let { content.addView(it, LinearLayout.LayoutParams(-1, -2)) }
        spec.items.forEachIndexed { index, item ->
            val row = if (spec.selected != null) choice(item, index) else menuRow(item, index)
            content.addView(row, LinearLayout.LayoutParams(-1, -2).apply { if (index > 0) topMargin = context.dp(if (classic) 4 else 8) })
        }
        root.addView(ScrollView(context).apply {
            isFillViewport = false
            clipToPadding = false
            addView(content)
        }, LinearLayout.LayoutParams(-1, -2, 1f))
        if (spec.actions.isNotEmpty()) root.addView(footer(), LinearLayout.LayoutParams(-1, -2).apply { topMargin = context.dp(18) })
        setContentView(root)
        setCanceledOnTouchOutside(true)
        window?.apply {
            setBackgroundDrawable(ColorDrawable(Color.TRANSPARENT))
            addFlags(WindowManager.LayoutParams.FLAG_DIM_BEHIND)
            setDimAmount(if (premium) .42f else .56f)
            setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE or WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN)
        }
    }

    override fun onStart() {
        super.onStart()
        val width = minOf(context.resources.displayMetrics.widthPixels - context.dp(if (premium) 24 else 40), context.dp(480))
        window?.apply {
            setGravity(if (premium) Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL else Gravity.CENTER)
            attributes = attributes.apply { y = if (premium) context.dp(12) else 0 }
            setLayout(width, ViewGroup.LayoutParams.WRAP_CONTENT)
        }
    }

    private fun select(index: Int) {
        HudFeedback.key(buttons.values.firstOrNull() ?: window!!.decorView)
        dismiss()
        spec.onItem?.onClick(this, index)
    }

    private fun choice(item: Item, index: Int) = RadioButton(context).apply {
        id = View.generateViewId()
        text = item.title
        textSize = 14f
        typeface = bodyFace(spec.selected == index)
        setTextColor(ink)
        isChecked = spec.selected == index
        buttonTintList = ColorStateList(arrayOf(intArrayOf(android.R.attr.state_checked), intArrayOf()), intArrayOf(accent, muted))
        background = interactive(if (isChecked) ColorUtils.blendARGB(rowFill, accent, .12f) else rowFill, if (isChecked) alpha(accent, .45f) else border)
        minHeight = context.dp(56)
        setPadding(context.dp(12), context.dp(10), context.dp(12), context.dp(10))
        setOnClickListener { select(index) }
    }

    private fun menuRow(item: Item, index: Int) = LinearLayout(context).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        minimumHeight = context.dp(if (classic) 54 else 64)
        setPadding(context.dp(12), context.dp(12), context.dp(12), context.dp(12))
        val color = if (item.destructive) danger else accent
        background = interactive(if (classic) Color.TRANSPARENT else rowFill, if (classic) Color.TRANSPARENT else border, if (premium) 18 else 12)
        val leading = item.image?.let { icon ->
            ImageView(context).apply {
                setImageDrawable(icon)
                scaleType = ImageView.ScaleType.FIT_CENTER
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            }
        } ?: IconView(context, item.icon, color, 20)
        val iconSize = context.dp(if (item.image != null) 36 else 20)
        addView(leading, LinearLayout.LayoutParams(iconSize, iconSize).apply { marginEnd = context.dp(12) })
        addView(LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            addView(text(item.title, 14f, if (item.destructive) danger else ink, true))
            item.detail?.let { addView(text(it, 11.5f, muted).apply { setPadding(0, context.dp(5), 0, 0) }) }
        }, LinearLayout.LayoutParams(0, -2, 1f))
        if (!item.destructive) addView(IconView(context, Ic.SEND, muted, 16), LinearLayout.LayoutParams(context.dp(16), context.dp(16)).apply { marginStart = context.dp(8) })
        isFocusable = true
        setOnClickListener { select(index) }
    }

    private fun footer() = LinearLayout(context).apply {
        val stacked = spec.actions.size > 2 || context.resources.configuration.fontScale > 1.3f
        orientation = if (stacked) LinearLayout.VERTICAL else LinearLayout.HORIZONTAL
        val ordered = listOf(DialogInterface.BUTTON_NEGATIVE, DialogInterface.BUTTON_NEUTRAL, DialogInterface.BUTTON_POSITIVE)
        ordered.filter { spec.actions.containsKey(it) }.forEachIndexed { index, which ->
            val action = spec.actions.getValue(which)
            val primary = which == DialogInterface.BUTTON_POSITIVE
            val button = Button(context).apply {
                id = when (which) {
                    DialogInterface.BUTTON_POSITIVE -> android.R.id.button1
                    DialogInterface.BUTTON_NEGATIVE -> android.R.id.button2
                    else -> android.R.id.button3
                }
                text = action.text
                isAllCaps = false
                textSize = 14f
                typeface = bodyFace(true)
                setTextColor(if (primary) { if (classic) palette.onPrimary else skin.onAccent } else ink)
                minWidth = 0; minimumWidth = 0
                minHeight = context.dp(48); minimumHeight = context.dp(48)
                setPadding(context.dp(10), context.dp(10), context.dp(10), context.dp(10))
                background = interactive(if (primary) accent else rowFill, if (primary) accent else border, if (premium) 24 else 12)
                setOnClickListener {
                    HudFeedback.key(it)
                    dismiss()
                    action.listener?.onClick(this@FreeCommandDialog, which)
                }
            }
            buttons[which] = button
            addView(button, LinearLayout.LayoutParams(if (stacked) -1 else 0, -2, if (stacked) 0f else 1f).apply {
                if (index > 0) { if (stacked) topMargin = context.dp(8) else marginStart = context.dp(10) }
            })
        }
    }
}
