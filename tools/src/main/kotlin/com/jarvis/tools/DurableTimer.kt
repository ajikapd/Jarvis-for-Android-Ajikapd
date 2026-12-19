package com.jarvis.tools

import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.media.AudioAttributes
import android.media.Ringtone
import android.media.RingtoneManager
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.provider.Settings
import com.jarvis.core.routines.TimerSchedule
import org.json.JSONObject
import java.util.UUID

/** Один системный таймер Free. Токен отличает актуальный сигнал от отменённых и перенесённых. */
object DurableTimer {
    private val lock = Any()
    private fun prefs(c: Context) = c.getSharedPreferences("jarvis_durable_timer", Context.MODE_PRIVATE)
    private fun boot(c: Context) = Settings.Global.getInt(c.contentResolver, Settings.Global.BOOT_COUNT, -1)
    private fun read(c: Context): TimerSchedule? = prefs(c).getString("state", null)?.let {
        runCatching { JSONObject(it).run { TimerSchedule(getString("id"), getLong("start"), getLong("elapsed"), getLong("wall"), getInt("boot"), optBoolean("fired")) } }.getOrNull()
    }
    private fun save(c: Context, s: TimerSchedule?): Boolean = prefs(c).edit().apply {
        if (s == null) remove("state") else putString("state", JSONObject().put("id", s.id).put("start", s.started)
            .put("elapsed", s.endElapsed).put("wall", s.endWall).put("boot", s.boot).put("fired", s.fired).toString())
    }.commit()
    private fun pending(c: Context, id: String): PendingIntent = PendingIntent.getBroadcast(c, 0,
        Intent(c, TimerSignalReceiver::class.java).setAction("com.jarvis.TIMER_SIGNAL").setData(Uri.parse("jarvis-timer:$id")).putExtra("token", id),
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)

    private fun arm(c: Context, s: TimerSchedule) {
        val alarms = c.getSystemService(AlarmManager::class.java)
        check(Build.VERSION.SDK_INT < 31 || alarms.canScheduleExactAlarms()) { "Разрешите точные будильники Jarvis в настройках Android." }
        if (s.boot == boot(c)) alarms.setExactAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, s.endElapsed, pending(c, s.id))
        else alarms.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, s.endWall.coerceAtLeast(System.currentTimeMillis() + 100), pending(c, s.id))
    }

    fun change(c: Context, action: String?, seconds: Long): TimerSchedule = synchronized(lock) {
        val elapsed = SystemClock.elapsedRealtime()
        val wall = System.currentTimeMillis()
        val old = read(c)
        val currentBoot = boot(c)
        val ms = Math.multiplyExact(seconds, 1000)
        val changed = when (action) {
            "add" -> (old ?: error("Таймер не запущен.")).add(ms, elapsed, wall, currentBoot)
            "correct" -> (old ?: error("Таймер не запущен.")).correct(ms, elapsed, wall, currentBoot)
            else -> { require(ms in 1..86_400_000L) { "Таймер: от секунды до 24 часов." }; TimerSchedule("", elapsed, elapsed + ms, wall + ms, currentBoot) }
        }.copy(id = UUID.randomUUID().toString(), fired = false)
        arm(c, changed)
        if (!save(c, changed)) { c.getSystemService(AlarmManager::class.java).cancel(pending(c, changed.id)); error("Не удалось сохранить таймер.") }
        old?.let { c.getSystemService(AlarmManager::class.java).cancel(pending(c, it.id)) }
        c.stopService(Intent(c, TimerSignalService::class.java))
        changed
    }
    fun remaining(c: Context): Long = synchronized(lock) { read(c)?.remaining(SystemClock.elapsedRealtime(), System.currentTimeMillis(), boot(c)) ?: 0 }
    fun active(c: Context): TimerSchedule? = synchronized(lock) { read(c)?.takeIf { !it.fired && it.remaining(SystemClock.elapsedRealtime(), System.currentTimeMillis(), boot(c)) > 0 } }
    fun cancel(c: Context): Boolean = synchronized(lock) {
        val old = read(c)
        check(save(c, null)) { "Не удалось отменить таймер." }
        old?.let { c.getSystemService(AlarmManager::class.java).cancel(pending(c, it.id)) }
        c.stopService(Intent(c, TimerSignalService::class.java))
        c.getSystemService(NotificationManager::class.java).cancel(8012)
        old != null && !old.fired
    }
    fun rearm(c: Context) = synchronized(lock) { read(c)?.takeIf { !it.fired }?.let { arm(c, it) }; Unit }
    fun claim(c: Context, token: String): Boolean = synchronized(lock) {
        val s = read(c) ?: return@synchronized false
        if (s.id != token || s.fired) return@synchronized false
        if (s.remaining(SystemClock.elapsedRealtime(), System.currentTimeMillis(), boot(c)) > 0) { arm(c, s); return@synchronized false }
        save(c, s.copy(fired = true))
    }
    fun validSignal(c: Context, token: String): Boolean = synchronized(lock) { read(c)?.let { it.id == token && it.fired } == true }
}

class TimerSignalReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action in setOf(Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED)) {
            runCatching { DurableTimer.rearm(context) }; return
        }
        val token = intent.getStringExtra("token") ?: return
        if (!DurableTimer.claim(context, token)) return
        runCatching { context.startForegroundService(Intent(context, TimerSignalService::class.java).putExtra("token", token)) }
            .onFailure { TimerSignalService.fallback(context) }
    }
}

class TimerSignalService : Service() {
    private var ringtone: Ringtone? = null
    private var wake: PowerManager.WakeLock? = null
    private val handler = Handler(Looper.getMainLooper())
    override fun onBind(intent: Intent?): IBinder? = null
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val token = intent?.getStringExtra("token").orEmpty()
        startForeground(8012, notification(this, false))
        if (!DurableTimer.validSignal(this, token)) { stopSelf(); return START_NOT_STICKY }
        ringtone?.stop()
        wake = getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "Jarvis:TimerSignal").apply { acquire(12_000) }
        val uri = RingtoneManager.getDefaultUri(RingtoneManager.TYPE_ALARM)
        ringtone = RingtoneManager.getRingtone(this, uri)?.apply {
            audioAttributes = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ALARM).setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build()
            play()
        }
        handler.postDelayed({ stopSelf() }, 8000)
        return START_NOT_STICKY
    }
    override fun onDestroy() {
        handler.removeCallbacksAndMessages(null)
        ringtone?.stop()
        if (wake?.isHeld == true) wake?.release()
        stopForeground(STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }
    companion object {
        private fun notification(c: Context, sound: Boolean): Notification {
            val id = if (sound) "jarvis_timer_fallback" else "jarvis_timer_signal"
            c.getSystemService(NotificationManager::class.java).createNotificationChannel(NotificationChannel(id, "Таймер Jarvis", NotificationManager.IMPORTANCE_HIGH).apply { if (!sound) setSound(null, null) })
            return Notification.Builder(c, id).setSmallIcon(android.R.drawable.ic_lock_idle_alarm).setContentTitle("Таймер завершён")
                .setContentText("Время вышло").setCategory(Notification.CATEGORY_ALARM).setAutoCancel(true).build()
        }
        fun fallback(c: Context) { c.getSystemService(NotificationManager::class.java).notify(8012, notification(c, true)) }
    }
}
