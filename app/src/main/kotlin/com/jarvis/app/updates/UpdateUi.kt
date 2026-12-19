package com.jarvis.app.updates

import android.app.Activity
import android.app.Application
import android.content.Intent
import android.content.res.ColorStateList
import android.graphics.Color
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.view.View
import android.view.ViewGroup
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.TextView
import androidx.appcompat.app.AlertDialog
import com.google.android.material.button.MaterialButton
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.shape.MaterialShapeDrawable
import com.jarvis.app.R
import java.lang.ref.WeakReference
import java.util.Locale

/** Foreground-only presentation. Update policy, file state and work belong to AppUpdates. */
object UpdateUi {
    private var installed = false
    private var foreground = WeakReference<Activity>(null)
    private var aboutDialog: AlertDialog? = null
    private var aboutOwner = WeakReference<Activity>(null)
    private var dialog: AlertDialog? = null
    private var dialogOwner = WeakReference<Activity>(null)
    private var title: TextView? = null
    private var message: TextView? = null
    private var progress: ProgressBar? = null
    private var progressText: TextView? = null
    private var controls: LinearLayout? = null
    private var renderedKey: String? = null
    private var manualSession = false
    private var permissionTrip = false
    private var restoring = false
    private val main = Handler(Looper.getMainLooper())
    private val mandatoryTick = object : Runnable {
        override fun run() {
            val activity = foreground.get()?.takeUnless { it.isFinishing || it.isDestroyed } ?: return
            if (AppUpdates.snapshot.mandatory) AppUpdates.check(activity, true)
            main.postDelayed(this, 4 * 60 * 1000L)
        }
    }
    private val listener: (UpdateSnapshot) -> Unit = { state ->
        foreground.get()?.takeUnless { it.isFinishing || it.isDestroyed }?.let { render(it, state) }
    }

    fun install(app: Application) {
        if (installed) return
        installed = true
        AppUpdates.install(app)
        AppUpdates.addListener(listener)
        app.registerActivityLifecycleCallbacks(object : Application.ActivityLifecycleCallbacks {
            override fun onActivityResumed(activity: Activity) {
                foreground = WeakReference(activity)
                main.removeCallbacks(mandatoryTick)
                main.postDelayed(mandatoryTick, 4 * 60 * 1000L)
                main.post {
                    if (foreground.get() !== activity || activity.isFinishing || activity.isDestroyed) return@post
                    render(activity, AppUpdates.snapshot)
                    if (permissionTrip) {
                        permissionTrip = false
                        // Android settings never count as a successful install. Backend revalidates the file.
                        if (activity.packageManager.canRequestPackageInstalls()) AppUpdates.installDownloaded(activity)
                    }
                    // A mandatory lease must be refreshed on return, regardless of the normal interval.
                    AppUpdates.check(activity, AppUpdates.snapshot.mandatory)
                }
            }
            override fun onActivityPaused(activity: Activity) {
                if (foreground.get() === activity) { foreground.clear(); main.removeCallbacks(mandatoryTick) }
                if (dialogOwner.get() === activity) closeDialog()
                if (aboutOwner.get() === activity) closeAbout()
            }
            override fun onActivityDestroyed(activity: Activity) {
                if (dialogOwner.get() === activity) closeDialog()
                if (aboutOwner.get() === activity) closeAbout()
                if (foreground.get() === activity) { foreground.clear(); main.removeCallbacks(mandatoryTick) }
            }
            override fun onActivityCreated(activity: Activity, state: Bundle?) = Unit
            override fun onActivityStarted(activity: Activity) = Unit
            override fun onActivityStopped(activity: Activity) = Unit
            override fun onActivitySaveInstanceState(activity: Activity, state: Bundle) = Unit
        })
    }

    fun about(activity: Activity) {
        if (AppUpdates.snapshot.mandatory) { render(activity, AppUpdates.snapshot); return }
        closeAbout()
        aboutOwner = WeakReference(activity)
        val info = activity.packageManager.getPackageInfo(activity.packageName, 0)
        val text = activity.getString(R.string.updates_installed_version, info.versionName.orEmpty(), info.longVersionCode)
        aboutDialog = themedBuilder(activity)
            .setTitle(R.string.updates_about)
            .setMessage(text)
            .setPositiveButton(R.string.updates_check) { _, _ -> check(activity) }
            .setNegativeButton(R.string.updates_close, null)
            .show().also { window ->
                for (id in listOf(AlertDialog.BUTTON_POSITIVE, AlertDialog.BUTTON_NEGATIVE)) {
                    window.getButton(id)?.apply { minHeight = dp(activity, 48); isAllCaps = false; setTextColor(UpdateTheme.colors(activity).text) }
                }
            }
    }

    fun check(activity: Activity) {
        closeAbout()
        manualSession = true
        foreground = WeakReference(activity)
        // Backend publishes CHECKING on the main queue; do not render a stale IDLE here.
        render(activity, AppUpdates.snapshot.copy(phase = UpdatePhase.CHECKING, message = ""))
        AppUpdates.check(activity, true)
    }

    private fun render(activity: Activity, state: UpdateSnapshot) {
        if (state.phase == UpdatePhase.IDLE) { manualSession = false; closeDialog(); return }
        val active = dialogOwner.get() === activity && dialog?.isShowing == true
        val show = state.mandatory || manualSession || state.phase in setOf(
            UpdatePhase.AVAILABLE, UpdatePhase.DOWNLOADING, UpdatePhase.READY,
            UpdatePhase.INSTALL_PERMISSION, UpdatePhase.INSTALLER_OPENED,
        ) || (state.phase == UpdatePhase.ERROR && active)
        if (!show) { closeDialog(); return }
        closeAbout()
        if (!active) createDialog(activity)
        val key = "${state.phase}|${state.mandatory}|${state.release?.build}|${state.message}"
        dialog?.setCancelable(!state.mandatory && state.phase != UpdatePhase.DOWNLOADING)
        dialog?.setCanceledOnTouchOutside(!state.mandatory && state.phase != UpdatePhase.DOWNLOADING)
        if (key != renderedKey) {
            renderedKey = key
            title?.setText(when (state.phase) {
                UpdatePhase.CHECKING -> R.string.updates_checking
                UpdatePhase.CURRENT -> R.string.updates_current
                UpdatePhase.PAUSED -> R.string.updates_paused
                UpdatePhase.AVAILABLE -> if (state.mandatory) R.string.updates_required else R.string.updates_available
                UpdatePhase.DOWNLOADING -> R.string.updates_downloading
                UpdatePhase.READY -> R.string.updates_ready
                UpdatePhase.INSTALL_PERMISSION -> R.string.updates_permission
                UpdatePhase.INSTALLER_OPENED -> R.string.updates_installer_opened
                UpdatePhase.ERROR -> R.string.updates_error
                UpdatePhase.IDLE -> R.string.updates_about
            })
            val details = state.release?.let {
                activity.getString(R.string.updates_release_details, it.versionName, it.build, size(it.sizeBytes)) +
                    if (it.notes.isBlank()) "" else "\n\n${it.notes}"
            }.orEmpty()
            val explanation = when (state.phase) {
                UpdatePhase.AVAILABLE -> if (state.mandatory) activity.getString(R.string.updates_required_reason) else ""
                UpdatePhase.INSTALL_PERMISSION -> activity.getString(R.string.updates_permission_reason)
                UpdatePhase.INSTALLER_OPENED -> activity.getString(R.string.updates_installer_reason)
                UpdatePhase.ERROR -> state.message.ifBlank { activity.getString(R.string.updates_error_retry) }
                else -> state.message
            }
            message?.text = listOf(details, explanation).filter { it.isNotBlank() }.joinToString("\n\n")
            controls?.removeAllViews()
            configureActions(activity, state)
        }
        val downloading = state.phase == UpdatePhase.DOWNLOADING
        progress?.visibility = if (downloading) View.VISIBLE else View.GONE
        progressText?.visibility = if (downloading) View.VISIBLE else View.GONE
        if (downloading) {
            val percent = if (state.totalBytes > 0) ((state.downloadedBytes.toDouble() / state.totalBytes) * 100).toInt().coerceIn(0, 100) else null
            progress?.isIndeterminate = percent == null
            if (percent != null) progress?.progress = percent
            val label = if (percent != null) activity.getString(R.string.updates_progress, percent)
                else activity.getString(R.string.updates_downloading)
            if (progressText?.text != label) progressText?.text = label
        }
    }

    private fun configureActions(activity: Activity, state: UpdateSnapshot) {
        fun dismiss() {
            if (!state.mandatory) { manualSession = false; AppUpdates.continueOffline(); closeDialog() }
        }
        when (state.phase) {
            UpdatePhase.AVAILABLE -> {
                button(activity, R.string.updates_update) { state.release?.let { AppUpdates.download(activity, it) } }
                if (!state.mandatory) button(activity, R.string.updates_later) {
                    manualSession = false; AppUpdates.postpone(); closeDialog()
                }
            }
            UpdatePhase.DOWNLOADING -> button(activity, R.string.updates_cancel_download) { AppUpdates.cancelDownload() }
            UpdatePhase.READY -> {
                button(activity, R.string.updates_install) { AppUpdates.installDownloaded(activity) }
                if (!state.mandatory) button(activity, R.string.updates_not_now) { dismiss() }
            }
            UpdatePhase.INSTALL_PERMISSION -> {
                button(activity, R.string.updates_open_settings) {
                    permissionTrip = true
                    runCatching { activity.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${activity.packageName}"))) }
                        .onFailure {
                            permissionTrip = false
                            message?.setText(R.string.updates_settings_unavailable)
                        }
                }
                if (!state.mandatory) button(activity, R.string.updates_not_now) { dismiss() }
            }
            UpdatePhase.ERROR -> {
                button(activity, R.string.updates_retry) { AppUpdates.check(activity, true) }
                if (!state.mandatory) button(activity, R.string.updates_continue) { dismiss() }
            }
            UpdatePhase.INSTALLER_OPENED -> {
                button(activity, R.string.updates_retry_install) { AppUpdates.installDownloaded(activity) }
                if (!state.mandatory) button(activity, R.string.updates_close) { dismiss() }
            }
            UpdatePhase.CURRENT, UpdatePhase.PAUSED -> button(activity, R.string.updates_close) { dismiss() }
            UpdatePhase.CHECKING -> if (!state.mandatory) button(activity, R.string.updates_close) { dismiss() }
            UpdatePhase.IDLE -> Unit
        }
        if (state.mandatory && state.phase != UpdatePhase.CHECKING) {
            button(activity, R.string.updates_recheck) { AppUpdates.check(activity, true) }
        }
        if (state.phase in setOf(UpdatePhase.AVAILABLE, UpdatePhase.ERROR, UpdatePhase.INSTALL_PERMISSION, UpdatePhase.READY, UpdatePhase.INSTALLER_OPENED)) {
            state.release?.apkUrl?.let { url ->
                button(activity, R.string.updates_download_browser) { openExternal(activity, url) }
            }
        }
        if (state.mandatory) button(activity, R.string.updates_support) { openExternal(activity, "https://t.me/ajikapd993") }
    }

    private fun createDialog(activity: Activity) {
        closeDialog()
        dialogOwner = WeakReference(activity)
        val context = UpdateTheme.context(activity)
        val palette = UpdateTheme.colors(activity)
        val body = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(activity, 24), dp(activity, 20), dp(activity, 24), dp(activity, 12))
        }
        title = TextView(context).apply {
            textSize = 21f
            setTextAppearance(com.google.android.material.R.style.TextAppearance_Material3_TitleLarge)
            setTextColor(palette.text)
            isAccessibilityHeading = true
        }.also { body.addView(it, matchWrap()) }
        message = TextView(context).apply {
            setTextColor(palette.text)
            textSize = 16f
            setPadding(0, dp(activity, 16), 0, dp(activity, 16))
            setTextIsSelectable(true)
        }.also { body.addView(it, matchWrap()) }
        progress = ProgressBar(context, null, android.R.attr.progressBarStyleHorizontal).apply {
            max = 100
            progressTintList = ColorStateList.valueOf(palette.accent)
            indeterminateTintList = ColorStateList.valueOf(palette.accent)
        }
            .also { body.addView(it, matchWrap()) }
        progressText = TextView(context).apply {
            setTextColor(palette.text)
            textSize = 16f
            accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        }.also { body.addView(it, matchWrap()) }
        controls = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
            .also { body.addView(it, matchWrap()) }
        val scroller = ScrollView(context).apply { isFillViewport = false; addView(body) }
        dialog = themedBuilder(activity).setView(scroller).create().also { window ->
            window.setOnCancelListener {
                if (!AppUpdates.snapshot.mandatory) {
                    manualSession = false
                    if (AppUpdates.snapshot.phase == UpdatePhase.AVAILABLE) AppUpdates.postpone()
                    else AppUpdates.continueOffline()
                }
            }
            window.show()
        }
    }

    private fun button(activity: Activity, label: Int, action: () -> Unit) {
        val style = if (controls?.childCount == 0) com.google.android.material.R.attr.materialButtonStyle
            else com.google.android.material.R.attr.materialButtonOutlinedStyle
        val palette = UpdateTheme.colors(activity)
        val primary = controls?.childCount == 0
        controls?.addView(MaterialButton(UpdateTheme.context(activity), null, style).apply {
            backgroundTintList = ColorStateList.valueOf(if (primary) palette.accent else Color.TRANSPARENT)
            setTextColor(if (primary) palette.onAccent else palette.text)
            if (!primary) strokeColor = ColorStateList.valueOf(palette.text)
            setText(label)
            isAllCaps = false
            minHeight = dp(activity, 48)
            minimumHeight = dp(activity, 48)
            maxLines = 4
            setOnClickListener { action() }
        }, matchWrap())
    }

    private fun openExternal(activity: Activity, url: String) {
        runCatching { activity.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }
            .onFailure { message?.setText(R.string.updates_browser_unavailable) }
    }

    private fun themedBuilder(activity: Activity): MaterialAlertDialogBuilder =
        MaterialAlertDialogBuilder(UpdateTheme.context(activity)).also { builder ->
            (builder.background as? MaterialShapeDrawable)?.fillColor = ColorStateList.valueOf(UpdateTheme.colors(activity).background)
        }

    private fun closeAbout() {
        aboutDialog?.dismiss()
        aboutDialog = null
        aboutOwner.clear()
    }

    private fun closeDialog() {
        if (restoring) return
        restoring = true
        dialog?.setOnCancelListener(null)
        dialog?.dismiss()
        dialog = null
        dialogOwner.clear()
        title = null; message = null; progress = null; progressText = null; controls = null
        renderedKey = null
        restoring = false
    }

    private fun dp(activity: Activity, value: Int) = (value * activity.resources.displayMetrics.density + .5f).toInt()
    private fun matchWrap() = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT)
    private fun size(bytes: Long): String = String.format(Locale.getDefault(), "%.1f МБ", bytes / 1048576.0)
}
