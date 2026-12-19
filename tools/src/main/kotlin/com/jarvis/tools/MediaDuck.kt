package com.jarvis.tools

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.KeyEvent

/** Audio focus pauses media during a command without overwriting the user's media volume. */
object MediaDuck {
    private const val TAG = "Jarvis.Duck"
    private val main = Handler(Looper.getMainLooper())
    private var audio: AudioManager? = null
    private var state = MediaDuckLogic.State()
    private var focus: AudioFocusRequest? = null
    private var interaction = 0L
    private var lastAudibleVolume = -1
    private var communication = false
    private var communicationClosing = false
    private var routeGeneration = 0L
    private var idleAfterRoute = false
    private var communicationVolume = 0
    private var deferredVolume: Int? = null
    private val focusListener = AudioManager.OnAudioFocusChangeListener { change ->
        Log.d(TAG, "audio focus change=$change")
    }

    @Synchronized fun init(ctx: Context) {
        if (audio == null) audio = ctx.applicationContext.getSystemService(AudioManager::class.java)
    }

    @Synchronized fun onWake(ctx: Context) {
        init(ctx)
        interaction++ // Invalidate delayed pause callbacks from the previous command.
        if (!communication) deferredVolume = null
        state = MediaDuckLogic.onWake(state)
        idleAfterRoute = false
        requestFocus()
    }

    @Synchronized fun onSpeaking(ctx: Context) {
        init(ctx)
        if (!state.active) interaction++
        state = state.copy(active = true)
        idleAfterRoute = false
        requestFocus()
    }

    @Synchronized fun markPauseCommand(ctx: Context? = null) {
        ctx?.let(::init)
        interaction++
        state = state.copy(holdForPause = true)
        audio?.let(::dispatchMediaPause)
    }

    @Synchronized fun markPlayCommand() {
        interaction++
        state = state.copy(holdForPause = false)
    }

    /** Kept for callers which change volume themselves; there is no saved duck level to restore. */
    @Synchronized fun onUserVolumeChanged(ctx: Context) {
        init(ctx)
        deferredVolume = null
        audio?.getStreamVolume(AudioManager.STREAM_MUSIC)?.takeIf { it > 0 }?.let { lastAudibleVolume = it }
    }

    @Synchronized fun applyVolumeStep(ctx: Context, dir: Int, steps: Int): Int {
        init(ctx)
        val a = audio ?: return -1
        if (dir == AudioManager.ADJUST_MUTE) return applyVolumeSet(ctx, 0.0)
        if (dir == AudioManager.ADJUST_UNMUTE) return restoreMutedVolume(ctx)
        val delta = when (dir) {
            AudioManager.ADJUST_RAISE -> steps.coerceAtLeast(1)
            AudioManager.ADJUST_LOWER -> -steps.coerceAtLeast(1)
            else -> throw IllegalArgumentException("Unknown volume direction")
        }
        val current = currentVolume(a)
        return setVolume(a, MediaDuckLogic.applyStep(current, a.getStreamMaxVolume(AudioManager.STREAM_MUSIC), delta))
    }

    @Synchronized fun applyVolumeSet(ctx: Context, percent: Double): Int {
        init(ctx)
        val a = audio ?: return -1
        return setVolume(a, MediaDuckLogic.applySet(percent, a.getStreamMaxVolume(AudioManager.STREAM_MUSIC)))
    }

    @Synchronized fun restoreMutedVolume(ctx: Context): Int {
        init(ctx)
        val a = audio ?: return -1
        val max = a.getStreamMaxVolume(AudioManager.STREAM_MUSIC)
        val current = currentVolume(a)
        val target = if (current > 0) current else lastAudibleVolume.takeIf { it > 0 } ?: (max / 2).coerceAtLeast(1)
        return setVolume(a, target.coerceIn(0, max))
    }

    private fun currentVolume(a: AudioManager): Int =
        deferredVolume ?: if (communication) communicationVolume else a.getStreamVolume(AudioManager.STREAM_MUSIC)

    private fun setVolume(a: AudioManager, target: Int): Int {
        val before = currentVolume(a)
        if (before > 0) lastAudibleVolume = before
        if (target > 0) lastAudibleVolume = target
        if (communication || communicationClosing) {
            // HFP has a different volume route. Commit once the media route is back.
            deferredVolume = target
            Log.i(TAG, "media volume deferred until HFP disconnect: $target")
            return target
        }
        deferredVolume = null
        a.setStreamVolume(AudioManager.STREAM_MUSIC, target, AudioManager.FLAG_SHOW_UI)
        return a.getStreamVolume(AudioManager.STREAM_MUSIC)
    }

    @Synchronized fun beginCommunication(ctx: Context) {
        init(ctx)
        if (communication) return
        routeGeneration++
        communicationClosing = false
        communication = true
        communicationVolume = audio?.getStreamVolume(AudioManager.STREAM_MUSIC) ?: 0
        deferredVolume = null
    }

    @Synchronized fun endCommunication() {
        if (!communication) return
        communication = false
        communicationClosing = true
        val ticket = ++routeGeneration
        val baseline = communicationVolume
        val until = SystemClock.elapsedRealtime() + 3_000
        main.postDelayed(object : Runnable {
            override fun run() = synchronized(this@MediaDuck) {
                if (ticket != routeGeneration || communication) return@synchronized
                val a = audio ?: return@synchronized
                @Suppress("DEPRECATION")
                val sco = a.isBluetoothScoOn
                val routeBusy = sco || a.mode == AudioManager.MODE_IN_COMMUNICATION
                if (routeBusy && SystemClock.elapsedRealtime() < until) {
                    main.postDelayed(this, 40)
                    return@synchronized
                }
                val target = deferredVolume
                if (target != null && !routeBusy && a.mode != AudioManager.MODE_IN_CALL) {
                    deferredVolume = null
                    // A newer manual adjustment on the media route takes precedence.
                    if (a.getStreamVolume(AudioManager.STREAM_MUSIC) == baseline) runCatching {
                        a.setStreamVolume(AudioManager.STREAM_MUSIC, target.coerceIn(0, a.getStreamMaxVolume(AudioManager.STREAM_MUSIC)), AudioManager.FLAG_SHOW_UI)
                    }.onFailure { Log.w(TAG, "media volume after HFP", it) }
                } else if (target != null) {
                    deferredVolume = null
                    Log.w(TAG, "media route did not return; deferred volume cancelled")
                }
                communicationClosing = false
                if (idleAfterRoute) {
                    idleAfterRoute = false
                    finishIdle(a)
                }
            }
        }, 120)
    }

    @Synchronized fun onAssistantIdle(ctx: Context) {
        init(ctx)
        val a = audio ?: return
        if (communication || communicationClosing) {
            idleAfterRoute = true
            return
        }
        finishIdle(a)
    }

    private fun finishIdle(a: AudioManager) {
        val plan = MediaDuckLogic.onIdle(state)
        state = plan.state
        if (plan.hadPauseHold) dispatchMediaPause(a)
        focus?.let { runCatching { a.abandonAudioFocusRequest(it) } }
        focus = null // Always release focus, even if no media was active on wake.
        if (plan.hadPauseHold) {
            dispatchMediaPause(a)
            val ticket = interaction
            for (delay in longArrayOf(120, 400)) main.postDelayed({
                synchronized(this) {
                    if (interaction == ticket && !state.active) dispatchMediaPause(a)
                }
            }, delay)
        }
        Log.i(TAG, "audio session idle; media volume unchanged")
    }

    private fun requestFocus() {
        val a = audio ?: return
        if (focus != null) return
        val request = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_EXCLUSIVE)
            .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANT)
                .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
            .setOnAudioFocusChangeListener(focusListener, main)
            .setAcceptsDelayedFocusGain(false)
            .build()
        runCatching {
            val result = a.requestAudioFocus(request)
            if (result == AudioManager.AUDIOFOCUS_REQUEST_GRANTED) focus = request
            Log.i(TAG, "focus request(EXCLUSIVE) result=$result; media volume unchanged")
        }.onFailure { Log.w(TAG, "audio focus", it) }
    }

    private fun dispatchMediaPause(a: AudioManager) {
        val time = SystemClock.uptimeMillis()
        runCatching {
            a.dispatchMediaKeyEvent(KeyEvent(time, time, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_MEDIA_PAUSE, 0))
            a.dispatchMediaKeyEvent(KeyEvent(time, time, KeyEvent.ACTION_UP, KeyEvent.KEYCODE_MEDIA_PAUSE, 0))
        }.onFailure { Log.w(TAG, "MEDIA_PAUSE", it) }
    }

    @Synchronized fun debugState(ctx: Context): String {
        init(ctx)
        val a = audio ?: return "focus=false am=null"
        return "focus=${focus != null} active=${state.active} holdPause=${state.holdForPause} deferred=$deferredVolume cur=${a.getStreamVolume(AudioManager.STREAM_MUSIC)}/${a.getStreamMaxVolume(AudioManager.STREAM_MUSIC)}"
    }

    @Synchronized internal fun resetForTests() {
        audio?.let { a -> focus?.let { a.abandonAudioFocusRequest(it) } }
        interaction++
        routeGeneration++
        audio = null
        focus = null
        state = MediaDuckLogic.State()
        communication = false
        communicationClosing = false
        idleAfterRoute = false
        deferredVolume = null
        lastAudibleVolume = -1
    }
}
