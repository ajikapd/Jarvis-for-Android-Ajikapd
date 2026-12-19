package com.jarvis.app.updates

import android.content.Context
import android.content.pm.PackageManager
import java.io.File
import java.security.MessageDigest
import java.util.zip.ZipFile

internal object ApkVerifier {
    @Suppress("DEPRECATION")
    fun verify(context: Context, file: File, release: UpdateRelease) {
        require(file.length() == release.sizeBytes) { "Размер скачанного файла не совпадает" }
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().use { input ->
            val buffer = ByteArray(128 * 1024)
            while (true) { val n = input.read(buffer); if (n < 0) break; digest.update(buffer, 0, n) }
        }
        val hex = digest.digest().joinToString("") { "%02x".format(it) }
        require(hex == release.sha256) { "Файл повреждён: SHA-256 не совпадает" }
        val pm = context.packageManager
        val installed = pm.getPackageInfo(context.packageName, PackageManager.GET_SIGNING_CERTIFICATES)
        val candidate = pm.getPackageArchiveInfo(file.absolutePath, PackageManager.GET_SIGNING_CERTIFICATES)
            ?: error("Файл не является подходящим APK")
        require(candidate.packageName == installed.packageName && candidate.packageName == release.applicationId) {
            "APK предназначен для другого приложения"
        }
        require(candidate.longVersionCode == release.build && candidate.longVersionCode > installed.longVersionCode) {
            "Номер сборки APK не соответствует обновлению"
        }
        fun certs(info: android.content.pm.PackageInfo) = info.signingInfo?.apkContentsSigners
            ?.map { MessageDigest.getInstance("SHA-256").digest(it.toByteArray()).toList() }?.toSet()
        val old = certs(installed)
        require(!old.isNullOrEmpty() && old == certs(candidate)) { "Подпись APK отличается от установленного приложения" }
        val apkSdk = candidate.applicationInfo?.minSdkVersion ?: error("Не удалось определить требования APK")
        require(apkSdk == release.minSdk && apkSdk <= android.os.Build.VERSION.SDK_INT) { "APK требует другую версию Android" }
        val nativeAbis = ZipFile(file).use { zip ->
            zip.entries().asSequence().filter { it.name.startsWith("lib/") && it.name.endsWith(".so") }
                .map { it.name.split('/')[1] }.toSet()
        }
        require(nativeAbis == release.abis.toSet() && nativeAbis.any { it in android.os.Build.SUPPORTED_ABIS }) {
            "APK не подходит для архитектуры устройства"
        }
    }
}
