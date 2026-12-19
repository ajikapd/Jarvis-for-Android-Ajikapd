package com.jarvis.screencontrol

import android.graphics.PixelFormat
import android.graphics.Rect
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.view.accessibility.AccessibilityNodeInfo
import android.widget.Button
import android.widget.FrameLayout
import android.widget.Toast

/** Opt-in selection for custom controls that do not send a click event. */
internal class DemonstrationPicker(
    private val service: JarvisAccessibilityService,
    private val select: (Int, Int) -> Unit,
) {
    private val main = Handler(Looper.getMainLooper())
    private var overlay: View? = null
    private var active = false
    private val expire = Runnable {
        active = false
        removeOverlay()
    }

    fun update(recording: Boolean) {
        main.post {
            main.removeCallbacks(expire)
            active = recording
            removeOverlay()
            if (active) {
                showChip()
                main.postDelayed(expire, 300_000)
            }
        }
    }

    private fun showChip() {
        val button = Button(service).apply {
            isAllCaps = false
            text = "Выбрать кнопку"
            setOnClickListener { selectOnScreen() }
        }
        show(button, WindowManager.LayoutParams.WRAP_CONTENT, WindowManager.LayoutParams.WRAP_CONTENT,
            Gravity.BOTTOM or Gravity.END)
    }

    private fun selectOnScreen() {
        val layer = FrameLayout(service).apply {
            setBackgroundColor(0x19000000)
            addView(Button(service).apply {
                isAllCaps = false
                text = "Коснитесь нужной кнопки · Отмена"
                setOnClickListener { showChip() }
            }, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.TOP))
            setOnTouchListener { _, event ->
                if (event.actionMasked == MotionEvent.ACTION_UP) {
                    removeOverlay()
                    select(event.rawX.toInt(), event.rawY.toInt())
                    if (active) showChip()
                }
                true
            }
        }
        show(layer, WindowManager.LayoutParams.MATCH_PARENT, WindowManager.LayoutParams.MATCH_PARENT, Gravity.TOP)
    }

    private fun show(view: View, width: Int, height: Int, gravity: Int) {
        removeOverlay()
        val params = WindowManager.LayoutParams(width, height,
            WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL,
            PixelFormat.TRANSLUCENT).apply { this.gravity = gravity }
        val wm = service.getSystemService(WindowManager::class.java)
        if (runCatching { wm.addView(view, params) }.isSuccess) overlay = view
    }

    private fun removeOverlay() {
        overlay?.let { runCatching { service.getSystemService(WindowManager::class.java).removeViewImmediate(it) } }
        overlay = null
    }

    fun reportSelection(accepted: Boolean) {
        main.post {
            if (active) Toast.makeText(service, if (accepted) "Кнопка добавлена в показ" else
                "Эту кнопку не удалось распознать. Откройте нужное приложение и попробуйте ещё раз.",
                Toast.LENGTH_SHORT).show()
        }
    }

    companion object {
        @Suppress("DEPRECATION")
        fun find(root: AccessibilityNodeInfo, x: Int, y: Int): DemonstratedTap? {
            val pkg = root.packageName?.toString() ?: return null
            val candidates = mutableListOf(root to 0)
            var cursor = 0
            var selected: AccessibilityNodeInfo? = null
            var selectedDepth = -1
            var ambiguous = false
            try {
                while (cursor < candidates.size && candidates.size <= 600) {
                    val (node, depth) = candidates[cursor++]
                    if (node.packageName?.toString() != pkg || !node.isVisibleToUser ||
                        !Rect().also(node::getBoundsInScreen).contains(x, y)) continue
                    if (node.isClickable && node.isEnabled && !node.isEditable && !node.isPassword) {
                        if (depth > selectedDepth) {
                            selectedDepth = depth
                            selected = node
                            ambiguous = false
                        } else if (depth == selectedDepth) ambiguous = true
                    }
                    for (i in 0 until node.childCount.coerceAtMost(601 - candidates.size)) {
                        node.getChild(i)?.let { candidates.add(it to depth + 1) }
                    }
                }
                return selected?.takeIf { !ambiguous && cursor == candidates.size }
                    ?.let { DemonstratedTap.fromNode(pkg, it, selecting = true) }
            } finally {
                for (i in 1 until candidates.size) candidates[i].first.recycle()
            }
        }
    }
}
