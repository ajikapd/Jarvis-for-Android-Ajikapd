package com.jarvis.core.platform

import android.content.Context
import android.media.AudioManager
import android.media.AudioRecordingConfiguration
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import org.json.JSONObject

/** Public, anonymized Android recording inventory. Never identifies an app or reads its audio.
 * Observes competing sessions even if Android silences THEM rather than Jarvis.
 */
class CaptureArbitration(
    context: Context,
    private val routing: MicRouting,
    private val suspendCapture: (Boolean) -> Unit,
    private val onYield: () -> Unit = {},
) {
    private val audio = requireNotNull(context.applicationContext.getSystemService(AudioManager::class.java))
    private val main = Handler(Looper.getMainLooper())
    private var active = false
    private var registered = false
    private var awaitingOwn = false
    private var open = false
    private var paused = false
    private var ownSession = 0
    private var lifecycle = 0L
    private var nativeGeneration = 0L
    private val retired = mutableSetOf<Int>()
    private var lastSnapshot = ""
    private val resume = Runnable { synchronized(this) { if (active) inspect("resume_check") } }
    private val poll = object : Runnable {
        override fun run() = synchronized(this@CaptureArbitration) {
            if (active) {
                inspect("inventory_poll")
                main.postDelayed(this, 750)
            }
        }
    }
    private val callback = object : AudioManager.AudioRecordingCallback() {
        override fun onRecordingConfigChanged(configs: List<AudioRecordingConfiguration>) {
            // Query a fresh snapshot: an old queued callback must not resurrect a stopped capture.
            synchronized(this@CaptureArbitration) { if (active) inspect("callback") }
        }
    }

    @Synchronized fun start() {
        if (active) return
        active = true
        lifecycle++
        awaitingOwn = true
        lastSnapshot = ""
        registered = runCatching { audio.registerAudioRecordingCallback(callback, main); true }
            .getOrElse { Log.w(TAG, "recording callback unavailable: ${it.javaClass.simpleName}"); false }
        // Do this BEFORE power(true): an already running recorder must win at startup.
        inspect("startup", startup = true)
        main.postDelayed(poll, 750)
    }

    @Synchronized fun stop() {
        active = false
        lifecycle++
        if (registered) runCatching { audio.unregisterAudioRecordingCallback(callback) }
        registered = false
        main.removeCallbacks(poll)
        main.removeCallbacks(resume)
        awaitingOwn = false
        open = false
        ownSession = 0
        // power(false) has already joined and closed the native capture. Clear only our gate.
        paused = false
        routing.suspendForRecording(false)
        suspendCapture(false)
    }

    fun captured(json: String) {
        val lifecycleAtDispatch = synchronized(this) { lifecycle }
        main.post {
            synchronized(this) {
                if (!active || lifecycle != lifecycleAtDispatch) return@post
                val e = runCatching { JSONObject(json) }.getOrNull() ?: return@post
                val generation = e.optLong("generation")
                if (generation < nativeGeneration) return@post
                nativeGeneration = generation
                open = e.optBoolean("open")
                if (open) {
                    if (ownSession > 0 && ownSession != e.optInt("session")) retired.add(ownSession)
                    ownSession = e.optInt("session")
                    retired.remove(ownSession)
                    awaitingOwn = false
                    if (ownSession <= 0) {
                        Log.w(TAG, "No public native session ID; automatic exclusion unavailable")
                        return@post
                    }
                } else {
                    if (ownSession > 0) retired.add(ownSession)
                    ownSession = 0
                    // A route reopen has a new session. Its Android callback can arrive
                    // before the native open event identifies it, just as at cold start.
                    if (!paused) awaitingOwn = true
                }
                inspect(if (open) "native_open" else "native_closed")
            }
        }
    }

    private fun inspect(reason: String, startup: Boolean = false) {
        val configs = runCatching { audio.activeRecordingConfigurations }.getOrElse {
            Log.w(TAG, "recording inventory unavailable: ${it.javaClass.simpleName}")
            return
        }
        val sessions = configs.map { it.clientAudioSessionId }.toSet()
        retired.retainAll(sessions)
        // The first callback can beat the native capture_state event onto the main looper.
        // The native event supplies its session immediately after opening, then rechecks.
        if (!startup && awaitingOwn && !paused) return
        if (open && ownSession <= 0) return // Unsupported session metadata: use explicit Stop/Start.
        val external = configs.filter { it.clientAudioSessionId != ownSession && it.clientAudioSessionId !in retired }
        val ownSilenced = configs.any { ownSession > 0 && it.clientAudioSessionId == ownSession && it.isClientSilenced }
        val snapshot = "sessions=${configs.size} external=${external.size} own_silenced=$ownSilenced native_open=$open"
        if (snapshot != lastSnapshot) {
            Log.i(TAG, "$snapshot reason=$reason mono_ms=${SystemClock.elapsedRealtime()}")
            lastSnapshot = snapshot
        }
        if (external.isNotEmpty() || ownSilenced) {
            main.removeCallbacks(resume)
            if (!paused) {
                paused = true
                awaitingOwn = false
                suspendCapture(true)
                routing.suspendForRecording(true)
                onYield()
                Log.i(TAG, "yield_requested reason=$reason external=${external.size}")
            }
        } else if (paused) {
            // Keep capture closed during a short gap (pause/cancel/restart). Revalidate the
            // public snapshot before reopening, including recorders silenced by the policy.
            if (reason == "resume_check" && !open) {
                paused = false
                awaitingOwn = true
                routing.suspendForRecording(false)
                suspendCapture(false)
                Log.i(TAG, "resume_wake_word mono_ms=${SystemClock.elapsedRealtime()}")
            } else if (!main.hasCallbacks(resume)) main.postDelayed(resume, 350)
        } else if (startup) {
            routing.suspendForRecording(false)
            suspendCapture(false)
        }
    }

    private companion object { const val TAG = "Jarvis.Capture" }
}
