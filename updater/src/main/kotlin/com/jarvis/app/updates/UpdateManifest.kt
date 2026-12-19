package com.jarvis.app.updates

import org.json.JSONObject

object UpdateManifest {
    fun parse(text: String, edition: String, applicationId: String, channel: String, hosts: Set<String>): UpdateRelease {
        require(text.toByteArray(Charsets.UTF_8).size <= 64 * 1024) { "Конфигурация слишком большая" }
        val j = JSONObject(text)
        fun number(key: String): Long {
            val v = j.get(key)
            require(v is Int || v is Long) { "Некорректное поле $key" }
            return (v as Number).toLong()
        }
        fun string(key: String, limit: Int): String {
            val v = j.get(key)
            require(v is String && v.length <= limit) { "Некорректное поле $key" }
            return v
        }
        require(number("schema_version") == 1L) { "Неподдерживаемая схема обновлений" }
        require(string("edition", 16) == edition && string("application_id", 255) == applicationId &&
            string("channel", 16) == channel) { "Обновление предназначено для другой редакции или канала" }
        val enabled = j.get("updates_enabled")
        require(enabled is Boolean) { "Некорректный флаг обновлений" }
        val build = number("latest_build")
        val min = number("min_supported_build")
        require(build > 0 && min > 0 && min <= build) { "Некорректные номера сборок" }
        val url = string("apk_url", 4096)
        require(UpdatePolicy.allowedUrl(url, hosts)) { "Недопустимый адрес APK" }
        val hash = string("sha256", 64).lowercase()
        require(hash.matches(Regex("[0-9a-f]{64}"))) { "Некорректный SHA-256" }
        val size = number("size_bytes")
        require(size in 1..8_589_934_592L) { "Некорректный размер APK" }
        val sdk = number("min_sdk")
        require(sdk in 1..Int.MAX_VALUE.toLong()) { "Некорректная версия Android" }
        val array = j.getJSONArray("supported_abis")
        require(array.length() in 1..8) { "Некорректный список ABI" }
        val abis = (0 until array.length()).map {
            val v = array.get(it)
            require(v is String && v in setOf("arm64-v8a", "armeabi-v7a", "x86", "x86_64")) { "Некорректный ABI" }
            v
        }
        val name = string("version_name", 128)
        require(name.isNotBlank()) { "Отсутствует название версии" }
        return UpdateRelease(build, min, name, url, hash, size, string("release_notes", 8192),
            edition, applicationId, channel, enabled, sdk.toInt(), abis)
    }
}
