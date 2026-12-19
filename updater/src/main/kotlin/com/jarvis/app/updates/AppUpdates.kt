package com.jarvis.app.updates

import android.app.Activity
import android.app.Application
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import androidx.core.content.FileProvider
import java.io.File
import java.util.concurrent.CopyOnWriteArraySet
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/** State belongs to the application, never to an Activity or voice service. */
object AppUpdates {
    private lateinit var app: Application
    private val main = Handler(Looper.getMainLooper())
    private val worker = Executors.newSingleThreadExecutor()
    private val checking = AtomicBoolean(false)
    private val listeners = CopyOnWriteArraySet<(UpdateSnapshot) -> Unit>()
    @Volatile var snapshot = UpdateSnapshot(); private set
    @Volatile private var confirmedAt: Long? = null
    @Volatile private var lastCheck: Long? = null
    @Volatile private var downloaded: UpdateRelease? = null
    @Volatile internal var downloading = false
    private val prefs get() = app.getSharedPreferences("jarvis_apk_updates", 0)
    internal val directory get() = File(app.filesDir, "updates").apply { mkdirs() }
    internal val apkFile get() = File(directory, "candidate.apk")
    private val hosts get() = BuildConfig.UPDATES_HOSTS.split(',').filter { it.isNotBlank() }.toSet()
    private val http get() = UpdateHttp(hosts)

    fun install(application: Application) {
        if (::app.isInitialized) return
        app = application
        worker.execute {
            val installed = app.packageManager.getPackageInfo(app.packageName, 0).longVersionCode
            if (prefs.getLong("installed_build", -1) != installed) {
                directory.listFiles()?.forEach { it.delete() }
                prefs.edit().clear().putLong("installed_build", installed).apply()
            } else {
                runCatching {
                    val raw = prefs.getString("candidate_manifest", null) ?: return@runCatching
                    val r = parse(raw)
                    if (apkFile.exists()) {
                        ApkVerifier.verify(app, apkFile, r)
                        downloaded = r
                        emit(UpdateSnapshot(UpdatePhase.READY, r, "Обновление скачано"))
                    }
                }.onFailure { apkFile.delete(); prefs.edit().remove("candidate_manifest").apply() }
                if (File(directory, "download.part").exists()) {
                    File(directory, "download.part").delete()
                    if (downloaded == null) emit(UpdateSnapshot(UpdatePhase.ERROR, message = "Загрузка была прервана. Проверьте обновления и начните её снова."))
                }
            }
        }
    }
    fun addListener(listener: (UpdateSnapshot) -> Unit) { listeners.add(listener); main.post { listener(snapshot) } }
    fun removeListener(listener: (UpdateSnapshot) -> Unit) { listeners.remove(listener) }
    internal fun emit(value: UpdateSnapshot) {
        main.post {
            snapshot = value.copy(mandatory = mandatory())
            listeners.forEach { it(snapshot) }
        }
    }
    private fun mandatory() = UpdatePolicy.mandatoryFresh(confirmedAt, SystemClock.elapsedRealtime())
    private fun currentBuild() = app.packageManager.getPackageInfo(app.packageName, 0).longVersionCode
    private fun parse(raw: String) = UpdateManifest.parse(raw, BuildConfig.UPDATES_EDITION, app.packageName, BuildConfig.UPDATES_CHANNEL, hosts)
    private fun fetch(): Pair<UpdateRelease, String> = try {
        check(BuildConfig.UPDATES_URL.isNotBlank()) { "Канал обновлений ещё не настроен" }
        val deadline = SystemClock.elapsedRealtime() + 15_000
        val raw = http.manifest(BuildConfig.UPDATES_URL, deadline)
        val r = parse(raw)
        val decision = UpdatePolicy.decide(r, currentBuild(), Build.VERSION.SDK_INT, Build.SUPPORTED_ABIS.toList())
        if (decision == UpdateDecision.OPTIONAL || decision == UpdateDecision.MANDATORY) http.available(r, deadline)
        r to raw
    } catch (e: Exception) {
        confirmedAt = null
        throw e
    }
    fun check(activity: Activity, manual: Boolean = true) {
        if (!::app.isInitialized) install(activity.application)
        val now = SystemClock.elapsedRealtime()
        val interval = if (mandatory()) UpdatePolicy.BLOCK_TTL_MS else UpdatePolicy.CHECK_INTERVAL_MS
        if (!manual && lastCheck?.let { now >= it && now - it < interval } == true) return
        if (!checking.compareAndSet(false, true)) return
        if (!downloading && (manual || snapshot.phase == UpdatePhase.IDLE))
            emit(snapshot.copy(phase = UpdatePhase.CHECKING, message = "Проверяем обновления…"))
        worker.execute {
            try {
                val (r, _) = fetch()
                lastCheck = SystemClock.elapsedRealtime()
                applyRelease(r, manual)
            } catch (e: Exception) {
                confirmedAt = null
                // No network failure is allowed to create or retain a mandatory gate.
                if (!downloading) emit(UpdateSnapshot(UpdatePhase.ERROR, downloaded, "Не удалось проверить обновления. ${safeMessage(e)}"))
                else emit(snapshot.copy(message = "Проверка обновлений недоступна; загрузка продолжается", mandatory = false))
                // Retry automatic checks after a short cooldown instead of six hours.
                lastCheck = SystemClock.elapsedRealtime() - UpdatePolicy.CHECK_INTERVAL_MS + 60_000
            } finally { checking.set(false) }
        }
    }
    private fun applyRelease(r: UpdateRelease, manual: Boolean) {
        val decision = UpdatePolicy.decide(r, currentBuild(), Build.VERSION.SDK_INT, Build.SUPPORTED_ABIS.toList())
        confirmedAt = if (decision == UpdateDecision.MANDATORY) SystemClock.elapsedRealtime() else null
        if (confirmedAt != null) {
            main.postDelayed({
                if (!mandatory()) emit(snapshot.copy(mandatory = false, message = "Не удалось подтвердить обязательность. Можно продолжить работу."))
            }, UpdatePolicy.BLOCK_TTL_MS + 1)
        }
        if (downloading) {
            if (!r.enabled || snapshot.release?.sameArtifact(r) == false) {
                cancelDownload()
                downloaded = null
                apkFile.delete()
                emit(UpdateSnapshot(UpdatePhase.ERROR, r, "Выпуск отозван или изменён. Проверьте обновления снова."))
            } else emit(snapshot.copy(release = r))
            return
        }
        val ready = downloaded?.takeIf { it.sameArtifact(r) && r.enabled && apkFile.exists() }
        if (downloaded != null && ready == null) {
            downloaded = null
            apkFile.delete()
            prefs.edit().remove("candidate_manifest").apply()
        }
        val deferred = !manual && UpdatePolicy.postponed(r, currentBuild(), prefs.getLong("deferred_build", -1),
            prefs.getLong("deferred_at", -1), System.currentTimeMillis())
        val phase = when (decision) {
            UpdateDecision.PAUSED -> UpdatePhase.PAUSED
            UpdateDecision.CURRENT -> UpdatePhase.CURRENT
            UpdateDecision.INCOMPATIBLE -> UpdatePhase.ERROR
            else -> if (deferred) UpdatePhase.IDLE else if (ready != null) UpdatePhase.READY else UpdatePhase.AVAILABLE
        }
        emit(UpdateSnapshot(phase, r, when (decision) {
            UpdateDecision.PAUSED -> "Обновления временно приостановлены"
            UpdateDecision.CURRENT -> "У вас последняя версия"
            UpdateDecision.INCOMPATIBLE -> "Новая версия пока не поддерживает это устройство. Можно продолжить работу."
            else -> "Доступна версия ${r.versionName}"
        }))
    }
    fun postpone() {
        if (mandatory()) return
        snapshot.release?.let { prefs.edit().putLong("deferred_build", it.build).putLong("deferred_at", System.currentTimeMillis()).apply() }
        emit(snapshot.copy(phase = UpdatePhase.IDLE))
    }
    fun continueOffline() { if (!mandatory()) emit(snapshot.copy(phase = UpdatePhase.IDLE)) }
    fun download(activity: Activity, release: UpdateRelease) {
        if (!release.enabled || downloading || checking.get()) return
        // The service rechecks the manifest before starting a transfer.
        UpdateDownloadService.prepare()
        downloading = true
        emit(UpdateSnapshot(UpdatePhase.DOWNLOADING, release, "Подготовка загрузки…", totalBytes = release.sizeBytes))
        runCatching { activity.startForegroundService(Intent(activity, UpdateDownloadService::class.java)) }
            .onFailure { downloading = false; emit(UpdateSnapshot(UpdatePhase.ERROR, release, "Не удалось начать загрузку")) }
    }
    fun cancelDownload() { UpdateDownloadService.cancel(); /* worker publishes final cancellation state */ }
    internal fun performDownload(service: UpdateDownloadService) {
        var r = snapshot.release
        try {
            val (fresh, _) = fetch()
            check(r != null && fresh.enabled && fresh.sameArtifact(r)) { "Выпуск отозван или изменён" }
            r = fresh
            val file = service.transfer(http, fresh, directory)
            ApkVerifier.verify(app, file, fresh)
            service.ensureNotCancelled()
            val (after, afterRaw) = fetch()
            check(after.enabled && fresh.sameArtifact(after)) { "Выпуск отозван или изменён" }
            service.ensureNotCancelled()
            if (apkFile.exists()) check(apkFile.delete()) { "Не удалось заменить старую загрузку" }
            check(file.renameTo(apkFile)) { "Не удалось сохранить APK" }
            downloaded = after
            prefs.edit().putString("candidate_manifest", afterRaw).apply()
            emit(UpdateSnapshot(UpdatePhase.READY, after, "Обновление скачано"))
        } catch (e: Exception) {
            File(directory, "download.part").delete()
            emit(UpdateSnapshot(UpdatePhase.ERROR, r, safeMessage(e)))
        } finally { downloading = false }
    }
    fun installDownloaded(activity: Activity) {
        val r = downloaded ?: run { emit(UpdateSnapshot(UpdatePhase.ERROR, snapshot.release, "Сначала скачайте обновление")); return }
        if (!checking.compareAndSet(false, true)) return
        val owner = java.lang.ref.WeakReference(activity)
        emit(UpdateSnapshot(UpdatePhase.CHECKING, r, "Проверяем APK перед установкой…"))
        worker.execute {
            try {
                val (fresh, _) = fetch()
                check(fresh.enabled && r.sameArtifact(fresh)) { "Выпуск отозван или изменён" }
                ApkVerifier.verify(app, apkFile, fresh)
                main.post {
                    val a = owner.get()
                    if (a == null || a.isFinishing || a.isDestroyed) {
                        emit(UpdateSnapshot(UpdatePhase.READY, fresh, "Обновление скачано")); return@post
                    }
                    if (!app.packageManager.canRequestPackageInstalls()) {
                        emit(UpdateSnapshot(UpdatePhase.INSTALL_PERMISSION, fresh, "Разрешите установку для этого приложения в настройках Android"))
                        return@post
                    }
                    val uri = FileProvider.getUriForFile(app, "${app.packageName}.updates.files", apkFile)
                    val intent = Intent(Intent.ACTION_VIEW).setDataAndType(uri, "application/vnd.android.package-archive")
                        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                    runCatching { a.startActivity(intent) }
                        .onSuccess { emit(UpdateSnapshot(UpdatePhase.INSTALLER_OPENED, fresh, "Подтвердите установку в системном установщике Android")) }
                        .onFailure { emit(UpdateSnapshot(UpdatePhase.ERROR, fresh, "Установка запрещена или установщик недоступен")) }
                }
            } catch (e: Exception) {
                confirmedAt = null
                emit(UpdateSnapshot(UpdatePhase.ERROR, r, "Не удалось подтвердить обновление перед установкой. ${safeMessage(e)}"))
            } finally { checking.set(false) }
        }
    }
    private fun safeMessage(e: Exception): String = when (e) {
        is java.net.UnknownHostException, is java.net.SocketTimeoutException -> "Проверьте подключение к интернету и повторите."
        is java.io.InterruptedIOException -> "Загрузка отменена."
        is IllegalStateException, is IllegalArgumentException -> e.message ?: "Некорректное обновление"
        else -> "Не удалось выполнить операцию. Проверьте сеть и свободное место, затем повторите."
    }
}
