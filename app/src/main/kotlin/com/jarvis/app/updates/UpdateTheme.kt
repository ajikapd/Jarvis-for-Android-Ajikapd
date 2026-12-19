package com.jarvis.app.updates

import android.app.Activity
import android.content.Context
import android.graphics.Color
import androidx.appcompat.view.ContextThemeWrapper
import androidx.core.graphics.ColorUtils
import com.jarvis.app.JarvisSettings
import com.jarvis.app.R
import com.jarvis.app.ThemeApplier
import com.jarvis.app.UiMode
import com.jarvis.app.ui.Skins

internal data class UpdatePalette(val background: Int, val text: Int, val accent: Int, val onAccent: Int, val light: Boolean)

internal object UpdateTheme {
    fun colors(activity: Activity): UpdatePalette {
        if (!UiMode.isClassic(activity)) {
            val p = Skins.current(activity)
            return UpdatePalette(p.bg, p.text, p.accent, readableOn(p.accent), p.light)
        }
        val p = ThemeApplier.palette(JarvisSettings.theme(activity))
        return UpdatePalette(p.panel, p.text, p.primary, readableOn(p.primary), p.lightBars)
    }
    fun context(activity: Activity): Context = ContextThemeWrapper(activity,
        if (colors(activity).light) R.style.Theme_Jarvis_Light else R.style.Theme_Jarvis)
    private fun readableOn(background: Int): Int =
        if (ColorUtils.calculateContrast(Color.BLACK, background) >= ColorUtils.calculateContrast(Color.WHITE, background)) Color.BLACK else Color.WHITE
}
