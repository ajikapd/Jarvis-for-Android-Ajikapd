package com.jarvis.app.updates

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import android.os.SystemClock
import java.io.File
import java.io.IOException
import java.io.InterruptedIOException
import java.net.HttpURLConnection
import java.util.concurrent.atomic.AtomicBoolean

/** User-started foreground transfer, independent of screen rotation. */
class UpdateDownloadService : Service() {
    private var running = false
    companion object {
        private val cancelled = AtomicBoolean(false)
        @Volatile private var connection: HttpURLConnection? = null
        fun prepare() { cancelled.set(false) }
        fun cancel() { cancelled.set(true); connection?.disconnect() }
    }
    override fun onBind(intent: Intent?): IBinder? = null
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (running) return START_NOT_STICKY
        running = true
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(NotificationChannel("apk_updates", "Загрузка обновлений", NotificationManager.IMPORTANCE_LOW))
        val notification = Notification.Builder(this, "apk_updates")
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setContentTitle("Скачиваем обновление приложения")
            .setContentText("Прогресс и отмена доступны в приложении")
            .setOngoing(true).build()
        if (android.os.Build.VERSION.SDK_INT >= 29)
            startForeground(7811, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        else startForeground(7811, notification)
        Thread({
            try { AppUpdates.performDownload(this) }
            finally { running = false; connection = null; stopForeground(STOP_FOREGROUND_REMOVE); stopSelf(startId) }
        }, "apk-update-transfer").start()
        // If Android kills the process, retain the explicit interrupted-download state on next launch.
        return START_NOT_STICKY
    }
    internal fun ensureNotCancelled() { if (cancelled.get()) throw InterruptedIOException("Загрузка отменена") }
    internal fun transfer(http: UpdateHttp, r: UpdateRelease, dir: File): File {
        val file = File(dir, "download.part")
        file.delete()
        if (dir.usableSpace < r.sizeBytes + 64 * 1024 * 1024L) throw IllegalStateException("Недостаточно свободного места для APK")
        val deadline = SystemClock.elapsedRealtime() + 2 * 60 * 60 * 1000L
        val c = http.open(r.apkUrl, deadline)
        connection = c
        try {
            if (c.responseCode != 200) throw IOException("APK недоступен")
            if (c.contentLengthLong >= 0 && c.contentLengthLong != r.sizeBytes) throw IllegalStateException("Размер APK не соответствует конфигурации")
            c.readTimeout = 15_000
            var total = 0L
            var emittedAt = 0L
            c.inputStream.use { input -> file.outputStream().use { output ->
                val buffer = ByteArray(128 * 1024)
                while (true) {
                    if (cancelled.get()) throw InterruptedIOException("Загрузка отменена")
                    if (SystemClock.elapsedRealtime() >= deadline) throw IOException("Превышено время загрузки")
                    val n = input.read(buffer)
                    if (n < 0) break
                    total += n
                    if (total > r.sizeBytes) throw IllegalStateException("Получен файл неверного размера")
                    output.write(buffer, 0, n)
                    val now = SystemClock.elapsedRealtime()
                    if (now - emittedAt >= 250) {
                        AppUpdates.emit(UpdateSnapshot(UpdatePhase.DOWNLOADING, r, "Скачиваем обновление…", total, r.sizeBytes))
                        emittedAt = now
                    }
                }
                output.fd.sync()
            } }
            if (cancelled.get()) throw InterruptedIOException("Загрузка отменена")
            if (total != r.sizeBytes) throw IllegalStateException("Загрузка не завершена: файл неполный")
            return file
        } catch (e: Exception) {
            if (cancelled.get()) throw InterruptedIOException("Загрузка отменена")
            throw e
        } finally { http.close(c); connection = null }
    }
    override fun onDestroy() { if (running && AppUpdates.downloading) cancel(); super.onDestroy() }
}
