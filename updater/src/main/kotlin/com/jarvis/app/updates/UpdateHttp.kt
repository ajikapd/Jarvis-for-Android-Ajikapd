package com.jarvis.app.updates

import android.os.SystemClock
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL

/** Redirects never escape the build-time HTTPS allowlist; every operation has a total deadline. */
internal class UpdateHttp(private val hosts: Set<String>) {
    companion object {
        private val deadlines = java.util.concurrent.Executors.newSingleThreadScheduledExecutor { r ->
            Thread(r, "update-http-deadlines").apply { isDaemon = true }
        }
        private val timers = java.util.concurrent.ConcurrentHashMap<HttpURLConnection, java.util.concurrent.ScheduledFuture<*>>()
    }
    fun close(c: HttpURLConnection) { timers.remove(c)?.cancel(false); c.disconnect() }

    fun open(value: String, deadline: Long, method: String = "GET"): HttpURLConnection {
        var next = value
        repeat(6) {
            if (!UpdatePolicy.allowedUrl(next, hosts)) throw IOException("Недопустимый адрес загрузки")
            val left = (deadline - SystemClock.elapsedRealtime()).coerceAtMost(10_000).toInt()
            if (left <= 0) throw IOException("Превышено время ожидания")
            val c = URL(next).openConnection() as HttpURLConnection
            try {
                timers[c] = deadlines.schedule({ c.disconnect() },
                    (deadline - SystemClock.elapsedRealtime()).coerceAtLeast(1), java.util.concurrent.TimeUnit.MILLISECONDS)
                c.instanceFollowRedirects = false
                c.connectTimeout = left
                c.readTimeout = left
                c.useCaches = false
                c.requestMethod = method
                c.setRequestProperty("Cache-Control", "no-cache, max-age=0")
                c.setRequestProperty("Accept-Encoding", "identity")
                val code = c.responseCode
                if (code in listOf(301, 302, 303, 307, 308)) {
                    val location = c.getHeaderField("Location") ?: throw IOException("Не указан адрес перенаправления")
                    next = URL(URL(next), location).toString()
                    close(c)
                } else return c
            } catch (e: Exception) { close(c); throw e }
        }
        throw IOException("Слишком много перенаправлений")
    }
    fun manifest(url: String, deadline: Long): String {
        val c = open(url, deadline)
        try {
            if (c.responseCode != 200) throw IOException("Сервер обновлений недоступен")
            if (c.contentLengthLong > 65_536) throw IOException("Конфигурация слишком большая")
            return c.inputStream.use { input ->
                val out = java.io.ByteArrayOutputStream()
                val buf = ByteArray(4096)
                while (true) {
                    if (SystemClock.elapsedRealtime() >= deadline) throw IOException("Превышено время ожидания")
                    c.readTimeout = (deadline - SystemClock.elapsedRealtime()).coerceIn(1, 10_000).toInt()
                    val n = input.read(buf)
                    if (n < 0) break
                    out.write(buf, 0, n)
                    if (out.size() > 65_536) throw IOException("Конфигурация слишком большая")
                }
                out.toString("UTF-8")
            }
        } finally { close(c) }
    }
    fun available(release: UpdateRelease, deadline: Long) {
        var c = open(release.apkUrl, deadline, "HEAD")
        try {
            if (c.responseCode == 405 || c.responseCode == 501) {
                close(c)
                c = open(release.apkUrl, deadline)
            }
            if (c.responseCode !in 200..299) throw IOException("APK пока недоступен")
            if (c.contentLengthLong > 0 && c.contentLengthLong != release.sizeBytes)
                throw IOException("Размер APK не соответствует конфигурации")
        } finally { close(c) }
    }
}
