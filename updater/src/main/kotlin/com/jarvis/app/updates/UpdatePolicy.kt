package com.jarvis.app.updates

import java.net.URI

/** Pure release rules, shared verbatim by Free and Pro. No app data or secrets. */
data class UpdateRelease(
    val build: Long, val minBuild: Long, val versionName: String,
    val apkUrl: String, val sha256: String, val sizeBytes: Long, val notes: String,
    val edition: String, val applicationId: String, val channel: String,
    val enabled: Boolean, val minSdk: Int, val abis: List<String>,
) {
    fun sameArtifact(other: UpdateRelease) = edition == other.edition &&
        applicationId == other.applicationId && channel == other.channel &&
        build == other.build && apkUrl == other.apkUrl && sha256 == other.sha256 &&
        sizeBytes == other.sizeBytes
}

enum class UpdatePhase { IDLE, CHECKING, CURRENT, AVAILABLE, PAUSED, DOWNLOADING, READY, ERROR, INSTALL_PERMISSION, INSTALLER_OPENED }
data class UpdateSnapshot(
    val phase: UpdatePhase = UpdatePhase.IDLE, val release: UpdateRelease? = null,
    val message: String = "", val downloadedBytes: Long = 0, val totalBytes: Long = 0,
    val mandatory: Boolean = false,
)
enum class UpdateDecision { CURRENT, OPTIONAL, MANDATORY, PAUSED, INCOMPATIBLE }

object UpdatePolicy {
    const val BLOCK_TTL_MS = 5 * 60 * 1000L
    const val CHECK_INTERVAL_MS = 6 * 60 * 60 * 1000L
    const val POSTPONE_MS = 24 * 60 * 60 * 1000L
    fun allowedUrl(value: String, hosts: Set<String>): Boolean = runCatching {
        val u = URI(value)
        u.scheme == "https" && u.host?.lowercase() in hosts &&
            (u.port == -1 || u.port == 443) && u.userInfo == null && u.fragment == null
    }.getOrDefault(false)

    fun decide(r: UpdateRelease, current: Long, sdk: Int, abis: List<String>): UpdateDecision = when {
        !r.enabled -> UpdateDecision.PAUSED
        current >= r.build -> UpdateDecision.CURRENT
        sdk < r.minSdk || abis.none { it in r.abis } -> UpdateDecision.INCOMPATIBLE
        current < r.minBuild -> UpdateDecision.MANDATORY
        else -> UpdateDecision.OPTIONAL
    }
    fun postponed(r: UpdateRelease, current: Long, savedBuild: Long, savedAt: Long, now: Long) =
        current >= r.minBuild && r.build == savedBuild && now >= savedAt && now - savedAt < POSTPONE_MS

    fun mandatoryFresh(confirmedAt: Long?, now: Long): Boolean =
        confirmedAt != null && now >= confirmedAt && now - confirmedAt < BLOCK_TTL_MS
}
